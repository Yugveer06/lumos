local localAppData, appData = lumos.folders.localAppData, lumos.folders.appData
local terminal = `{localAppData}\\Microsoft\\WindowsApps\\wt.exe`
local editors = {
	{
		id = "zed",
		name = "Zed",
		programs = { `{localAppData}\\Programs\\Zed\\bin\\zed.exe` },
		database = `{localAppData}\\Zed\\db\\0-stable\\db.sqlite`,
	},
	{
		id = "vscode",
		name = "VS Code",
		programs = {
			`{localAppData}\\Programs\\Microsoft VS Code\\Code.exe`,
			`{lumos.folders.programFiles}\\Microsoft VS Code\\Code.exe`,
		},
		database = `{appData}\\Code\\User\\globalStorage\\state.vscdb`,
	},
	{
		id = "cursor",
		name = "Cursor",
		programs = { `{localAppData}\\Programs\\cursor\\Cursor.exe` },
		database = `{appData}\\Cursor\\User\\globalStorage\\state.vscdb`,
	},
}
local zedQuery = [[
	select w.paths, r.kind, r.host, r.port, r.user, r.distro
	from workspaces w left join remote_connections r on r.id = w.remote_connection_id
	where w.paths is not null and w.paths != ''
	order by w.timestamp desc
]]
local historyQuery = [[
	select cast(value as text) as history from ItemTable where key = 'history.recentlyOpenedPathsList'
]]

local function decodeUri(text: string): string
	return (string.gsub(text, "%%(%x%x)", function(byte)
		return string.char(tonumber(byte, 16))
	end))
end

local function localPath(path: string): string?
	path = string.gsub(path, "[/\\]+", "\\")
	if #path > 3 then
		path = string.gsub(path, "\\$", "")
	end
	local ok, exists = pcall(lumos.exists, path)
	return if ok and exists then path else nil
end

local function project(paths, workspace, host, arguments)
	local names = {}
	for _, path in paths do
		table.insert(names, string.match(path, "([^/\\]+)[/\\]*$") or path)
	end
	local kind = if workspace then "workspace" else "folder"
	return {
		-- The same local folder is one project, whichever editor knows it.
		key = if host then table.concat(arguments, "\0") else `{kind}:{lumos.lower(table.concat(paths, "\0"))}`,
		title = table.concat(names, ", "),
		subtitle = paths[1],
		paths = paths,
		workspace = workspace,
		host = host,
		arguments = arguments or paths,
		known = {},
	}
end

