# Changelog

All notable changes to this project will be documented in this file.

## 0.2.1 - 2026-12-25

- Added plugins for GitHub, browser bookmarks, recent projects, packages and Steam games, to copy from the `plugins` folder ([#4](https://github.com/Yugveer06/lumos/pull/4))
- Added a password setting for plugins, hidden while you type and encrypted by Windows ([#4](https://github.com/Yugveer06/lumos/pull/4))
- Fixed the emoji picker showing the wrong pictures after a search ([#4](https://github.com/Yugveer06/lumos/pull/4))
- Fixed the selected emoji being hidden in light themes and in Slate, and centered all of them ([#4](https://github.com/Yugveer06/lumos/pull/4))
- Fixed long settings pages that did not scroll with the mouse wheel, and descriptions that were cut off ([#4](https://github.com/Yugveer06/lumos/pull/4))
- Fixed the last result being selected instead of the first when a plugin takes a moment to answer ([#4](https://github.com/Yugveer06/lumos/pull/4))
- Fixed the previous version staying on the disk after an update ([#4](https://github.com/Yugveer06/lumos/pull/4))

## 0.2.0 - 2026-12-25

- Added a calculator for math, units, currencies, dates and time zones, right in the search box
- Added clipboard history for text, links, images, files and colors, with pinned entries
- Added snippets and quicklinks, each with its own alias and shortcut
- Added an emoji and symbol picker, a window switcher and file search
- Added plugins written in Luau, which can only do what you allow
- Added settings that you search like everything else, with three themes and three layouts
- Added keys that keep your hands on the home row: Alt with H, J, K and L, and Space followed by a letter
- Improved search, which leaves out scattered matches and brings back what you use often
- Improved memory use
- Fixed Start menu shortcuts that were opened without their arguments
- Fixed the tray icon disappearing when Explorer restarts
- Fixed updates behind a Windows proxy, and updates that failed half way

## [0.1.4](https://github.com/Yugveer06/lumos/compare/lumos-v0.1.3...lumos-v0.1.4) - 2026-08-12

### Added

- *(app)* open item actions popover on right click
- *(app)* search and launch indexed files from palette

## [0.1.3](https://github.com/Yugveer06/lumos/compare/lumos-v0.1.2...lumos-v0.1.3) - 2026-08-12

### Added

- *(app)* add actions and lumos popovers

### Fixed

- *(app)* keep footer primary action pinned while popover search filters
- *(app)* sync footer primary action on popover search filter

## [0.1.2](https://github.com/Yugveer06/lumos/compare/lumos-v0.1.1...lumos-v0.1.2) - 2026-08-12

### Fixed

- *(app)* consume is_visible param off-windows
- *(app)* cfg-gate windows-only bindings for linux clippy

## [0.1.1](https://github.com/Yugveer06/lumos/releases/tag/lumos-v0.1.1) - 2026-08-11

### Added

- *(app)* integrate update polling and swap-on-exit
- deliver Windows Lumos MVP with single-app release model

### Fixed

- *(repo)* resolve workspace path dependencies centrally

### Other

- *(docs)* align docs with lumos-v tags and release conventions

## [0.1.0](https://github.com/Yugveer06/lumos/releases/tag/lumos-v0.1.0) - 2026-08-11

### Added

- deliver Windows Lumos MVP with single-app release model
