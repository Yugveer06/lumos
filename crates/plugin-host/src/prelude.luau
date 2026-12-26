-- The part of the `lumos` library that is easier to write in the language itself.
local lumos, prepare, prepareTest = ...

-- Hands a request to the host, which continues here once there is an answer.
function lumos.fetch(options)
	if type(options) == "string" then
		options = { url = options }
	end
	local answer = coroutine.yield(prepare(options))
	if answer.error then
		error(answer.error, 2)
	end
	return answer
end

-- Measures the connection to a website that has a page for it. Says itself how far it is.
function lumos.measureSpeed(options)
	local answer = coroutine.yield(prepareTest(options))
	if answer.error then
		error(answer.error, 2)
	end
	return answer
end

function lumos.getJson(url, options)
	local request = if options then table.clone(options) else {}
	request.url = url
	local answer = coroutine.yield(prepare(request))
	if answer.error then
		error(answer.error, 2)
	end
	if answer.status >= 400 then
		local known, body = pcall(lumos.decode, answer.text)
		local reason = if known and type(body) == "table" then body.message else nil
		error(`the website answered {answer.status}{if type(reason) == "string" then ": " .. reason else ""}`, 2)
	end
	return lumos.decode(answer.text)
end

-- The items whose title or subtitle contains every word of the query.
function lumos.filter(items, query)
	local words = string.split(lumos.lower(query), " ")
	local found = {}
	for _, item in items do
		local text = lumos.lower(`{item.title} {item.subtitle or ""}`)
		local matches = true
		for _, word in words do
			if not string.find(text, word, 1, true) then
				matches = false
				break
			end
		end
		if matches then
			table.insert(found, item)
		end
	end
	return found
end