local function zedProject(row)
	if type(row.paths) ~= "string" then
		return nil
	end
	local paths = string.split(row.paths, "\n")
	if row.kind == "wsl" and type(row.distro) == "string" and row.distro ~= "" then
		local arguments = { "--wsl", if row.user then `{row.user}@{row.distro}` else row.distro }
		table.move(paths, 1, #paths, 3, arguments)
		return project(paths, false, row.distro, arguments)
	elseif row.kind == "ssh" and type(row.host) == "string" and row.host ~= "" then
		local user = if row.user then `{row.user}@` else ""
		local port = if row.port then `:{row.port}` else ""
		local arguments = {}
		for _, path in paths do
			table.insert(arguments, `ssh://{user}{row.host}{port}{path}`)
		end
		return project(paths, false, row.host, arguments)
	elseif row.kind ~= nil then
		return nil
	end
	for index, path in paths do
		paths[index] = localPath(path)
		if not paths[index] then
			return nil
		end
	end
	return project(paths, false)
end

local function codeProject(entry)
	if type(entry) ~= "table" then
		return nil
	end
	local configPath = if type(entry.workspace) == "table" then entry.workspace.configPath else nil
	local uri = entry.folderUri or configPath
	if type(uri) ~= "string" then
		return nil
	end
	local workspace = entry.folderUri == nil
	local file = string.match(uri, "^file:///([^?#]*)")
	if file then
		local path = localPath(decodeUri(file))
		return if path then project({ path }, workspace) else nil
	end
	local authority, path = string.match(uri, "^vscode%-remote://([^/]+)(/[^?#]*)")
	if authority then
		local host = decodeUri(authority)
		host = string.match(host, "^[^+]+%+(.+)$") or host
		return project({ decodeUri(path) }, workspace, host, { if workspace then "--file-uri" else "--folder-uri", uri })
	end
	return nil
end

local function history(editor)
	local isZed = editor.id == "zed"
	local ok, rows = pcall(lumos.queryDatabase, editor.database, if isZed then zedQuery else historyQuery)
	if not ok then
		return {}
	end
	if not isZed then
		local decoded, data = pcall(lumos.decode, rows[1] and rows[1].history)
		rows = if decoded and type(data) == "table" and type(data.entries) == "table" then data.entries else {}
	end
	local readProject = if isZed then zedProject else codeProject
	local projects, seen = {}, {}
	for index, row in rows do
		local entry = if type(index) == "number" then readProject(row) else nil
		if entry and not seen[entry.key] then
			seen[entry.key] = true
			entry.key = if entry.host then `{editor.id}:{entry.key}` else entry.key
			table.insert(projects, entry)
		end
	end
	return projects
end

local function branch(path: string): string?
	local git = string.gsub(path, "\\$", "") .. "\\.git"
	local ok, head = pcall(lumos.readFile, `{git}\\HEAD`)
	if not ok or not head then
		local read, link = pcall(lumos.readFile, git)
		local folder = read and link and string.match(link, "^gitdir: ([^\r\n]+)")
		if folder then
			ok, head = pcall(lumos.readFile, `{folder}\\HEAD`)
		end
	end
	return if ok and head then string.match(head, "^ref: refs/heads/([^\r\n]+)") else nil
end

local function folderOf(project): string
	if not project.workspace or project.host then
		return project.subtitle
	end
	local folder = string.match(project.subtitle, "^(.*)\\") :: string
	return if #folder == 2 then `{folder}\\` else folder
end

local function factsOf(project)
	local known = {}
	for _, editor in editors do
		if project.known[editor.id] then
			table.insert(known, editor.name)
		end
	end
	local folder = folderOf(project)
	local facts = {
		{ label = "Folder", value = if project.workspace then folder else table.concat(project.paths, ", ") },
		{ label = "Editors", value = table.concat(known, ", ") },
	}
	if project.host then
		table.insert(facts, { label = "Host", value = project.host })
	else
		local name = branch(folder)
		if name then
			table.insert(facts, { label = "Branch", value = name })
		end
	end
	return facts
end

local function actionsOf(project, installed, isPinned: boolean)
	local actions = {}
	local chosen = lumos.settings.editor
	local first = if installed[chosen] and not project.host then chosen else project.editor
	for _, editor in editors do
		local program = installed[editor.id]
		-- Only the editor that connected to a remote project can open it.
		if program and (editor.id == first or not project.host) then
			local launch = { program, unpack(project.arguments) }
			local position = if editor.id == first then 1 else #actions + 1
			table.insert(actions, position, { title = `Open in {editor.name}`, launch = launch })
		end
	end
	if not project.host then
		table.insert(actions, { title = "Show in Folder", reveal = project.subtitle, shortcut = "Ctrl O" })
		if lumos.exists(terminal) then
			table.insert(actions, {
				title = "Open in Terminal",
				launch = { terminal, "-d", folderOf(project) },
				shortcut = "Ctrl T",
			})
		end
	end
	table.insert(actions, { title = "Copy Path", copy = project.subtitle, shortcut = "Ctrl Shift C" })
	table.insert(actions, {
		title = if isPinned then "Unpin" else "Pin to Top",
		shortcut = "Ctrl Shift P",
		run = function()
			local pins = lumos.storage.get("pins") or {}
			pins[project.key] = if isPinned then nil else true
			lumos.storage.set("pins", pins)
			return "reload"
		end,
	})
	return actions
end

local function item(project, installed, isPinned: boolean)
	return {
		id = project.key,
		title = project.title,
		subtitle = project.subtitle,
		kind = if project.host then "Remote" elseif project.workspace then "Workspace" else "Project",
		icon = if project.host then "web" else "folder",
		section = if isPinned then "Pinned" else "Projects",
		facts = factsOf(project),
		actions = actionsOf(project, installed, isPinned),
	}
end

local function installedProgram(editor): string?
	for _, program in editor.programs do
		if lumos.exists(program) then
			return program
		end
	end
	return nil
end

-- VS Code and Cursor keep only an order and no times, so the lists take turns:
-- first what each editor opened last, then what it opened before that.
local function merged(histories)
	local projects, byKey, longest = {}, {}, 0
	for _, list in histories do
		longest = math.max(longest, #list)
	end
	for rank = 1, longest do
		for index, editor in editors do
			local entry = histories[index][rank]
			if entry then
				if not byKey[entry.key] then
					entry.editor = editor.id
					byKey[entry.key] = entry
					table.insert(projects, entry)
				end
				byKey[entry.key].known[editor.id] = true
			end
		end
	end
	return projects
end

return {
	search = function(query: string, filter: string)
		local installed, histories = {}, {}
		for index, editor in editors do
			installed[editor.id] = installedProgram(editor)
			histories[index] = if installed[editor.id] then history(editor) else {}
		end

		local pins = lumos.storage.get("pins") or {}
		local pinned, others = {}, {}
		for _, project in lumos.filter(merged(histories), query) do
			if filter == "all" or project.known[filter] then
				local isPinned = pins[project.key] == true
				table.insert(if isPinned then pinned else others, item(project, installed, isPinned))
			end
		end
		return table.move(others, 1, #others, #pinned + 1, pinned)
	end,
}
