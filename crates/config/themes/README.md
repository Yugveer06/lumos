# Themes

A theme is one `.toml` file in the themes folder. It can change a few colours, or draw the
launcher from nothing: its shape, where results are, menus, keys, and how it all moves.
It holds no code, so a theme from someone else is safe to try.

Settings → Appearance opens the folder. While Lumos is open, it shows your changes as soon as
you save. A file with a mistake is listed there with the reason.

## Colours and fonts

Everything you leave out comes from the Glass theme.

```toml
name = "Mine"
layout = "side-view"        # or best-match, columns; for your own, see below
progress = "circle"         # or outline, rays, number
window_corners = "round"    # or small, square
radius = 6                  # 0 to 16
row_height = 28             # 20 to 48
font_size = 13
font = "Segoe UI"
heading_font = "Segoe UI"
code_font = "Consolas"

[dark]
accent = "system"           # or a colour
background = "#14161ce8"    # the last two digits are how solid it is
layer = "#ffffff0a"         # panes and bars
raised = "#ffffff14"        # buttons and keys
line = "#ffffff14"
text = "#ffffff"
text_secondary = "#c8c8c8"
text_muted = "#9a9a9a"
selection = "#ffffff14"
selection_edge = ["#ffffff30"]
menu = "#1c1e24"
error = "#ff9c8f"
```

Write `[dark]`, `[light]` or both. With both, the theme follows Windows and the choice in
Settings. With only one, it looks the same all the time.

## Your own launcher

`[skin]` replaces the whole launcher with what you describe. This one is complete:

```toml
name = "Tiny"

[skin]
width = 500
height = 300
parts = [
  { background = "background" },
  { show = "handle", height = 10 },
]

[skin.search]
x = 20
y = 12
width = -20
height = 32
size = 18

[skin.results]
x = 10
y = 54
width = -10
height = -40
row_height = 30
parts = [
  { when = "selected", radius = 8, background = "accent" },
  { show = "icon", x = 8, y = 5, width = 20, height = 20 },
  { show = "title", when = "not-selected", x = 38, width = -8 },
  { show = "title", when = "selected", x = 38, width = -8, color = "on-accent" },
]

[skin.actions]
x = 18
y = -34
width = -18
height = 28
gap = 14
text = "{title}  {keys}"
first = { height = 24, weight = 600 }
other = { height = 24, color = "text-muted", hover_color = "text" }
```

**Lengths** are pixels at a scale of 100 %. An `x` or `y` below zero counts from the right or
lower edge. A `width` or `height` that is left out reaches to that edge, and one below zero
stops that far before it.

**Colours** are names of the palette (`background`, `layer`, `raised`, `line`, `text`,
`text-secondary`, `text-muted`, `selection`, `menu`, `error`, `accent`, `on-accent`) or written
like `#rrggbb` and `#rrggbbaa`. `menu 60%` lets the rest through.

| `[skin]` | |
| --- | --- |
| `width`, `height` | 300 to 1600 and 160 to 1200 |
| `is_clear` | The desktop shows wherever you draw nothing, sharp, or blurred behind parts with `behind` |
| `page` | `{ x, y, width, height }` of grids and forms; otherwise where results are |
| `parts` | What is drawn, from back to front; results, search and actions are on top |

### Parts

Everything is made of parts: a box, with something in it.

| | |
| --- | --- |
| `show` | See below; a plain box if left out |
| `when` | See below; always if left out |
| `x`, `y`, `width`, `height`, `turn` | Place, and degrees it is turned clockwise |
| `background`, `background_end`, `angle` | A colour, or a gradient between two |
| `border`, `thickness`, `radius` | |
| `behind` | `blurred` makes frosted glass of a see-through box: for parts of a skin that `is_clear`, and the `frame` of the menu |
| `edge` | `raised` or `sunken`, as in old programs |
| `shadow`, `shadow_x`, `shadow_y`, `shadow_blur` | Without blur it is a hard copy of the box |
| `font`, `size`, `weight`, `slant`, `spacing`, `color` | `slant = "italic"`; `spacing` is between letters |
| `align`, `padding`, `wraps` | `left`, `center` or `right` |
| `after_title` | It begins this far behind the title, instead of at `x` |
| `inset` | Room between the edge of `filter` or `location` and the button inside, which lights up |
| `hugs` | The box is only as wide as its text |
| `before`, `after`, `letters` | Text around it; `letters = "small"` or `"large"` |
| `is_symbol` | Draws icons of Lumos in `color` alone, and Enter and Shift on keys as arrows |
| `file` | A picture beside the theme, for `show = "picture"` |
| `opacity` | 0 to 1 |
| `layer` | `above` draws it over results, grids and forms |
| `selected` | In results: `{ size = 20 }` changes these fields while it is selected, and moves between the two |
| `enter`, `delay`, `loop`, `loop_time` | See Motion |
| `place` | See Results |

| `show` | |
| --- | --- |
| `text`, `picture` | Your own `text` or `file` |
| `icon`, `title`, `subtitle`, `kind`, `index` | Of the result it is in, elsewhere of the selected one |
| `used` | When a result was last used, and its kind: `4 days ago • App` |
| `state`, `progress` | How an action is doing; until then `state` is the kind, `progress` nothing |
| `preview`, `facts` | More about the selected result |
| `details` | Everything about it, scrolled if there is too much. In results, with `when = "details"` |
| `count`, `message`, `filter` | Number of results, what Lumos has to say, the chosen filter |
| `location` | The open page, or the plugin that the selected result is from, and how an action goes. Opens the menu of that plugin. Without one, Lumos puts it at the bottom left |
| `menu`, `filter`, `close`, `handle` | Can be clicked; `menu` is the logo and goes back inside pages, `handle` moves the window |
| `filters` | All filters beside each other, the chosen one in the accent colour; the name of the page where there are none |
| `keys`, `short`, `check` | In menus: the keys as caps, or in a word such as `^K`, and a tick on what is chosen |

