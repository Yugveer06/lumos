![Lumos: apps, files and answers, from the keyboard](.github/images/header.webp)

# Lumos

A fast command palette for Windows. Press a shortcut, type a few letters, and open an app, a file or
a command without touching the mouse. Written in Rust, without a browser inside.

## What it does

- **Apps, files and open windows** in one search
- **Calculator** with units, currencies, dates and time zones: `2,5 eur to usd`, `time in tokyo`
- **Clipboard history** for text, links, images, files and colors
- **Snippets and quicklinks**, and web searches
- **Emoji and symbols**
- **Plugins** written in Luau, which can only do what you allow
- **Themes and three layouts**

![Searching apps and files in Lumos](.github/images/search.webp)

![Asking the calculator for the days in February 2028](.github/images/calculator.webp)

## Install

1. Download `lumos-windows-x86_64.zip` from the [latest release](https://github.com/Yugveer06/lumos/releases/latest).
2. Unzip it into a folder that you can write to.
3. Run `lumos.exe` and press `Alt Space`, or `Ctrl Space` if another program uses that.

The program is not signed, so Windows may warn you the first time.

## Keys

| Keys | Effect |
|---|---|
| `Alt J`, `Alt K` | Down, up |
| `Alt L`, `Alt H` | Open, back |
| `Ctrl K` | All actions for the selected result |
| `Ctrl P` | Choose what the list shows |
| `Ctrl 1` to `Ctrl 9` | Open that result |
| `Space`, then a letter | Open a command from the empty search box |
| `Ctrl ,` | Settings |

The arrow keys, `Enter` and `Escape` work as well.

## Privacy

Your clipboard history, file index and settings stay on your PC, in `%LOCALAPPDATA%\Lumos`. There is
no telemetry. Lumos itself goes online only to look for updates on GitHub and to download exchange
rates, which you can turn off. Plugins reach only the websites you allow.

## Plugins

A plugin is a folder with two files. [Writing Plugins](plugins/README.md) explains how to
make one, next to plugins for GitHub, Steam, bookmarks, packages and recent projects.

## Build

You need [Rust](https://rustup.rs) and the Visual Studio Build Tools with C++.

```sh
cargo run --release -p app
cargo test --locked
cargo clippy --locked --all-targets -- -D warnings
```

## License

[GPL-3.0-or-later](LICENSE). Lumos builds on the work of others, listed in [Credits](CREDITS.md).
