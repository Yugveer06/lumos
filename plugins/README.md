# Writing Plugins

A plugin is a folder with two files: `plugin.toml` says what it is, `main.luau` says what it does.
Plugins are written in [Luau](https://luau.org), a small language that grew out of Lua. Lumos draws
everything, so a plugin looks right in every theme and layout and works with the keyboard without
doing anything for it.

## Start

1. Run **Create Plugin** in Lumos and give it a name.
2. Run **Open Plugins Folder** and open the new folder in your editor.
3. Change `main.luau`, save, and open your command again. There is nothing to build or restart.

To use a plugin from someone else, put its folder there too. It stays off until you turn it on in
Settings, where you see what it is allowed to do.

The plugins in this folder are good to learn from: `steam` is the smallest and reads files, `packages`
asks websites, `recent-projects` reads databases and starts programs, `bookmarks` remembers what it read,
and `github` uses an access token and several files.

## plugin.toml

```toml
[plugin]
id = "sam.weather"            # author.name in small letters
name = "Weather"
description = "The forecast for any city"
author = "Sam"
version = "1.0.0"
website = "https://github.com/sam/weather"  # View Source and Report a Problem; may be left out

[capabilities]
required = ["network:api.example.com"]

[[commands]]
id = "forecast"               # the function in main.luau
title = "Weather Forecast"    # what people type to find it
mode = "ListView"
keyword = "weather"           # "weather berlin" searches it from anywhere
other_names = ["Temperature"]  # what else people may type to find it

[[settings.fields]]
key = "unit"                  # lumos.settings.unit
type = "Select"
label = "Unit"
default = "celsius"
options = [
  { value = "celsius", label = "Celsius" },
  { value = "fahrenheit", label = "Fahrenheit" },
]
```

| Mode | The function gets | and returns |
|---|---|---|
| `ListView` | what is in the search box | a list of items |
| `GridView` | the same | items whose `icon` is the text on the tile |
| `NoView` | nothing | what to do, such as `{ copy = "text" }` |

Plugins never add results to the main search by themselves. With a `keyword`, people get to them by
name: `zed notes` shows the first results of that one plugin right in the main search. The alias that
people can set themselves in Settings works the same way.

Settings can be `Boolean`, `String`, `Password`, `Integer`, `Float`, `Select`, `StringList` or `PathList`.
Use `Password` for access tokens: it is hidden, and encrypted where it is stored.

## main.luau

```lua
return {
	forecast = function(query: string)
		local days = lumos.getJson("https://api.example.com/forecast", { query = { city = query } })
		local items = {}
		for _, day in days do
			table.insert(items, { title = day.name, subtitle = day.weather, copy = day.weather })
		end
		return items
	end,
}
```

The function runs again whenever the search text changes. Waiting for a website does not block
anything, and Lumos drops searches that typing has made pointless.

### Filters

A command can offer a list beside the search box, which `Ctrl P` opens. The function gets the `id` of
the chosen one after the search text. The first is chosen at the start, or with `remembers_filter`
the one used last:

```toml
remembers_filter = true
filters = [
  { id = "week", title = "This Week", icon = "clock" },
  { id = "today", title = "Today", icon = "🌤️" },
]
```

```lua
forecast = function(query: string, filter: string)
```

### Items

Every item with facts, text or a long subtitle has **Show Details** (`Alt Enter`), which shows all of it in every
theme. Put `details = false` into `[[commands]]` if a page has no use for that.

| Field | Meaning |
|---|---|
| `title` | Required |
| `subtitle`, `kind` | Smaller text beside it, and a word for what it is |
| `icon` | A name from [the list below](#icons). Without one, it is that of the command |
| `section` | Heading; items of one section must follow each other |
| `text` | Longer text for the side pane |
| `facts` | `{ { label = "By", value = "Sam" } }`, shown below it |
| `id` | What it is recognized by in the next search. Only needed if its title or subtitle changes |
| `actions` | What can be done with it. The first runs on Enter, the second on Ctrl+Enter |

### Actions

Each action has a `title`, perhaps a `shortcut` such as `"Ctrl Shift C"` (`Ctrl K`, `Ctrl P` and `Ctrl ,`
belong to Lumos), and one of these:

| Field | Effect |
|---|---|
| `open = url` | Opens a website |
| `copy = text` | Copies it |
| `paste = text` | Pastes it into the program used before |
| `reveal = path` | Shows a file in its folder |
| `launch = { program, ... }` | Starts a program with arguments; needs `run:` |
| `run = function` | Calls the function |

With `confirm = "Delete report.pdf?"`, Lumos asks that before it does anything.

A function can return `"reload"` to search again, one of the effects above, or nothing to close
Lumos. An item with a single action can hold it directly: `{ title = "Hi", copy = "Hi" }`.

### Things that take a while

Lumos shows by itself that a function is still running, and lets the user do something else in the
meantime. The function can say how far it is and what came of it:

```lua
run = function()
	for index, part in parts do
		lumos.progress("Downloading", (index - 1) / #parts)
		lumos.fetch(part)
	end
	return { done = "Downloaded", action = { title = "Open", open = address } }
end
```

Leave out the number where nobody can know it. Return `{ failed = "No connection" }` if it did not
work out. `action` is what Enter does next, and can be anything from the table above; after a failure it
is Try Again unless you say otherwise. A word or two are enough for `done` and `failed`. Where all this
appears, also while Lumos is closed, is up to Lumos and the theme of the user.

After `done`, the items are asked for again, so new ones appear by themselves.

### Icons

Plugins, commands, items and filters use the same names; filters also take an emoji:

`app`, `archive`, `arrow-down`, `arrow-left`, `arrow-right`, `arrow-up`, `audio`, `bell`, `calculator`,
`camera`, `check`, `clipboard`, `clock`, `code`, `color`, `command`, `download`, `emoji`, `eye`, `file`,
`file-search`, `folder`, `github`, `globe`, `heart`, `home`, `image`, `keyboard`, `link`, `lock`,
`mail`, `map-pin`, `microphone`, `minus`, `monitor`, `moon`, `package`, `pause`, `pdf`, `pencil`, `play`,
`plus`, `power`, `puzzle`, `restart`, `search`, `settings`, `sheet`, `shield`, `skip-back`, `skip-forward`,
`slides`, `snippet`, `sort`, `star`, `terminal`, `text-file`, `trash`, `upload`, `video`, `volume`,
`volume-off`, `web`, `wifi`, `window`, `x`, `zap`

### The `lumos` library

| Call | Result |
|---|---|
| `lumos.getJson(url, options?)` | The decoded answer; an error if the website reports one |
| `lumos.fetch(options)` | `{ status, text }` |
| `lumos.measureSpeed(options)` | `{ milliseconds, jitter }` for `kind = "ping"`, `{ megabits, megabytes }` for `"download"` and `"upload"` |
| `lumos.filter(items, query)` | The items that contain every word |
| `lumos.lower(text)` | In small letters, also for letters such as `Ü`, which `string.lower` leaves alone |
| `lumos.progress(text?, part?)` | Says what an action is doing, and how far it is from 0 to 1 |
| `lumos.settings` | The plugin's settings |
| `lumos.storage.get(key)`, `.set(key, value)` | Remembers values between runs |
| `lumos.readFile(path)` | The content, or `nil` if there is no such file; an error if it cannot be read |
| `lumos.exists(path)` | Whether there is a file or folder |
| `lumos.queryDatabase(path, sql, values?)` | Rows of a SQLite database, which is never changed |
| `lumos.folders` | `home`, `localAppData`, `appData`, `programFiles`, `windows` |
| `lumos.encode(value)`, `lumos.decode(text)` | To and from JSON; an empty table is written as `{}` |
| `lumos.encodeUrl(text)` | Safe to put into an address |

`measureSpeed` takes a `url` that answers with, or accepts, a lot of data, and perhaps `seconds` and
`connections`. It shows the speed while it measures; `from` and `to` say which part of the whole action it
is. See the `speed-test` plugin.

Options of a request: `url`, `method`, `query`, `headers` and `body`. A table as `body` is sent as
JSON. Only `https://` works. `require("./other")` loads `other.luau` from the same folder.

## Permissions

Without any, a plugin can show results and do what the user picks. Everything else is asked for:

| Permission | Allows |
|---|---|
| `network:api.example.com` | That host. `network:*.example.com` is everything below it, `network:*` everything |
| `files.read:{home}/Notes/` | Reading that folder. `*` stands for anything: `files.read:*/.git/HEAD` |
| `files.see` | Asking whether files exist, but not reading them |
| `run:{programFiles}/App/app.exe` | Starting that program |

Names in braces are those of `lumos.folders`. When a plugin asks for something new, Lumos turns it
off until the user agrees again.

A plugin that may start a program can do whatever that program can. Ask for as little as you need:
people see the list before they turn the plugin on.

## Trying it without Lumos

From a copy of this repository, this prints what a plugin shows, and only says what an action would do:

```sh
cargo run -p app --example try-plugin -- plugins/github search "some words"
cargo run -p app --example try-plugin -- plugins/github search "some words" filter-id --run 1 2
```

The second one runs the second action of the first item. Set a variable such as `LUMOS_SETTING_token` to
change a setting, or `LOCALAPPDATA` to read made-up files instead of your own.

## Limits

- Two seconds of computing without an answer, 64 MB of memory, 500 items.
- Websites have 10 seconds to answer, with at most 8 MB.
- The process ends after five minutes without use. Keep what matters in `lumos.storage`.

## When something is wrong

The page shows the message and the line, such as `main.luau:12: attempt to index nil with 'name'`. A
folder that Lumos cannot use is listed under Settings → Plugins with the reason. `print` writes to
the terminal if Lumos was started from one.
