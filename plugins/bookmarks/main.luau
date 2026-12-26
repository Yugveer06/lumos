type Bookmark = {
	title: string,
	url: string,
	browser: string,
	profile: string?,
	folder: string,
	added: number,
	-- What a search looks at, in small letters.
	name: string,
	everything: string,
}

local MOST_RESULTS = 100
local BROWSERS = {
	{ id = "chrome", name = "Chrome", folder = "Google\\Chrome" },
	{ id = "edge", name = "Edge", folder = "Microsoft\\Edge" },
	{ id = "brave", name = "Brave", folder = "BraveSoftware\\Brave-Browser" },
}

-- Reading a large file into bookmarks takes long enough to notice while typing.
local known: { [string]: { text: string, bookmarks: { Bookmark } } } = {}

local function profilesOf(folder: string): { [string]: string }
	local names = {}
	-- The file of a browser that is missing or broken must not hide the others.
	pcall(function()
		local state = lumos.decode(lumos.readFile(`{folder}\\Local State`))
		for id, info in state.profile.info_cache do
			names[id] = info.name or id
		end
	end)
	return if next(names) then names else { Default = "Default" }
end

local function collect(node, folder: string, browser: string, profile: string?, found: { Bookmark })
	if type(node) ~= "table" then
		-- Among the folders at the top is also a version number.
		return
	end
	if node.type == "url" then
		if string.match(node.url or "", "^https?://") then
			local title = if node.name and node.name ~= "" then node.name else node.url
			table.insert(found, {
				title = title,
				url = node.url,
				browser = browser,
				profile = profile,
				folder = folder,
				added = tonumber(node.date_added) or 0,
				name = lumos.lower(title),
				everything = lumos.lower(`{title} {folder} {node.url}`),
			})
		end
		return
	end
	local name = node.name or ""
	local below = if folder == "" or name == "" then folder .. name else `{folder} / {name}`
	for _, child in node.children or {} do
		collect(child, below, browser, profile, found)
	end
end

local function bookmarksIn(path: string, browser: string, profile: string?): { Bookmark }
	local ok, text = pcall(lumos.readFile, path)
	if not ok or not text then
		return {}
	end
	if not known[path] or known[path].text ~= text then
		local bookmarks = {}
		pcall(function()
			for _, root in lumos.decode(text).roots do
				collect(root, "", browser, profile, bookmarks)
			end
		end)
		known[path] = { text = text, bookmarks = bookmarks }
	end
	return known[path].bookmarks
end

-- Nil if a word is missing. Titles count more than folders and addresses.
local function rank(bookmark: Bookmark, query: string, words: { string }): number?
	local isInTitle = true
	for _, word in words do
		if not string.find(bookmark.everything, word, 1, true) then
			return nil
		end
		isInTitle = isInTitle and string.find(bookmark.name, word, 1, true) ~= nil
	end
	if string.sub(bookmark.name, 1, #query) == query then
		return 2
	end
	return if isInTitle then 1 else 0
end

local function item(bookmark: Bookmark)
	local facts = { { label = "Folder", value = bookmark.folder } }
	if bookmark.profile then
		table.insert(facts, { label = "Profile", value = bookmark.profile })
	end
	local label = string.gsub(bookmark.title, "[%[%]]", "\\%0")
	local address = string.gsub(bookmark.url, "[()]", { ["("] = "%28", [")"] = "%29" })
	return {
		id = bookmark.url,
		title = bookmark.title,
		subtitle = string.match(bookmark.url, "^https?://([^/?#]+)"),
		kind = bookmark.browser,
		icon = "globe",
		facts = facts,
		actions = {
			{ title = "Open in Browser", open = bookmark.url },
			{ title = "Copy Link", copy = bookmark.url },
			{ title = "Copy as Markdown Link", copy = `[{label}]({address})`, shortcut = "Ctrl Shift C" },
		},
	}
end

return {
	search = function(query: string, filter: string)
		query = string.match(lumos.lower(query), "^%s*(.-)%s*$") :: string
		local words = string.split(query, " ")
		local found, ranks = {}, {}
		for _, browser in BROWSERS do
			if filter ~= "all" and filter ~= browser.id then
				continue
			end
			local folder = `{lumos.folders.localAppData}\\{browser.folder}\\User Data`
			local profiles = profilesOf(folder)
			local hasSeveral = next(profiles, (next(profiles))) ~= nil
			for id, name in profiles do
				local profile = if hasSeveral then name else nil
				for _, bookmark in bookmarksIn(`{folder}\\{id}\\Bookmarks`, browser.name, profile) do
					ranks[bookmark] = rank(bookmark, query, words)
					if ranks[bookmark] then
						table.insert(found, bookmark)
					end
				end
			end
		end
		table.sort(found, function(a, b)
			if ranks[a] ~= ranks[b] then
				return ranks[a] > ranks[b]
			end
			return a.added > b.added
		end)

		local items, seen = {}, {}
		for _, bookmark in found do
			if #items == MOST_RESULTS then
				break
			end
			if not seen[bookmark.url] then
				seen[bookmark.url] = true
				table.insert(items, item(bookmark))
			end
		end
		return items
	end,
}
