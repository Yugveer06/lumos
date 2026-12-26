type Result = { at: number, ping: number, jitter: number, down: number, up: number, megabytes: number }

local SITE = "https://speed.cloudflare.com"
local KEPT = 50

local function results(): { Result }
	return lumos.storage.get("results") or {}
end

local function digits(megabits: number): string
	return string.format(if megabits < 10 then "%.1f" else "%.0f", megabits)
end

local function speed(megabits: number): string
	return `{digits(megabits)} Mbps`
end

local function summary(result: Result): string
	return `↓ {digits(result.down)}  ↑ {digits(result.up)} Mbps`
end

local function milliseconds(time: number): string
	return string.format("%.0f ms", time)
end

local function facts(result: Result): { { label: string, value: string } }
	return {
		{ label = "Download", value = speed(result.down) },
		{ label = "Upload", value = speed(result.up) },
		{ label = "Ping", value = milliseconds(result.ping) },
		{ label = "Jitter", value = milliseconds(result.jitter) },
		{ label = "Data Used", value = string.format("%.0f MB", result.megabytes) },
	}
end

local function measure()
	local seconds = if lumos.settings.light then 3 else 8
	local ping = lumos.measureSpeed({ kind = "ping", url = `{SITE}/__down?bytes=0`, from = 0, to = 0.1 })
	local down = lumos.measureSpeed({
		kind = "download",
		url = `{SITE}/__down?bytes=25000000`,
		seconds = seconds,
		from = 0.1,
		to = 0.55,
	})
	local up = lumos.measureSpeed({
		kind = "upload",
		url = `{SITE}/__up`,
		seconds = seconds,
		from = 0.55,
		to = 1,
	})
	local result: Result = {
		at = os.time(),
		ping = ping.milliseconds,
		jitter = ping.jitter,
		down = down.megabits,
		up = up.megabits,
		megabytes = down.megabytes + up.megabytes,
	}
	local kept = results()
	table.insert(kept, 1, result)
	while #kept > KEPT do
		table.remove(kept)
	end
	lumos.storage.set("results", kept)
	return { done = summary(result), action = { title = "Copy Result", copy = `{summary(result)}, {milliseconds(result.ping)} ping` } }
end

return {
	speed = function(query: string)
		local earlier = results()
		local items = {
			{
				id = "start",
				title = "Speed Test",
				kind = if lumos.settings.light then "Light" else "",
				icon = "zap",
				facts = if earlier[1]
					then facts(earlier[1])
					else { { label = "Takes", value = if lumos.settings.light then "About 10 seconds" else "About 20 seconds" } },
				actions = { { title = "Start", run = measure } },
			},
		}
		for _, result in earlier do
			table.insert(items, {
				id = `{result.at}`,
				title = summary(result),
				kind = os.date("%d.%m. %H:%M", result.at),
				icon = "clock",
				section = "Earlier Results",
				facts = facts(result),
				actions = {
					{ title = "Copy", copy = `{summary(result)}, {milliseconds(result.ping)} ping` },
					{
						title = "Delete",
						run = function()
							local kept = results()
							for position, other in kept do
								if other.at == result.at then
									table.remove(kept, position)
									break
								end
							end
							lumos.storage.set("results", kept)
							return "reload"
						end,
					},
				},
			})
		end
		return if query == "" then items else lumos.filter(items, query)
	end,
}
