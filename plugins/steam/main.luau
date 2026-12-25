type Game = {
	id: string,
	title: string,
	folder: string,
	lastPlayed: number,
	size: number,
}

local FULLY_INSTALLED = 4
local STEAMWORKS_REDISTRIBUTABLES = "228980"

-- Valve's text format: "key" "value" or "key" { ... }. Nil for a file that is cut off or garbled.
local function parse(text: string): { [string]: any }?
	local root = {}
	local open = { root }
	local key: string? = nil
	local position = string.find(text, "%S")
	while position do
		local character = string.sub(text, position, position)
		if character == '"' then
			local last = position
			repeat
				local found = string.find(text, '[\\"]', last + 1)
				if not found then
					return nil
				end
				local isEscape = string.sub(text, found, found) == "\\"
				last = if isEscape then found + 1 else found
			until not isEscape
			local word = string.gsub(string.sub(text, position + 1, last - 1), "\\(.)", "%1")
			if key then
				open[#open][key] = word
				key = nil
			else
				key = word
			end
			position = last
		elseif character == "{" and key then
			local child = {}
			open[#open][key] = child
			table.insert(open, child)
			key = nil
		elseif character == "}" and not key and #open > 1 then
			table.remove(open)
		else
			return nil
		end
		position = string.find(text, "%S", position + 1)
	end
	return if #open == 1 and not key then root else nil
end

local function readGame(library: string, id: string): Game?
	-- A library can be on a drive that is not there right now.
	local ok, text = pcall(lumos.readFile, `{library}\\steamapps\\appmanifest_{id}.acf`)
	local manifest = if ok and text then parse(text) else nil
	local app = manifest and manifest.AppState
	if not app or not app.name or not app.installdir then
		return nil
	end
	local isTool = id == STEAMWORKS_REDISTRIBUTABLES
		or string.find(app.name, "^Proton ") ~= nil
		or string.find(app.name, "^Steam Linux Runtime") ~= nil
	if isTool or not bit32.btest(tonumber(app.StateFlags) or 0, FULLY_INSTALLED) then
		return nil
	end
	return {
		id = id,
		title = app.name,
		folder = `{library}\\steamapps\\common\\{app.installdir}`,
		lastPlayed = tonumber(app.LastPlayed) or 0,
		size = tonumber(app.SizeOnDisk) or 0,
	}
end

local function installedGames(steam: string): { Game }
	local ok, text = pcall(lumos.readFile, `{steam}\\steamapps\\libraryfolders.vdf`)
	if not ok or not text then
		error("Steam was not found. You can change the Steam folder in the settings.", 0)
	end
	local list = parse(text)
	local libraries = list and list.libraryfolders
	if not libraries then
		error("Steam's list of games could not be read. Start Steam once, then try again.", 0)
	end
	local games = {}
	for _, library in libraries do
		if type(library) == "table" and library.path and library.apps then
			for id in library.apps do
				local game = readGame(library.path, id)
				if game then
					table.insert(games, game)
				end
			end
		end
	end
	table.sort(games, function(a, b)
		if a.lastPlayed ~= b.lastPlayed then
			return a.lastPlayed > b.lastPlayed
		end
		return lumos.lower(a.title) < lumos.lower(b.title)
	end)
	return games
end

local function item(game: Game, steam: string)
	return {
		title = game.title,
		facts = {
			{
				label = "Last Played",
				value = if game.lastPlayed > 0 then os.date("%Y-%m-%d", game.lastPlayed) else "Never",
			},
			{ label = "Size", value = string.format("%.1f GB", game.size / 1024 ^ 3) },
			{ label = "Folder", value = game.folder },
		},
		actions = {
			{ title = "Play", launch = { `{steam}\\steam.exe`, "-applaunch", game.id } },
			{ title = "Open Store Page", open = `https://store.steampowered.com/app/{game.id}` },
			{ title = "Show in Folder", reveal = game.folder, shortcut = "Ctrl O" },
			{
				title = "Open Community Guides",
				open = `https://steamcommunity.com/app/{game.id}/guides/`,
				shortcut = "Ctrl G",
			},
			{ title = "Copy Name", copy = game.title, shortcut = "Ctrl Shift C" },
		},
	}
end

return {
	search = function(query: string)
		-- A trailing slash would keep steam.exe from matching the permission.
		local steam = string.gsub(string.gsub(lumos.settings.folder, "/", "\\"), "\\+$", "")
		local items = {}
		for _, game in lumos.filter(installedGames(steam), query) do
			table.insert(items, item(game, steam))
		end
		return items
	end,
}
