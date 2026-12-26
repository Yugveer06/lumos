"""Draws app/assets/icons: a Phosphor symbol on a gradient tile for every name.

Run it after changing ICONS, and add new names to app/src/icons.rs and to
`Icon` in crates/api/src/icon.rs. Symbols are filled where a solid shape can
still be recognized, and bold lines otherwise.
"""

import re
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
from urllib.request import urlopen

PHOSPHOR = "https://unpkg.com/@phosphor-icons/core@2.1.1/assets"

BLUE = "#5aaeff #1763e0"
CYAN = "#5fd3f7 #0a84c6"
TEAL = "#52dfcd #0b8f86"
GREEN = "#5fdc96 #0f9a5c"
AMBER = "#ffcb55 #e08a00"
ORANGE = "#ffa45c #e8550f"
RED = "#ff7d77 #d92c35"
PINK = "#ff8cc6 #d92b83"
VIOLET = "#b795ff #7441e6"
INDIGO = "#8c97ff #4a4be0"
GRAPHITE = "#666c79 #2c2f38"

ICONS = {
    "app": ("squares-four-fill", BLUE),
    "archive": ("archive-fill", AMBER),
    "arrow-down": ("arrow-fat-down-fill", GRAPHITE),
    "arrow-left": ("arrow-fat-left-fill", GRAPHITE),
    "arrow-right": ("arrow-fat-right-fill", GRAPHITE),
    "arrow-up": ("arrow-fat-up-fill", GRAPHITE),
    "audio": ("music-notes-fill", PINK),
    "bell": ("bell-fill", RED),
    "calculator": ("calculator-fill", GREEN),
    "camera": ("camera-fill", GRAPHITE),
    "check": ("check-fat-fill", GREEN),
    "clipboard": ("clipboard-text-fill", ORANGE),
    "clock": ("clock-fill", INDIGO),
    "code": ("code-bold", INDIGO),
    "color": ("palette-fill", PINK),
    "command": ("terminal-bold", GRAPHITE),
    "download": ("download-simple-bold", BLUE),
    "emoji": ("smiley-fill", AMBER),
    "eye": ("eye-fill", CYAN),
    "file": ("file-fill", GRAPHITE),
    "file-search": ("file-magnifying-glass-fill", CYAN),
    "folder": ("folder-fill", BLUE),
    "github": ("git-pull-request-bold", GRAPHITE),
    "globe": ("globe-hemisphere-west-fill", BLUE),
    "heart": ("heart-fill", RED),
    "home": ("house-fill", ORANGE),
    "image": ("image-fill", TEAL),
    "keyboard": ("keyboard-fill", GRAPHITE),
    "link": ("link-bold", INDIGO),
    "lock": ("lock-simple-fill", AMBER),
    "mail": ("envelope-simple-fill", BLUE),
    "map-pin": ("map-pin-fill", RED),
    "microphone": ("microphone-fill", RED),
    "minus": ("minus-bold", RED),
    "monitor": ("monitor-fill", TEAL),
    "moon": ("moon-fill", INDIGO),
    "package": ("package-fill", ORANGE),
    "pause": ("pause-fill", GRAPHITE),
    "pdf": ("file-pdf-fill", RED),
    "play": ("play-fill", GREEN),
    "plus": ("plus-bold", GREEN),
    "power": ("power-bold", RED),
    "puzzle": ("puzzle-piece-fill", VIOLET),
    "restart": ("arrow-clockwise-bold", ORANGE),
    "search": ("magnifying-glass-bold", CYAN),
    "settings": ("gear-six-fill", GRAPHITE),
    "sheet": ("table-fill", GREEN),
    "skip-back": ("skip-back-fill", GRAPHITE),
    "skip-forward": ("skip-forward-fill", GRAPHITE),
    "slides": ("presentation-fill", ORANGE),
    "snippet": ("quotes-fill", PINK),
    "sort": ("sort-ascending-bold", INDIGO),
    "star": ("star-fill", AMBER),
    "terminal": ("terminal-window-fill", INDIGO),
    "text-file": ("file-text-fill", BLUE),
    "trash": ("trash-fill", RED),
    "upload": ("upload-simple-bold", BLUE),
    "video": ("film-strip-fill", VIOLET),
    "volume": ("speaker-high-fill", PINK),
    "volume-off": ("speaker-slash-fill", GRAPHITE),
    "web": ("globe-simple-bold", CYAN),
    "wifi": ("wifi-high-bold", BLUE),
    "window": ("app-window-fill", TEAL),
    "x": ("x-bold", RED),
    "zap": ("lightning-fill", AMBER),
}

TILE = """<svg xmlns="http://www.w3.org/2000/svg" width="64" height="64" viewBox="0 0 64 64">\
<defs><linearGradient id="t" x1="0" y1="0" x2="0" y2="1"><stop stop-color="{light}"/><stop offset="1" stop-color="{dark}"/></linearGradient>\
<linearGradient id="e" x1="0" y1="0" x2="0" y2="1"><stop stop-color="#fff" stop-opacity=".5"/><stop offset=".5" stop-color="#fff" stop-opacity=".08"/><stop offset="1" stop-color="#fff" stop-opacity=".16"/></linearGradient></defs>\
<rect x="2" y="2" width="60" height="60" rx="16" fill="url(#t)"/>\
<rect x="3" y="3" width="58" height="58" rx="15" fill="none" stroke="url(#e)" stroke-width="2"/>\
{symbol}</svg>
"""


# The logo: the prompt with light coming out of it.
LOGO = """<g transform="translate(9.5 11.5) scale(2.16)" fill="none" stroke-linecap="round" stroke-linejoin="round">\
<path d="M3 4 9 9.5 3 15" stroke="#fff" stroke-width="1.9"/>\
<path d="M12 7.3 16 5.700M12.400 9.500H17M12 11.700 16 13.300" stroke="#6fa8ff" stroke-width="1.6"/></g>"""


def symbol(name: str) -> str:
    weight = name.rsplit("-", 1)[1]
    with urlopen(f"{PHOSPHOR}/{weight}/{name}.svg", timeout=30) as answer:
        paths = "".join(re.findall(r"<path[^>]*/>", answer.read().decode()))
    return f'<g transform="translate(13 13) scale(.1484)" fill="#fff">{paths}</g>'


def main() -> None:
    folder = Path(__file__).parent.parent / "app/assets/icons"
    logo = TILE.format(light="#3b3e4a", dark="#14151b", symbol=LOGO)
    (folder / "lumos.svg").write_text(logo, "utf8", newline="\n")
    with ThreadPoolExecutor(8) as pool:
        symbols = list(pool.map(symbol, (glyph for glyph, _ in ICONS.values())))
    for (name, (_, colors)), drawn in zip(ICONS.items(), symbols):
        light, dark = colors.split()
        tile = TILE.format(light=light, dark=dark, symbol=drawn)
        (folder / f"{name}.svg").write_text(tile, "utf8", newline="\n")


main()