| `when` | In a result or menu | Elsewhere |
| --- | --- | --- |
| `selected` | It is selected | The selected result has a preview |
| `not-selected` | It is not | It has none |
| `hovered` | The pointer is on it | |
| `details` | Its details are open inside of it, see `details_height` | |
| `list`, `results` | | No grid or form is open; for `results`, something was found as well |
| `page` | | A grid or form is open |

### Search, results and actions

`[skin.search]` is where to type. `caret` is the width of the text cursor.

`[skin.results]` has a place, and `parts` that are drawn for every result.

| | |
| --- | --- |
| `row_height` | 14 to 300 |
| `columns` | Results beside each other |
| `growth` | How much taller the selected one is |
| `details_height` | How much taller it gets for its details at most, which open inside of it then instead of as a page |
| `least_height` | With few results, the launcher gets lower, but leaves them this much. What begins above them moves down. Only if the search is below them, and without `places` |
| `section_x` | Where names of sections begin |
| `section` | One part, for how they are written: `font`, `size`, `weight`, `color` |
| `end` | Free space behind the last one, for what floats above |
| `hides_scrollbar` | No scrollbar beside the results |
| `places`, `row_width` | The exact spot of each result, for circles, arcs or anything else |

With `places = [{ x = 10, y = 20 }, …]`, further results are on more pages. Arrow keys go
through them in the order you list them. A part of `[skin]` with `place = 2` is about the result
in the second one: it is gone when there is none, and `selected` means that one. Lines from the
middle of a circle are thin parts with `place` and `turn`.

`[skin.empty]` is one part, for when nothing was found: where to say so, and with `align`, `font`,
`size` and the like, how. Without it, that is where the results begin, in the middle. Give lines and
boxes that belong to results `when = "results"`, so that they are gone then.

`[skin.actions]` has a place, `align`, `gap`, `most` (so many before the menu), `frame` (one part
behind all of them, which then float above everything), `has_keys` (caps behind the text), `text` with
`{title}`, `{keys}` and `{short}`, and the parts `first` and `other`. Those can have
`hover_background` and `hover_color`. `is_column` puts them below each other, `is_in_result`
into the selected result.

`[skin.calculation]` is how a calculation looks: its `height` (14 to 600), and `parts` that can also
`show` `expression` (what was typed), `answer`, and `about` (such as a date, often empty). It takes the
place of the first result. If the theme has a `preview` that is at least 300 wide, it is drawn
in there instead, and needs no `height`.

### Menus, keys, buttons, fields and tiles

`[skin.menu]` is used for actions, filters, Lumos itself, letters after Space, and the tray icon.

| | |
| --- | --- |
| `x`, `y` | Leave out to open it beside what opened it. A `y` below zero is where it ends |
| `width`, `row_height` | 120 to 800, and 14 to 80 |
| `height` | At least this high |
| `head`, `padding` | Height of its search, and space around its entries |
| `hides_lines` | No lines between groups, if your entries have lines anyway |
| `search_is_below` | The search is below the entries |
| `frame`, `search` | Parts |
| `parts` | Drawn for every entry |

These are single parts, and each is optional:
`[skin.key]` (its `x` is the space between two), `[skin.button]`, `[skin.first_button]`,
`[skin.field]`, `[skin.focused_field]`, `[skin.tile]`, `[skin.selected_tile]`.

### Scrollbar

`[skin.scrollbar]` is at the right edge of lists, pages and menus. Without it, there is a plain one.

| | |
| --- | --- |
| `width` | 4 to 40; where it reacts to the pointer |
| `thumb` | A part that shows where you are. `selected = { width = 6 }` changes it while the pointer is on the bar |
| `track` | A part below the thumb. A `text`, such as `░`, is repeated from top to bottom |
| `button` | A part, for one at each end, with an arrow in its `color`. Its `height` counts |
| `fades` | It is only there while something moves, or the pointer is on it |

`x` counts from the left edge of the bar. With `when = "selected"`, `track` and `button` are only there
while the pointer is on the bar.

### Motion

| `[skin.motion]` | Up to 1000 milliseconds |
| --- | --- |
| `time`, `distance` | How long parts with `enter` take, and from how far |
| `ease` | `smooth`, `fluid`, `spring`, `linear`, `back` (a little too far, then back) or `steps` |
| `cascade` | Each result comes in this much after the one before |
| `glide` | How fast the spring is that takes the selection to another result |
| `damping` | 1 stops without swinging, 0.3 swings a lot |
| `stretch` | How far the selection is drawn out on its way |
| `scrolls_in_rows` | The mouse wheel moves lists by whole rows at once instead of gliding |

`enter` is `fade`, `rise`, `fall`, `left`, `right`, `grow` or `wipe`; `delay` starts it later.
`loop` never ends: `blink`, `pulse` or `spin`, each taking `loop_time` (2000 if left out). It
keeps the computer busy while Lumos is open, so use it for little. Lumos never waits for motion, and shows none
when animations are turned off.
