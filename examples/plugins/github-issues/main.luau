return {
	search = function(query: string, filter: string)
		if query == "" then
			return {}
		end
		local headers = {}
		if lumos.settings.token ~= "" then
			headers.Authorization = `Bearer {lumos.settings.token}`
		end
		local found = lumos.getJson("https://api.github.com/search/issues", {
			query = { q = `{query} {filter}`, per_page = 30 },
			headers = headers,
		})

		local items = {}
		for _, issue in found.items do
			local repository = string.match(issue.repository_url, "repos/(.+)$")
			table.insert(items, {
				title = issue.title,
				subtitle = `{repository} #{issue.number}`,
				kind = if issue.pull_request then "Pull request" else "Issue",
				icon = "github",
				text = issue.body,
				facts = {
					{ label = "State", value = issue.state },
					{ label = "By", value = issue.user.login },
					{ label = "Comments", value = issue.comments },
				},
				actions = {
					{ open = issue.html_url },
					{ title = "Copy Link", copy = issue.html_url },
				},
			})
		end
		return items
	end,
}
