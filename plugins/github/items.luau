local MAX_TEXT_BYTES = 4000

local CHECKS = {
	SUCCESS = "Passed",
	FAILURE = "Failed",
	ERROR = "Failed",
	PENDING = "Running",
	EXPECTED = "Running",
}
local REVIEWS = {
	APPROVED = "Approved",
	CHANGES_REQUESTED = "Changes Requested",
	REVIEW_REQUIRED = "Waiting for Review",
}
local STATES = { OPEN = "Open", CLOSED = "Closed", MERGED = "Merged" }

local items = {}

local function ago(date: string): string
	local year, month, day, hour, minute, second = string.match(date, "(%d+)-(%d+)-(%d+)T(%d+):(%d+):(%d+)")
	local time = os.time({ year = year, month = month, day = day, hour = hour, min = minute, sec = second })
	local minutes = (os.time() - time) // 60
	if minutes < 1 then
		return "Just now"
	end
	for _, unit in { { "minute", 1, 60 }, { "hour", 60, 24 }, { "day", 60 * 24, 30 } } do
		local count = minutes // unit[2]
		if count < unit[3] then
			return `{count} {unit[1]}{if count == 1 then "" else "s"} ago`
		end
	end
	return (string.gsub(os.date("!%d %b %Y", time), "^0", ""))
end

local function shortened(text: string?): string?
	if not text or text == "" then
		return nil
	end
	if #text <= MAX_TEXT_BYTES then
		return text
	end
	return string.sub(text, 1, utf8.offset(text, 0, MAX_TEXT_BYTES + 1) - 1) .. "…"
end

local function addFact(facts, label: string, value: (string | number)?)
	if value then
		table.insert(facts, { label = label, value = value })
	end
end

local function pullStatus(pull): string
	local checks = pull.statusCheckRollup and CHECKS[pull.statusCheckRollup.state]
	if pull.state ~= "OPEN" then
		return STATES[pull.state]
	elseif pull.isDraft then
		return "Draft"
	elseif pull.reviewDecision == "CHANGES_REQUESTED" then
		return "Needs Changes"
	elseif checks == "Failed" then
		return "Checks Failed"
	elseif pull.reviewDecision == "APPROVED" then
		return "Approved"
	end
	return "Open"
end

-- Issues and pull requests in the form GraphQL gives them.
function items.issue(issue, section: string)
	local isPull = issue.isDraft ~= nil
	local reference = `{issue.repository.nameWithOwner}#{issue.number}`

	local facts = {}
	addFact(facts, "State", if issue.isDraft and issue.state == "OPEN" then "Draft" else STATES[issue.state])
	addFact(facts, "Checks", issue.statusCheckRollup and CHECKS[issue.statusCheckRollup.state])
	addFact(facts, "Review", issue.reviewDecision and REVIEWS[issue.reviewDecision])
	addFact(facts, "Branch", issue.headRefName and `{issue.headRefName} → {issue.baseRefName}`)
	-- GitHub calls the author of a deleted account "ghost".
	addFact(facts, "By", if issue.author then issue.author.login else "ghost")
	addFact(facts, "Last Activity", ago(issue.updatedAt))
	addFact(facts, "Comments", issue.comments.totalCount)

	local actions = {
		{ title = "Open in Browser", open = issue.url },
		{ title = "Copy Link", copy = issue.url },
	}
	if isPull then
		table.insert(actions, { title = "Open Changed Files", open = `{issue.url}/files`, shortcut = "Ctrl O" })
	end
	if issue.headRefName then
		table.insert(actions, { title = "Copy Branch Name", copy = issue.headRefName, shortcut = "Ctrl Shift B" })
	end
	table.insert(actions, { title = `Copy {reference}`, copy = reference, shortcut = "Ctrl Shift C" })

	return {
		title = issue.title,
		subtitle = reference,
		kind = if isPull then pullStatus(issue) else STATES[issue.state],
		icon = if isPull then "code" else "bell",
		section = section,
		text = shortened(issue.bodyText),
		facts = facts,
		actions = actions,
	}
end

function items.publicIssue(issue, section: string)
	local pull = issue.pull_request
	return items.issue({
		title = issue.title,
		number = issue.number,
		url = issue.html_url,
		state = if pull and pull.merged_at then "MERGED" else string.upper(issue.state),
		isDraft = if pull then issue.draft == true else nil,
		repository = { nameWithOwner = string.match(issue.repository_url, "repos/(.+)$") },
		author = issue.user,
		updatedAt = issue.updated_at,
		comments = { totalCount = issue.comments },
		bodyText = issue.body_text,
	}, section)
end

function items.repository(repository, section: string)
	local name, url = repository.nameWithOwner, repository.url
	local visibility = if repository.isPrivate then "Private" else "Public"

	local facts = {}
	addFact(facts, "Visibility", visibility)
	addFact(facts, "Language", repository.primaryLanguage and repository.primaryLanguage.name)
	addFact(facts, "Stars", repository.stargazerCount)
	addFact(facts, "Last Push", repository.pushedAt and ago(repository.pushedAt))

	return {
		title = name,
		subtitle = repository.description,
		kind = if repository.isArchived then "Archived" else visibility,
		icon = if repository.isPrivate then "lock" else "folder",
		section = section,
		text = shortened(repository.description),
		facts = facts,
		actions = {
			{ title = "Open in Browser", open = url },
			{ title = "Copy Clone Command", copy = `git clone {url}.git` },
			{ title = "Open Pull Requests", open = `{url}/pulls`, shortcut = "Ctrl O" },
			{ title = "Open Issues", open = `{url}/issues`, shortcut = "Ctrl I" },
			{ title = "Copy Link", copy = url, shortcut = "Ctrl Shift L" },
			{ title = `Copy {name}`, copy = name, shortcut = "Ctrl Shift C" },
		},
	}
end

function items.publicRepository(repository, section: string)
	return items.repository({
		nameWithOwner = repository.full_name,
		url = repository.html_url,
		description = repository.description,
		isPrivate = repository.private,
		isArchived = repository.archived,
		primaryLanguage = if repository.language then { name = repository.language } else nil,
		stargazerCount = repository.stargazers_count,
		pushedAt = repository.pushed_at,
	}, section)
end

function items.tokenNeeded()
	return {
		title = "Add a token to see your work",
		subtitle = "Settings → Plugins → GitHub",
		icon = "lock",
		text = "Create a token on GitHub, then paste it in Settings → Plugins → GitHub → Access Token.",
		actions = {
			{ title = "Create Token on GitHub", open = "https://github.com/settings/tokens/new?scopes=repo&description=Lumos" },
		},
	}
end

return items
