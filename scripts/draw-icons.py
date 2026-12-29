"""Draws app/assets/icons: a Lucide symbol on a coloured tile for every name.

Run it after changing ICONS, and add new names to app/src/icons.rs and to
`Icon` in crates/api/src/icon.rs. Menus show the symbol without its tile.
"""

import re
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
from urllib.request import urlopen

LUCIDE = "https://unpkg.com/lucide-static@1.31.0/icons"

BLUE = "#4a94f0 #2f78dd"
CYAN = "#35b0dc #1b8fbe"
TEAL = "#2fb3a5 #189487"
GREEN = "#3db678 #239a5e"
AMBER = "#eda52f #d48a12"
ORANGE = "#f0813f #dc6524"
RED = "#ea5f5c #d3423f"
PINK = "#e564a4 #cd4489"
VIOLET = "#9672ea #7a53d3"
INDIGO = "#6f79e8 #555ed2"
GRAPHITE = "#646a77 #4b505b"

ICONS = {
    "app": ("layout-grid", BLUE),
    "archive": ("archive", AMBER),
    "arrow-down": ("arrow-down", GRAPHITE),
    "arrow-left": ("arrow-left", GRAPHITE),
    "arrow-right": ("arrow-right", GRAPHITE),
    "arrow-up": ("arrow-up", GRAPHITE),
    "audio": ("music", PINK),
    "bell": ("bell", RED),
    "calculator": ("calculator", GREEN),
    "camera": ("camera", GRAPHITE),
    "check": ("check", GREEN),
    "clipboard": ("clipboard", ORANGE),
    "clock": ("clock", INDIGO),
    "code": ("code", INDIGO),
    "color": ("palette", PINK),
    "command": ("terminal", GRAPHITE),
    "download": ("download", BLUE),
    "emoji": ("smile", AMBER),
    "eye": ("eye", CYAN),
    "file": ("file", GRAPHITE),
    "file-search": ("file-search", CYAN),
    "folder": ("folder", BLUE),
    "github": ("git-pull-request", GRAPHITE),
    "globe": ("globe", BLUE),
    "heart": ("heart", RED),
    "home": ("house", ORANGE),
    "image": ("image", TEAL),
    "keyboard": ("keyboard", GRAPHITE),
    "link": ("link", INDIGO),
    "lock": ("lock", AMBER),
    "mail": ("mail", BLUE),
    "map-pin": ("map-pin", RED),
    "microphone": ("mic", RED),
    "minus": ("minus", RED),
    "monitor": ("monitor", TEAL),
    "moon": ("moon", INDIGO),
    "package": ("package", ORANGE),
    "pause": ("pause", GRAPHITE),
    "pdf": ("file-type", RED),
    "pencil": ("pencil", BLUE),
    "play": ("play", GREEN),
    "plus": ("plus", GREEN),
    "power": ("power", RED),
    "puzzle": ("puzzle", VIOLET),
    "restart": ("rotate-cw", ORANGE),
    "search": ("search", CYAN),
    "settings": ("settings", GRAPHITE),
    "sheet": ("table", GREEN),
    "shield": ("shield-check", TEAL),
    "skip-back": ("skip-back", GRAPHITE),
    "skip-forward": ("skip-forward", GRAPHITE),
    "slides": ("presentation", ORANGE),
    "snippet": ("quote", PINK),
    "sort": ("arrow-down-wide-narrow", INDIGO),
    "star": ("star", AMBER),
    "terminal": ("square-terminal", INDIGO),
    "text-file": ("file-text", BLUE),
    "trash": ("trash-2", RED),
    "upload": ("upload", BLUE),
    "video": ("film", VIOLET),
    "volume": ("volume-2", PINK),
    "volume-off": ("volume-x", GRAPHITE),
    "web": ("earth", CYAN),
    "wifi": ("wifi", BLUE),
    "window": ("app-window", TEAL),
    "x": ("x", RED),
    "zap": ("zap", AMBER),
}

TILE = """<svg xmlns="http://www.w3.org/2000/svg" width="64" height="64" viewBox="0 0 64 64">\
<defs><linearGradient id="t" x1="0" y1="0" x2="0" y2="1"><stop stop-color="{light}"/><stop offset="1" stop-color="{dark}"/></linearGradient></defs>\
<rect x="2" y="2" width="60" height="60" rx="15" fill="url(#t)"/>\
{symbol}</svg>
"""


# The logo: the prompt with light coming out of it.
LOGO = """<g transform="translate(9.5 11.5) scale(2.16)" fill="none" stroke-linecap="round" stroke-linejoin="round">\
<path d="M3 4 9 9.5 3 15" stroke="#fff" stroke-width="1.9"/>\
<path d="M12 7.3 16 5.700M12.400 9.500H17M12 11.700 16 13.300" stroke="#6fa8ff" stroke-width="1.6"/></g>"""


def symbol(name: str) -> str:
    with urlopen(f"{LUCIDE}/{name}.svg", timeout=30) as answer:
        drawing = re.search(r"<svg[^>]*>(.*)</svg>", answer.read().decode(), re.DOTALL)
    shapes = "".join(line.strip() for line in drawing[1].splitlines())
    return (
        '<g transform="translate(15 15) scale(1.4167)" fill="none" stroke="#fff" '
        f'stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round">{shapes}</g>'
    )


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
