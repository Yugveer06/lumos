local github = require("./github")
local items = require("./items")

type Search = { kind: "repositories" | "issues" | "pulls" | "ownPulls", section: string, query: string, limit: number }

local REPOSITORY = [[
	nameWithOwner url description isPrivate isArchived stargazerCount pushedAt
	primaryLanguage { name }
]]
local ISSUE = [[
	title number url state updatedAt bodyText
	repository { nameWithOwner } author { login } comments { totalCount }
]]
local PULL = `{ISSUE} isDraft headRefName baseRefName`
local FOUND = {
	repositories = `... on Repository \{ {REPOSITORY} }`,
	issues = `... on Issue \{ {ISSUE} }`,
	pulls = `... on PullRequest \{ {PULL} }`,
	-- Reviews and checks double the time GitHub takes, too much for a search while typing.
	ownPulls = `... on PullRequest \{ {PULL} reviewDecision statusCheckRollup \{ state } }`,
}
local RECENT = [[
	query {
		viewer {
			repositories(
				first: 30
				orderBy: { field: PUSHED_AT, direction: DESC }
				affiliations: [OWNER, COLLABORATOR, ORGANIZATION_MEMBER]
				ownerAffiliations: [OWNER, COLLABORATOR, ORGANIZATION_MEMBER]
			) { nodes { ]] .. REPOSITORY .. [[ } }
		}
	}
]]

local MY_WORK_SECTIONS = {
	reviews = "Waiting for Your Review",
	pulls = "Your Pull Requests",
	issues = "Assigned Issues",
}
local MY_WORK: { Search } = {
	{
		kind = "ownPulls",
		section = MY_WORK_SECTIONS.reviews,
		query = "is:open is:pr review-requested:@me archived:false sort:updated-desc",
		limit = 50,
	},
	{
		kind = "ownPulls",
		section = MY_WORK_SECTIONS.pulls,
		query = "is:open is:pr author:@me archived:false sort:updated-desc",
		limit = 50,
	},
	{
		kind = "issues",
		section = MY_WORK_SECTIONS.issues,
		query = "is:open is:issue assignee:@me archived:false sort:updated-desc",
		limit = 50,
	},
}

-- All searches together are a single request.
local function run(searches: { Search })
	local names, fields, variables = {}, {}, {}
	for index, search in searches do
		local kind = if search.kind == "repositories" then "REPOSITORY" else "ISSUE"
		table.insert(names, `$q{index}: String!`)
		table.insert(
			fields,
			`s{index}: search(type: {kind}, first: {search.limit}, query: $q{index}) \{ nodes \{ {FOUND[search.kind]} } }`
		)
		variables[`q{index}`] = search.query
	end
	local query = `query({table.concat(names, ", ")}) \{ {table.concat(fields, "\n")} }`
	local data = github.graphql(query, variables)

	local found, seen = {}, {}
	for index, search in searches do
		for _, node in data[`s{index}`].nodes do
			if not seen[node.url] then
				seen[node.url] = true
				local make = if search.kind == "repositories" then items.repository else items.issue
				table.insert(found, make(node, search.section))
			end
		end
	end
	return found
end

-- GitHub finds nothing for "owner/name" as it is, although people write it that way.
local function repositoryQuery(query: string): string
	local owner, name = string.match(query, "^([%w-]+)/([%w._-]*)$")
	return if owner then `{name} in:name user:{owner} fork:true` else query
end

local function findWithToken(query: string, filter: string)
	local searches: { Search } = {}
	local isAll = filter == "all"
	if isAll or filter == "repositories" then
		local wanted = repositoryQuery(query)
		if wanted == query then
			table.insert(searches, {
				kind = "repositories",
				section = "Your Repositories",
				query = `{query} user:@me fork:true`,
				limit = 5,
			})
		end
		table.insert(searches, {
			kind = "repositories",
			section = "Repositories",
			query = wanted,
			limit = if isAll then 10 else 30,
		})
	end
	if isAll or filter == "pulls" then
		table.insert(searches, {
			kind = "pulls",
			section = "Pull Requests",
			query = `{query} is:pr`,
			limit = if isAll then 10 else 20,
		})
	end
	if isAll or filter == "issues" then
		table.insert(searches, {
			kind = "issues",
			section = "Issues",
			query = `{query} is:issue`,
			limit = if isAll then 10 else 20,
		})
	end
	return run(searches)
end

local function findPublic(query: string, filter: string)
	local found = {}
	if filter == "all" or filter == "repositories" then
		local limit = if filter == "all" then 10 else 30
		for _, repository in github.publicSearch("repositories", repositoryQuery(query), limit) do
			table.insert(found, items.publicRepository(repository, "Repositories"))
		end
	end
	if filter ~= "repositories" then
		local kind = if filter == "pulls" then " is:pr" elseif filter == "issues" then " is:issue" else ""
		local pulls, issues = {}, {}
		for _, issue in github.publicSearch("issues", query .. kind, 30) do
			if issue.pull_request then
				table.insert(pulls, items.publicIssue(issue, "Pull Requests"))
			else
				table.insert(issues, items.publicIssue(issue, "Issues"))
			end
		end
		table.move(pulls, 1, #pulls, #found + 1, found)
		table.move(issues, 1, #issues, #found + 1, found)
	end
	return found
end

local function recent(filter: string)
	if filter == "pulls" or filter == "issues" then
		local kind = if filter == "pulls" then "is:pr" else "is:issue"
		return run({
			{
				kind = if filter == "pulls" then "ownPulls" else "issues",
				section = "Involving You",
				query = `{kind} involves:@me sort:updated-desc`,
				limit = 30,
			},
		})
	end
	local found = {}
	for _, repository in github.graphql(RECENT, {}).viewer.repositories.nodes do
		table.insert(found, items.repository(repository, "Recently Pushed"))
	end
	return found
end

local function trimmed(query: string): string
	return string.match(query, "^%s*(.-)%s*$")
end

return {
	["my-work"] = function(query: string, filter: string)
		if not github.token() then
			return { items.tokenNeeded() }
		end
		query = trimmed(query)
		local work = github.remember("my-work", query ~= "", function()
			return run(MY_WORK)
		end)
		local wanted = {}
		for _, item in work do
			if filter == "all" or item.section == MY_WORK_SECTIONS[filter] then
				local words = { item.subtitle, item.kind }
				for _, fact in item.facts do
					table.insert(words, fact.value)
				end
				table.insert(wanted, { title = item.title, subtitle = table.concat(words, " "), item = item })
			end
		end
		local found = {}
		for _, entry in lumos.filter(wanted, query) do
			table.insert(found, entry.item)
		end
		return found
	end,

	search = function(query: string, filter: string)
		query = trimmed(query)
		if query == "" and not github.token() then
			return { items.tokenNeeded() }
		end
		return github.remember(`search {filter} {query}`, query ~= "", function()
			if query == "" then
				return recent(filter)
			end
			return if github.token() then findWithToken(query, filter) else findPublic(query, filter)
		end)
	end,
}
