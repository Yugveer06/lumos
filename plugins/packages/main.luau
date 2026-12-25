type Package = {
	name: string,
	version: string?,
	description: string?,
	downloads: string?,
	recent: { label: string, value: string? }?,
	updated: string?,
	license: string?,
	documentation: string?,
	repository: string?,
	page: string,
	install: string,
}

-- Answers come from strangers, so no field is sure to exist or to have the expected type.
local function record(value: any): { [any]: any }
	return if type(value) == "table" then value else {}
end

local function text(value: any): string?
	if type(value) ~= "string" then
		return nil
	end
	local line = string.gsub(value, "%s+", " ")
	return if line ~= "" and line ~= " " then line else nil
end

local function link(value: any): string?
	local address = text(value)
	return if address and string.match(address, "^https?://[^ ]+$") then address else nil
end

local function count(value: any): string?
	if type(value) ~= "number" then
		return nil
	end
	local digits = string.format("%.0f", value)
	local separated
	repeat
		digits, separated = string.gsub(digits, "^(%d+)(%d%d%d)", "%1,%2")
	until separated == 0
	return digits
end

local function day(value: any): string?
	return string.match(text(value) or "", "^%d%d%d%d%-%d%d%-%d%d")
end

-- Returns the answer, nothing if there is no such page, or nothing and what went wrong.
local function get(url: string, query: { [string]: any }?): (any, string?)
	local sent, answer = pcall(lumos.fetch, {
		url = url,
		query = query,
		-- crates.io refuses requests that do not say what sends them.
		headers = { ["User-Agent"] = "lumos-packages-plugin" },
	})
	if not sent then
		return nil, (string.gsub(tostring(answer), "^.-:%d+: ", ""))
	elseif answer.status == 404 then
		return nil
	elseif answer.status >= 400 then
		return nil, `the website answered {answer.status}`
	end
	local read, value = pcall(lumos.decode, answer.text)
	if not read then
		return nil, "the answer could not be read"
	end
	return value
end

local function crates(query: string): ({ Package }, string?)
	local answer, problem = get("https://crates.io/api/v1/crates", { q = query, per_page = 30 })
	local packages = {}
	for _, entry in record(record(answer).crates) do
		local crate = record(entry)
		local name = text(crate.name)
		if name then
			table.insert(packages, {
				name = name,
				version = text(crate.default_version) or text(crate.max_version),
				description = text(crate.description),
				downloads = count(crate.downloads),
				recent = { label = "Recent Downloads", value = count(crate.recent_downloads) },
				updated = day(crate.updated_at),
				documentation = link(crate.documentation) or `https://docs.rs/{name}`,
				repository = link(crate.repository),
				page = `https://crates.io/crates/{name}`,
				install = `cargo add {name}`,
			})
		end
	end
	return packages, problem
end

local function npm(query: string): ({ Package }, string?)
	-- npm answers with an error to more than 64 characters.
	local longer = utf8.offset(query, 65)
	local answer, problem = get("https://registry.npmjs.org/-/v1/search", {
		text = if longer then string.sub(query, 1, longer - 1) else query,
		size = 30,
	})
	local packages = {}
	for _, entry in record(record(answer).objects) do
		local found = record(entry)
		local package = record(found.package)
		local name = text(package.name)
		if name then
			local repository = text(record(package.links).repository)
			table.insert(packages, {
				name = name,
				version = text(package.version),
				description = text(package.description),
				recent = { label = "Weekly Downloads", value = count(record(found.downloads).weekly) },
				updated = day(found.updated) or day(package.date),
				license = text(package.license),
				repository = repository and link((string.gsub(repository, "^git%+", ""))),
				page = `https://www.npmjs.com/package/{name}`,
				install = `npm install {name}`,
			})
		end
	end
	return packages, problem
end

local function pypi(query: string): ({ Package }, string?)
	-- Nothing else can be a name on PyPI.
	if not string.match(query, "^%w[%w._-]*$") then
		return {}
	end
	local answer, problem = get(`https://pypi.org/pypi/{query}/json`)
	local info = record(record(answer).info)
	local name = text(info.name)
	if not name then
		return {}, problem
	end

	local links = {}
	for label, address in record(info.project_urls) do
		links[string.lower(tostring(label))] = link(address)
	end
	local license = text(info.license)
	local file = record(record(record(answer).urls)[1])
	return {
		{
			name = name,
			version = text(info.version),
			description = text(info.summary),
			updated = day(file.upload_time_iso_8601),
			-- Some packages put the whole license text here.
			license = text(info.license_expression) or (if license and #license <= 60 then license else nil),
			documentation = links.documentation or links.docs or link(info.docs_url),
			repository = links.repository or links.source or links["source code"] or links.code or links.github,
			page = `https://pypi.org/project/{name}/`,
			install = `pip install {name}`,
		},
	}
end

local registries = {
	crates = { name = "crates.io", search = crates },
	npm = { name = "npm", search = npm },
	pypi = { name = "PyPI", search = pypi },
}

local function item(package: Package, registry: string)
	local facts = {}
	local function fact(label: string, value: string?)
		if value then
			table.insert(facts, { label = label, value = value })
		end
	end
	fact("Version", package.version)
	fact("Downloads", package.downloads)
	if package.recent then
		fact(package.recent.label, package.recent.value)
	end
	fact("Last Update", package.updated)
	fact("License", package.license)

	local page = { title = `Open on {registry}`, open = package.page }
	local actions = {
		if package.documentation then { title = "Open Documentation", open = package.documentation } else page,
		{ title = "Copy Install Command", copy = package.install },
	}
	if package.repository then
		table.insert(actions, { title = "Open Repository", open = package.repository })
	end
	if package.documentation then
		table.insert(actions, page)
	end
	table.insert(actions, { title = "Copy Name", copy = package.name })

	return {
		title = package.name,
		subtitle = package.description,
		kind = package.version,
		icon = "package",
		facts = facts,
		actions = actions,
	}
end

local function notice(title: string, subtitle: string, action)
	return { { title = title, subtitle = subtitle, actions = { action } } }
end

return {
	search = function(query: string, filter: string?)
		query = string.match(query, "^%s*(.-)%s*$") :: string
		if (utf8.len(query) or 0) < 2 then
			return {}
		end
		local registry = registries[filter] or registries.crates
		local packages, problem = registry.search(query)

		if problem then
			local again = { title = "Try Again", run = function()
				return "reload"
			end }
			return notice(`No Answer from {registry.name}`, (string.gsub(problem, "^%l", string.upper)), again)
		end
		if registry == registries.pypi and #packages == 0 then
			local page = `https://pypi.org/search/?q={lumos.encodeUrl(query)}`
			return notice(
				`No Package Named "{query}"`,
				"PyPI only finds exact names. Press Enter to search its website",
				{ title = "Search on PyPI", open = page }
			)
		end

		local items = {}
		for _, package in packages do
			table.insert(items, item(package, registry.name))
		end
		return items
	end,
}
