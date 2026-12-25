-- Save this file and open the command again to see what you changed.

return {
	-- Called whenever the search text changes. Returns what to show.
	search = function(query: string)
		local items = {
			{
				title = "Hello from your plugin",
				subtitle = "Enter copies this text",
				icon = "text-file",
				copy = "Hello!",
			},
			{
				title = "Open a website",
				icon = "web",
				actions = {
					{ title = "Open Luau", open = "https://luau.org" },
					{ title = "Copy Link", copy = "https://luau.org" },
				},
			},
		}
		return lumos.filter(items, query)
	end,
}
