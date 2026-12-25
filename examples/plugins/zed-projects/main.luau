type Project = {
	name: string,
	path: string,
	folders: { string },
	remote: { kind: string, host: string?, user: string?, distro: string? }?,
	opened: string,
}

local QUERY = [[
	select w.paths, w.timestamp, r.kind, r.host, r.port, r.user, r.distro
	from workspaces w left join remote_connections r on r.id = w.remote_connection_id
	where w.paths is not null and w.paths != ''
	order by w.timestamp desc
]]

local function zedProgram(): string
	local folder = if lumos.settings.channel == "preview" then "Zed Preview" else "Zed"
	return `{lumos.folders.localAppData}\\Programs\\{folder}\\bin\\zed.exe`
end

local function database(): string
	return `{lumos.folders.localAppData}\\Zed\\db\\0-{lumos.settings.channel}\\db.sqlite`
end

local function lastPart(path: string): string
	return string.match(path, "([^/\\]+)[/\\]*$") or path
end

local function projects(): { Project }
	if not lumos.exists(database()) then
		error("Zed has no projects here yet. Is the right version chosen in the settings?", 0)
	end
	local found, seen = {}, {}
	for _, row in lumos.queryDatabase(database(), QUERY) do
		local folders = string.split(row.paths, "\n")
		local remote = if row.kind then row else nil
		local key = `{row.distro or row.host or ""}:{row.paths}`
		-- Zed keeps projects whose folder is long gone.
		if not seen[key] and (remote or lumos.exists(folders[1])) then
			seen[key] = true
			local names = {}
			for _, folder in folders do
				table.insert(names, lastPart(folder))
			end
			table.insert(found, {
				name = table.concat(names, ", "),
				path = folders[1],
				folders = folders,
				remote = remote,
				opened = row.timestamp,
				key = key,
			})
		end
	end
	return found
end

local function branch(path: string): string?
	local head = nil
	local ok = pcall(function()
		head = lumos.readFile(`{path}\\.git\\HEAD`)
		if not head then
			local link = lumos.readFile(`{path}\\.git`)
			local folder = link and string.match(link, "gitdir: ([^\r\n]+)")
			head = folder and lumos.readFile(`{folder}\\HEAD`)
		end
	end)
	return if ok and head then string.match(head, "ref: refs/heads/([^\r\n]+)") else nil
end

local function open(project, ...: string)
	local arguments = { zedProgram(), ... }
	local remote = project.remote
	if remote and remote.kind == "wsl" then
		table.insert(arguments, "--wsl")
		table.insert(arguments, if remote.user then `{remote.user}@{remote.distro}` else remote.distro)
	end
	for _, folder in project.folders do
		if remote and remote.kind == "ssh" then
			local user = if remote.user then `{remote.user}@` else ""
			local port = if remote.port then `:{remote.port}` else ""
			folder = `ssh://{user}{remote.host}{port}{folder}`
		end
		table.insert(arguments, folder)
	end
	return arguments
end

local function item(project, pins)
	local remote = project.remote
	local isPinned = pins[project.key] ~= nil
	local facts = {
		{ label = "Folder", value = project.path },
		{ label = "Opened", value = string.sub(project.opened, 1, 16) },
	}
	if remote then
		table.insert(facts, 1, { label = "On", value = remote.distro or remote.host })
	elseif lumos.settings.show_branch then
		local name = branch(project.path)
		if name then
			table.insert(facts, 1, { label = "Branch", value = name })
		end
	end

	local actions = {
		{ title = "Open in Zed", launch = open(project) },
		{ title = "Open in New Window", launch = open(project, "--new") },
	}
	if not remote then
		table.insert(actions, { title = "Show in Folder", reveal = project.path, shortcut = "Ctrl O" })
		table.insert(actions, {
			title = "Open in Terminal",
			launch = { `{lumos.folders.localAppData}\\Microsoft\\WindowsApps\\wt.exe`, "-d", project.path },
			shortcut = "Ctrl T",
		})
	end
	table.insert(actions, { title = "Copy Path", copy = project.path, shortcut = "Ctrl Shift C" })
	table.insert(actions, {
		title = if isPinned then "Unpin" else "Pin to Top",
		shortcut = "Ctrl Shift P",
		run = function()
			local changed = lumos.storage.get("pins") or {}
			changed[project.key] = if isPinned then nil else true
			lumos.storage.set("pins", changed)
			return "reload"
		end,
	})

	return {
		title = project.name,
		subtitle = project.path,
		kind = if remote then string.upper(remote.kind) else "Project",
		icon = if remote then "web" else "folder",
		section = if isPinned then "Pinned" else "Projects",
		facts = facts,
		actions = actions,
	}
end

return {
	search = function(query: string, filter: string)
		local pins = lumos.storage.get("pins") or {}
		local pinned, others = {}, {}
		for _, project in projects() do
			local isWanted = if filter == "local"
				then not project.remote
				elseif filter == "remote" then project.remote ~= nil
				else true
			if isWanted then
				table.insert(if pins[project.key] then pinned else others, project)
			end
		end
		if filter == "name" then
			for _, list in { pinned, others } do
				table.sort(list, function(a, b)
					return string.lower(a.name) < string.lower(b.name)
				end)
			end
		end
		local all = table.move(others, 1, #others, #pinned + 1, pinned)
		local wanted = {}
		for _, project in all do
			table.insert(wanted, { title = project.name, subtitle = project.path, project = project })
		end
		local items = {}
		for _, entry in lumos.filter(wanted, query) do
			table.insert(items, item(entry.project, pins))
		end
		return items
	end,

	["new-window"] = function()
		return { launch = { zedProgram(), "--new" } }
	end,
}
