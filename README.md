![Lumos: apps, files and answers, from the keyboard](.github/images/header.webp)

# Lumos

A fast keyboard launcher for Windows. Press a shortcut, type a few letters, and open an app, a file or
a command without touching the mouse. Written in Rust, without a browser inside.

## Install

1. Download `lumos-windows-x86_64.zip` from the [latest release](https://github.com/Yugveer06/lumos/releases/latest).
2. Unzip it into a folder that you can write to.
3. Run `lumos.exe`. From then on, `Alt Space` opens it, or `Ctrl Space` if another program uses that.

Lumos updates itself. It is not signed, so Windows may warn you the first time.

## What it does

- **Apps, files and open windows** in one search
- **Calculator** with units, currencies, dates and time zones: `2,5 eur to usd`, `40km`, `10pm ist`
- **Clipboard history** for text, links, images, files and colors
- **Snippets and quicklinks**, with web searches to start with
- **Emoji and symbols**
- **System commands** such as `lock screen`, `volume 40` and `empty recycle bin`, which asks first
- **Plugins** written in Luau, which can only do what you allow
- **Themes that change everything**, and every key within reach of the home row

<p align="center">
<a href=".github/images/themes.webp"><img src=".github/images/themes.webp" width="98.5%" alt="Make it yours: the launcher in the Terminal, Paper, Block and Islands themes"></a>
<a href=".github/images/calculator.webp"><img src=".github/images/calculator.webp" width="49%" alt="Ask in plain words: the calculator knows that February 2028 has 29 days"></a>
<a href=".github/images/clipboard.webp"><img src=".github/images/clipboard.webp" width="49%" alt="Copy now, paste later: text, links, colors, files and pictures in the clipboard history"></a>
<a href=".github/images/keys.webp"><img src=".github/images/keys.webp" width="49%" alt="Hands stay home: Alt with H, J, K and L goes back, down, up and opens"></a>
<a href=".github/images/emoji.webp"><img src=".github/images/emoji.webp" width="49%" alt="Say it with a sunflower: the emoji grid"></a>
<a href=".github/images/plugins.webp"><img src=".github/images/plugins.webp" width="49%" alt="Plugins that ask first: what a plugin may do, before it is turned on"></a>
<a href=".github/images/snippets.webp"><img src=".github/images/snippets.webp" width="49%" alt="Write it once: a snippet with placeholders"></a>
</p>

## Keys

| Keys | Effect |
|---|---|
| `Alt J`, `Alt K` | Down, up |
| `Alt L`, `Alt H` | Open, back |
| `Ctrl K` | All actions for the selected result |
| `Alt Enter` | Everything about it: facts, text and picture |
| `Ctrl Shift K` | What its plugin offers |
| `Ctrl Shift ,` | Set it up: shortcut, alias, on or off |
| `Ctrl P` | Choose what the list shows |
| `Ctrl 1` to `Ctrl 9` | Open that result |
| `Space`, then a letter | Open a command from the empty search box |
| `Ctrl ,` | Settings |

The arrow keys, `Enter` and `Escape` work as well.

## Privacy

Your clipboard history, file index and settings stay on your PC, in `%LOCALAPPDATA%\Lumos`. The
clipboard history is encrypted for your Windows account and goes after 7 days, or as soon as Lumos
closes if you like. There is no telemetry. Lumos itself goes online only to look for updates on GitHub and to download exchange
rates, which you can turn off. Plugins reach only the websites you allow.

## Plugins

[`plugins/`](plugins) holds plugins for GitHub, browser bookmarks, recent projects, packages, Steam games and a speed test.
To add one:

1. Run **Open Plugins Folder** in Lumos and copy the plugin's folder there.
2. Press `Ctrl ,`, find the plugin and read what it is allowed to do.
3. Press `Ctrl Enter` to turn it on.

[Writing Plugins](plugins/README.md) explains how to make your own. A plugin is a folder with two files.

## Build

You need [Rust](https://rustup.rs) and the Visual Studio Build Tools with C++.

```sh
cargo run --release -p app
cargo test --locked
cargo clippy --locked --all-targets -- -D warnings
```

## License

[GPL-3.0-or-later](LICENSE). Lumos builds on the work of others, listed in [Credits](CREDITS.md).
