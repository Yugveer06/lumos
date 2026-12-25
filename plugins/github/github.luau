type Remembered = { value: any, time: number }

local FRESH_SECONDS = 10
local KEPT_SECONDS = 300

local remembered: { [string]: Remembered } = {}

local github = {}

function github.token(): string?
	local token = string.match(lumos.settings.token, "^%s*(.-)%s*$")
	return if token ~= "" then token else nil
end

-- Opening a page has to show what is new, but typing and deleting should not ask again.
function github.remember(name: string, mayBeOlder: boolean, load: () -> any): any
	local key = `{github.token() or ""}\n{name}`
	local now = os.clock()
	for other, entry in remembered do
		if now - entry.time > KEPT_SECONDS then
			remembered[other] = nil
		end
	end
	local known = remembered[key]
	if known and (mayBeOlder or now - known.time < FRESH_SECONDS) then
		return known.value
	end
	local value = load()
	remembered[key] = { value = value, time = os.clock() }
	return value
end

local function explain(status: number, message: string): string
	if string.find(string.lower(message), "rate limit", 1, true) then
		return if github.token()
			then "GitHub allows no more requests for now. Try again in a few minutes."
			else "GitHub allows only a few searches a minute without a token. Wait a minute, or add a token in Settings → Plugins → GitHub."
	elseif status == 401 then
		return "GitHub did not accept the token. Check it in Settings → Plugins → GitHub."
	elseif status == 422 then
		return "GitHub cannot run this search. A name in it may be wrong or private."
	elseif status >= 500 then
		return "GitHub has a problem right now. Try again in a moment."
	end
	return `GitHub answered: {message}`
end

local function request(options)
	local reached, answer = pcall(lumos.fetch, options)
	if not reached then
		error(`GitHub could not be reached: {answer}.`, 0)
	end
	local isJson, body = pcall(lumos.decode, answer.text)
	if not isJson or type(body) ~= "table" then
		body = {}
	end
	local problem = if body.errors and not body.data then body.errors[1].message else body.message
	if answer.status >= 400 or problem then
		error(explain(answer.status, problem or `error {answer.status}`), 0)
	end
	return body
end

function github.graphql(query: string, variables: { [string]: string })
	local body = request({
		url = "https://api.github.com/graphql",
		headers = { Authorization = `Bearer {github.token()}` },
		body = { query = query, variables = variables },
	})
	return body.data
end

-- GraphQL needs a token, this does not.
function github.publicSearch(kind: string, query: string, limit: number)
	local body = request({
		url = `https://api.github.com/search/{kind}`,
		query = { q = query, per_page = limit },
		headers = { Accept = "application/vnd.github.text+json" },
	})
	return body.items
end

return github
