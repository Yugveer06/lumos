"""Draws app/assets/icons: a Lucide symbol on a gradient tile for every name.

Run it after changing ICONS, and add new names to app/src/icons.rs and to
`Icon` in crates/api/src/icon.rs.
"""

import re
import sys
from pathlib import Path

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
    "app": ("LayoutGrid", BLUE),
    "archive": ("Archive", AMBER),
    "arrow-down": ("ArrowDown", GRAPHITE),
    "arrow-left": ("ArrowLeft", GRAPHITE),
    "arrow-right": ("ArrowRight", GRAPHITE),
    "arrow-up": ("ArrowUp", GRAPHITE),
    "audio": ("Music", PINK),
    "bell": ("Bell", RED),
    "calculator": ("Calculator", GREEN),
    "camera": ("Camera", GRAPHITE),
    "check": ("Check", GREEN),
    "clipboard": ("Clipboard", ORANGE),
    "clock": ("Clock", INDIGO),
    "code": ("CodeXml", INDIGO),
    "color": ("Palette", PINK),
    "command": ("Terminal", GRAPHITE),
    "download": ("Download", BLUE),
    "emoji": ("Smile", AMBER),
    "eye": ("Eye", CYAN),
    "file": ("File", GRAPHITE),
    "file-search": ("FileSearch", CYAN),
    "folder": ("Folder", BLUE),
    "github": ("GitPullRequest", GRAPHITE),
    "globe": ("Globe", BLUE),
    "heart": ("Heart", RED),
    "home": ("House", ORANGE),
    "image": ("Image", TEAL),
    "keyboard": ("Keyboard", GRAPHITE),
    "link": ("Link", INDIGO),
    "lock": ("Lock", AMBER),
    "mail": ("Mail", BLUE),
    "map-pin": ("MapPin", RED),
    "minus": ("Minus", RED),
    "monitor": ("Monitor", TEAL),
    "package": ("Package", ORANGE),
    "pause": ("Pause", GRAPHITE),
    "pdf": ("FileText", RED),
    "play": ("Play", GREEN),
    "plus": ("Plus", GREEN),
    "puzzle": ("Puzzle", VIOLET),
    "search": ("Search", CYAN),
    "settings": ("Settings", GRAPHITE),
    "sheet": ("Sheet", GREEN),
    "slides": ("Presentation", ORANGE),
    "snippet": ("TextQuote", PINK),
    "sort": ("ArrowDownAZ", INDIGO),
    "star": ("Star", AMBER),
    "terminal": ("SquareTerminal", INDIGO),
    "text-file": ("FileText", BLUE),
    "trash": ("Trash", RED),
    "upload": ("Upload", BLUE),
    "video": ("Film", VIOLET),
    "web": ("Globe", CYAN),
    "wifi": ("Wifi", BLUE),
    "window": ("AppWindow", TEAL),
    "x": ("X", RED),
    "zap": ("Zap", AMBER),
}

TILE = """<svg xmlns="http://www.w3.org/2000/svg" width="64" height="64" viewBox="0 0 64 64">\
<defs><linearGradient id="t" x1="0" y1="0" x2="0" y2="1"><stop stop-color="{light}"/><stop offset="1" stop-color="{dark}"/></linearGradient>\
<linearGradient id="e" x1="0" y1="0" x2="0" y2="1"><stop stop-color="#fff" stop-opacity=".5"/><stop offset=".5" stop-color="#fff" stop-opacity=".08"/><stop offset="1" stop-color="#fff" stop-opacity=".16"/></linearGradient></defs>\
<rect x="2" y="2" width="60" height="60" rx="16" fill="url(#t)"/>\
<rect x="3" y="3" width="58" height="58" rx="15" fill="none" stroke="url(#e)" stroke-width="2"/>\
<g transform="translate(13.4 13.4) scale(1.55)" fill="none" stroke="#fff" stroke-width="2.3" stroke-linecap="round" stroke-linejoin="round">{symbol}</g></svg>
"""


# The logo: the prompt with light coming out of it.
LOGO = """</g><g transform="translate(9.5 11.5) scale(2.16)" fill="none" stroke-linecap="round" stroke-linejoin="round">\
<path d="M3 4 9 9.5 3 15" stroke="#fff" stroke-width="1.9"/>\
<path d="M12 7.3 16 5.700M12.400 9.500H17M12 11.700 16 13.300" stroke="#6fa8ff" stroke-width="1.6"/>"""


def symbol(library: str, name: str) -> str:
    found = re.search(rf"property <Icon> {name}: \{{(.*?)\n    \}}", library, re.S)
    if not found:
        sys.exit(f"Lucide has no {name}")
    shorten = lambda number: f"{float(number[0]):.2f}".rstrip("0").rstrip(".")
    commands = re.findall(r'command: "([^"]+)"', found[1])
    return "".join(
        f'<path d="{re.sub(r"-?[0-9]*[.][0-9]+", shorten, command)}"/>'
        for command in commands
    )


def main() -> None:
    registry = Path.home() / ".cargo/registry/src"
    library = max(registry.glob("*/lucide-slint-1*/lucide.slint")).read_text("utf8")
    folder = Path(__file__).parent.parent / "app/assets/icons"
    logo = TILE.format(light="#3b3e4a", dark="#14151b", symbol=LOGO)
    (folder / "lumos.svg").write_text(logo, "utf8", newline="\n")
    for name, (glyph, colors) in ICONS.items():
        light, dark = colors.split()
        drawn = TILE.format(light=light, dark=dark, symbol=symbol(library, glyph))
        (folder / f"{name}.svg").write_text(drawn, "utf8", newline="\n")


main()
