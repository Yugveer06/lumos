# Changelog

All notable changes to this project will be documented in this file.

## 0.10.0 - 2026-12-30

- Fixed the calculator not answering `days from 18 oct` and similar questions without an end date ([#50](https://github.com/Yugveer06/lumos/pull/50))
- Fixed the calculator being a week off for questions like `hours until thursday 5pm` on a Thursday ([#51](https://github.com/Yugveer06/lumos/pull/51))
- Fixed the calculator ignoring the time in dates like `2026-12-24T09:00` ([#51](https://github.com/Yugveer06/lumos/pull/51))
- Fixed the calculator not answering `days until 29 feb` outside leap years ([#51](https://github.com/Yugveer06/lumos/pull/51))
- Fixed the calculator giving a negative number for ranges like `days between monday and today` ([#52](https://github.com/Yugveer06/lumos/pull/52))
- Improved the ranking of applications: those you use most stay first after Lumos restarts ([#54](https://github.com/Yugveer06/lumos/pull/54))
- Improved the ranking of what you no longer use: it moves down over time ([#54](https://github.com/Yugveer06/lumos/pull/54))
- Added Reset Ranking for files ([#54](https://github.com/Yugveer06/lumos/pull/54))
- Improved Recent: files opened from the Search Files page appear there too ([#54](https://github.com/Yugveer06/lumos/pull/54))
- Improved the Windows and Glass themes: the main action is calmer, and the selected emoji is easy to see ([#56](https://github.com/Yugveer06/lumos/pull/56))
- Fixed the accent colour being stronger than in Windows itself ([#57](https://github.com/Yugveer06/lumos/pull/57))
- Improved the icons: they all come from one set and are easier to recognize ([#58](https://github.com/Yugveer06/lumos/pull/58))
- Added the icons `shield` and `pencil` for plugins ([#58](https://github.com/Yugveer06/lumos/pull/58))
- Added conversions without a target: type `40km`, `10pm ist` or `$100` to see it in miles, your time or your currency ([#59](https://github.com/Yugveer06/lumos/pull/59))
- Improved the Windows theme: it looks like Windows Search, with filters beside each other, a card for the selected result and a more see-through background ([#60](https://github.com/Yugveer06/lumos/pull/60))
- Fixed menus being cut off in themes that have the search box at the bottom ([#60](https://github.com/Yugveer06/lumos/pull/60))
- Improved the calculator: almost every theme shows the answer in its own style ([#61](https://github.com/Yugveer06/lumos/pull/61))
- Added the Fluent theme, which looks like the new search of Windows ([#62](https://github.com/Yugveer06/lumos/pull/62))
- Improved long searches: more of the text is visible, and the mouse wheel moves along it ([#62](https://github.com/Yugveer06/lumos/pull/62))
- Improved long calculations, which are shown on several lines in some themes ([#62](https://github.com/Yugveer06/lumos/pull/62))
- Added scrollbars that match each theme, which your own themes can describe as well ([#63](https://github.com/Yugveer06/lumos/pull/63))
- Changed the mouse wheel to move by whole rows in the 2000 and Terminal themes ([#63](https://github.com/Yugveer06/lumos/pull/63))

## 0.9.0 - 2026-12-27

- Added Keep History: the clipboard history now stays for 7 days after Lumos closes, encrypted for your Windows account. Choose how long in Settings, or Until Lumos Closes as before ([#48](https://github.com/Yugveer06/lumos/pull/48))
- Added Pause Clipboard Recording, and a setting for it. The history says when it is paused ([#47](https://github.com/Yugveer06/lumos/pull/47))
- Improved pinned clipboard entries, which are encrypted now ([#48](https://github.com/Yugveer06/lumos/pull/48))
- Improved the memory used by copied pictures, which are read only when needed ([#48](https://github.com/Yugveer06/lumos/pull/48))
- Fixed the clipboard still being recorded after Clipboard History was turned off ([#47](https://github.com/Yugveer06/lumos/pull/47))

## 0.8.1 - 2026-12-27

- Added a Turn On button for fallback commands that are turned off ([#45](https://github.com/Yugveer06/lumos/pull/45))
- Improved web searches: DuckDuckGo, Google and Bing are quicklinks now, which you can change, delete and add to ([#45](https://github.com/Yugveer06/lumos/pull/45))
- Fixed fallback commands that could not be used after Web Searches was turned off ([#45](https://github.com/Yugveer06/lumos/pull/45))

## 0.8.0 - 2026-12-27

- Added fallback commands: below all results, use what you typed with a web search, a page, a quicklink, an app or any other command. Choose and sort them in Settings, in place of the Default Fallback setting ([#40](https://github.com/Yugveer06/lumos/pull/40))
- Added `[skin.empty]` and `when = "results"` for themes ([#43](https://github.com/Yugveer06/lumos/pull/43))
- Improved what you see when nothing is found: it says why, and Enter does what helps, such as searching everything or trying again ([#43](https://github.com/Yugveer06/lumos/pull/43))
- Fixed the window no longer reacting after pressing Ctrl K or Ctrl P quickly several times ([#41](https://github.com/Yugveer06/lumos/pull/41))
- Fixed rows being cut off just before the line they scroll under, in the results, menus and Settings ([#42](https://github.com/Yugveer06/lumos/pull/42))
- Fixed a gap around the rows of menus in Settings in Ink and other themes with square corners ([#42](https://github.com/Yugveer06/lumos/pull/42))
- Fixed lists of choices in Settings being far too wide in Ink ([#38](https://github.com/Yugveer06/lumos/pull/38))
- Fixed the hint in Settings running out of its field in Terminal and Paper ([#38](https://github.com/Yugveer06/lumos/pull/38))
- Fixed switches in Ink, whose knob could not be seen ([#38](https://github.com/Yugveer06/lumos/pull/38))

## 0.7.0 - 2026-12-27

- Added Windows settings and Control Panel tasks to the search, with a filter of their own ([#35](https://github.com/Yugveer06/lumos/pull/35))
- Added Show Details (`Alt Enter`), which shows all facts, the whole text and the picture of a result in every theme ([#32](https://github.com/Yugveer06/lumos/pull/32))
- Added Commands to the filter beside the search box, which lists everything Lumos and its plugins can do ([#30](https://github.com/Yugveer06/lumos/pull/30))
- Added shortcuts for Google Search, Bing and DuckDuckGo, which are in the Commands filter too ([#33](https://github.com/Yugveer06/lumos/pull/33))
- Added `details = false` for plugins that want to leave out Show Details ([#32](https://github.com/Yugveer06/lumos/pull/32))
- Improved choices in Settings, which open a list with a search ([#36](https://github.com/Yugveer06/lumos/pull/36))
- Improved menus in Settings, which follow the theme ([#36](https://github.com/Yugveer06/lumos/pull/36))
- Improved snippets in the main search, which show their whole text ([#32](https://github.com/Yugveer06/lumos/pull/32))
- Improved Emoji and forms, which have the bottom bar of the theme in Ink, Terminal, Paper, Block and 2000 ([#32](https://github.com/Yugveer06/lumos/pull/32))
- Improved lists of names in Settings, such as ignored folders: a name is added only with Enter ([#31](https://github.com/Yugveer06/lumos/pull/31))
- Fixed the Windows alert sound at every key typed into Lumos right after it was started ([#34](https://github.com/Yugveer06/lumos/pull/34))
- Fixed Escape doing nothing in Settings after scrolling away from what had the focus ([#31](https://github.com/Yugveer06/lumos/pull/31))
- Fixed Tab skipping text fields in Settings that are out of view ([#31](https://github.com/Yugveer06/lumos/pull/31))
- Fixed long names running over the text beside them ([#36](https://github.com/Yugveer06/lumos/pull/36))
- Fixed the last action running out of the window in Ink and Terminal ([#32](https://github.com/Yugveer06/lumos/pull/32))

## 0.6.0 - 2026-12-27

- Added themes that change everything: Windows, Beam, Islands, Ink, Terminal, Paper, Block and 2000. Windows is the new default
- Added a way to write such themes yourself, with a guide in the themes folder
- Added a shortcut, an alias and an off switch for every application
- Added the plugin of the selected result at the bottom left, with what else it offers
- Added groups, icons, `Set Shortcut`, `Configure` and `Turn Off` to the actions of commands
- Added tooltips
- Added a setting for the screen that Lumos opens on: the one with the mouse, with the active app, or the main one
- Added shortcuts for commands that act right away, such as Toggle Mute and Lock Screen
- Improved shortcuts, which can use any key now, such as `Win+.`
- Improved opening with more than one screen: Lumos opens on the one with the mouse pointer, not always on the main one
- Improved deleting a snippet or quicklink, and resetting the shortcut that opens Lumos, which ask first
- Improved the messages about updates, which say what went wrong, such as a damaged download or a full disk
- Improved Settings, which says so when the chosen theme no longer exists
- Removed the Slate and Ember themes and the Layout setting
- Fixed most apps from the Microsoft Store not being found
- Fixed an empty window after showing the desktop with `Win+,`
- Fixed plugin searches that never finished when they reported progress
- Fixed actions offered after another one running without asking first
- Fixed date ranges in the calculator that cross into a new year or week, such as `20 dec to 5 jan`
- Fixed ignored clipboard apps not being recognized when written like `KeePass.EXE`
- Fixed Enter and shortcuts acting in Settings when a search finds nothing
- Fixed bookmarks and remote projects with the same title sharing their status
- Fixed a possible crash when checking whether Lumos opens at login
- Fixed `Ctrl X` deleting the selected result while text in the search box was selected
- Fixed the selection jumping to the first result shortly after Lumos starts
- Fixed one failed start erasing how often an app or file was used, and apps opened with a shortcut missing from Recent

## 0.5.1 - 2026-12-26

- Added game mode: while you play, Lumos uses no shortcuts and listens to no keys. Games are recognized by themselves
- Improved the search for commands: `shutdown`, `reboot`, `sign out` or `empty trash` find what they mean
- Added other names for commands of plugins
- Fixed Settings jumping to the first entry after a click on Check for Updates

## 0.5.0 - 2026-12-26

- Added shortcuts that Windows keeps for itself, such as `Win+V`, which Lumos now takes over
- Added the Windows key alone as the shortcut that opens Lumos
- Added a super key: hold Caps Lock, Right Ctrl or Right Shift for shortcuts of your own
- Fixed a long search pushing the filter out of the window, and its end being out of sight
- Fixed Lumos opening without the focus when another program started it

## 0.4.2 - 2026-12-26

- Added a menu to the tray icon
- Improved starting: Lumos opens by itself, except when it starts at login, and opening it twice shows the one that runs
- Improved quitting, which no longer starts Lumos again after an update
- Fixed the window following the mouse and ignoring clicks after it was dragged
- Fixed a crash at the very end of quitting

## 0.4.1 - 2026-12-26

- Added a speed test plugin, to copy from the `plugins` folder
- Added a way for plugins to measure the speed of a connection
- Improved the lists of plugins, which show at once what an action changed

## 0.4.0 - 2026-12-26

- Added updates as the first result once one is ready: Enter installs it and restarts Lumos
- Added a Check for Updates command, and a button in Settings that installs what was found
- Added system commands: lock, sleep, hibernate, shut down, restart, log out, displays off, sound, microphone, media, dark mode, Show Desktop, hidden files and the Recycle Bin
- Added `volume 40` to set the volume
- Fixed shortcuts for Lumos's own commands, such as Lumos Settings, that did nothing

## 0.3.0 - 2026-12-26

- Added progress for actions that take a while, with the result or the reason of a failure at the item, and Try Again
- Added a message at the bottom of the screen for actions that go on after Lumos is closed, and "Happening Now" at the top when it opens again
- Added four signs for progress: a circle, an outline, rays or a number. Themes choose one, and Settings can override it
- Added progress, results and questions before risky actions for plugins
- Fixed a slow plugin action pasting into or closing the wrong window

## 0.2.1 - 2026-12-25

- Added plugins for GitHub, browser bookmarks, recent projects, packages and Steam games, to copy from the `plugins` folder
- Added a password setting for plugins, hidden while you type and encrypted by Windows
- Fixed the emoji picker showing the wrong pictures after a search
- Fixed the selected emoji being hidden in light themes and in Slate, and centered all of them
- Fixed long settings pages that did not scroll with the mouse wheel, and descriptions that were cut off
- Fixed the last result being selected instead of the first when a plugin takes a moment to answer
- Fixed the previous version staying on the disk after an update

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
