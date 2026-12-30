//! How a theme arranges the launcher: its size, everything drawn in it, what a
//! result is made of and what its actions look like.
//!
//! Lengths are in pixels at a scale of 100 %. Below zero they count from the
//! right or lower edge, and a width or height of zero reaches to it.

use serde::Deserialize;
use toml::{Table, Value};

const MOST_MS: f32 = 1000.0;

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Skin {
    pub width: f32,
    pub height: f32,
    /// Nothing is drawn where no part is, so the desktop shows through.
    pub is_clear: bool,
    pub search: Part,
    pub results: Results,
    /// Where grids and forms go; the place of the results if left out.
    pub page: Option<Part>,
    /// What is there instead of results when there are none. How it is written
    /// is for its title. If left out, it begins where the results do.
    pub empty: Option<Part>,
    pub actions: Actions,
    pub calculation: Option<Calculation>,
    /// The menu of actions, filters and Lumos itself, the letters after Space,
    /// and the menu of the tray icon.
    pub menu: Option<Menu>,
    /// Caps of keys. `x` is the distance between two.
    pub key: Option<Part>,
    /// In forms and beside grids.
    pub button: Option<Part>,
    pub first_button: Option<Part>,
    pub field: Option<Part>,
    pub focused_field: Option<Part>,
    /// Emoji and other grids.
    pub tile: Option<Part>,
    pub selected_tile: Option<Part>,
    pub scrollbar: Option<Scrollbar>,
    pub motion: Motion,
    pub parts: Vec<Part>,
}

/// At the right edge of lists, pages and menus. Parts begin at its left; how
/// high they are and where depends on what scrolls.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Scrollbar {
    /// Where it reacts to the pointer.
    pub width: f32,
    /// `selected` is for while the pointer is on the bar.
    pub thumb: Part,
    /// Below the thumb. A `text` is repeated from top to bottom. With `when`
    /// as `selected`, it is only there while the pointer is on the bar.
    pub track: Option<Part>,
    /// Two of them, at the ends, with an arrow in its `color`.
    pub button: Option<Part>,
    /// Only there while something moves, or the pointer is on it.
    pub fades: bool,
}

/// Times are in milliseconds. Nothing moves when Windows or the user turned
/// animations off, and Lumos never waits for any of it.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Motion {
    /// How long a part with `enter` takes.
    pub time: f32,
    /// How far away it starts.
    pub distance: f32,
    pub ease: Ease,
    /// Each result comes in this much after the one before.
    pub cascade: f32,
    /// How fast the spring is that takes the selection to another result.
    pub glide: f32,
    /// 1 comes to rest without going too far; less swings.
    pub damping: f32,
    /// How much longer the end of the selection takes than its front, so that it
    /// is drawn out on the way.
    pub stretch: f32,
    /// The mouse wheel moves lists by whole rows at once instead of gliding.
    pub scrolls_in_rows: bool,
}

impl Default for Motion {
    fn default() -> Self {
        Self {
            time: 0.0,
            distance: 0.0,
            ease: Ease::Smooth,
            cascade: 0.0,
            glide: 0.0,
            damping: 1.0,
            stretch: 0.0,
            scrolls_in_rows: false,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Ease {
    #[default]
    Smooth,
    Linear,
    /// Fast at first, then a long way to rest.
    Fluid,
    /// Like something on a spring, which `damping` calms.
    Spring,
    /// Goes a little too far, then back.
    Back,
    /// Jumps, like an old terminal.
    Steps,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Enter {
    #[default]
    None,
    Fade,
    /// From below.
    Rise,
    /// From above.
    Fall,
    /// From the left.
    Left,
    Right,
    Grow,
    /// Uncovered from left to right.
    Wipe,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Loop {
    #[default]
    None,
    Blink,
    Pulse,
    Spin,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Menu {
    /// Where it opens; without these, beside what opened it. With `y` below
    /// zero, that is where it ends.
    pub x: Option<f32>,
    pub y: Option<f32>,
    pub width: f32,
    pub row_height: f32,
    /// It is at least this high, to cover what is below it.
    pub height: f32,
    /// Height of the search above its entries.
    pub head: f32,
    pub padding: f32,
    /// No lines between groups of entries, for those that have lines anyway.
    pub hides_lines: bool,
    /// The search is below the entries.
    pub search_is_below: bool,
    pub frame: Part,
    pub search: Part,
    pub parts: Vec<Part>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Results {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub row_height: f32,
    /// Of a result, if there are `places`.
    pub row_width: f32,
    /// Results beside each other.
    pub columns: u8,
    /// Where each result is, instead of rows. Lengths count from
    /// the results. What does not fit is on more pages.
    pub places: Vec<Spot>,
    /// How much taller the selected one is.
    pub growth: f32,
    /// How much taller it gets for its details at most, which are a page if left
    /// out.
    pub details_height: f32,
    /// With few of them, they take less room, but no less than this. What begins
    /// above them moves down, and nothing moves if left out. Only for a search
    /// below them, and without `places`.
    pub least_height: f32,
    /// Distance of the names of sections from the left.
    pub section_x: f32,
    /// How the names of sections are written.
    pub section: Option<Part>,
    pub hides_scrollbar: bool,
    /// Left free behind the last one, where something floats above them.
    pub end: f32,
    pub parts: Vec<Part>,
}

/// How a calculation and its answer are drawn: in place of the first result, or
/// in the preview, whose size counts then.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Calculation {
    pub height: f32,
    pub parts: Vec<Part>,
}

#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Spot {
    pub x: f32,
    pub y: f32,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Actions {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub align: Align,
    pub gap: f32,
    /// Shows the keys as caps behind the text.
    pub has_keys: bool,
    /// Shows no more than these before the one that opens the menu; 0 for all.
    pub most: u8,
    /// Below each other instead of beside.
    pub is_column: bool,
    /// Shown inside of the selected result, whose place `x` and `y` then count from.
    pub is_in_result: bool,
    /// With `{title}`, `{keys}` such as `Ctrl K`, and `{short}` such as `^K`.
    pub text: String,
    /// One surface behind all of them. It floats above results and grids.
    pub frame: Option<Part>,
    pub first: Part,
    pub other: Part,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Align {
    #[default]
    Left,
    Center,
    Right,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum When {
    #[default]
    Always,
    Selected,
    NotSelected,
    Hovered,
    /// In a result: while its details are open inside of it.
    Details,
    /// While no grid or form is open, also without results.
    List,
    /// The same, but only with results.
    Results,
    /// Lumos gives this to what stands below pages as well.
    #[serde(skip)]
    Foot,
    /// While a grid or a form is open.
    Page,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Letters {
    #[default]
    AsWritten,
    Small,
    Large,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Slant {
    #[default]
    Upright,
    Italic,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Edge {
    #[default]
    Plain,
    /// Light from the top left, as in programs around the year 2000.
    Raised,
    Sunken,
}

/// What becomes of the desktop behind a part that lets it through.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Behind {
    #[default]
    Sharp,
    Blurred,
}

/// Whether results, grids and forms cover a part, or it covers them.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Layer {
    #[default]
    Below,
    Above,
}

/// What a part shows. In a result it is about that one, elsewhere about the
/// selected one.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Content {
    #[default]
    Box,
    /// `text` as it is.
    Text,
    Picture,
    Icon,
    Title,
    /// What is said about it, or the folder it is in.
    Subtitle,
    Kind,
    /// When it was last used, if it was, and its kind.
    Used,
    /// Position of the result, from 1.
    Index,
    /// How many results there are.
    Count,
    /// What came of an action, or a question.
    Message,
    /// How the action of a result is doing, and otherwise what kind it is.
    State,
    /// Like `state`, but nothing while no action has anything to say.
    Progress,
    /// The keys of an entry in a menu, as caps.
    Keys,
    /// The same in one word, such as `^K`.
    Short,
    /// Marks the chosen entry of a menu.
    Check,
    /// The picture or text of the selected result, if it has one.
    Preview,
    Facts,
    /// Everything about the selected result, as on its page. For parts in results
    /// with `when` as `details`.
    Details,
    /// In a calculation: what was typed, what comes of it, and more about that.
    Expression,
    Answer,
    About,
    /// The button that opens the menu of Lumos, or goes back.
    Menu,
    /// The chosen filter; opens the others.
    Filter,
    /// All filters beside each other, or the open page if it has none.
    Filters,
    Close,
    /// Moves the window.
    Handle,
    /// Where the user is, and how an action goes. Opens the menu that belongs
    /// there. If a skin has none, Lumos puts one at the bottom left.
    Location,
}

/// Something drawn. Colours are names of the palette, `accent`, `on-accent`,
/// or written like `#rrggbbaa`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Part {
    pub show: Content,
    pub when: When,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub align: Align,
    pub text: String,
    /// In front of what is shown.
    pub before: String,
    pub after: String,
    pub letters: Letters,
    pub font: String,
    pub size: f32,
    pub weight: u16,
    pub spacing: f32,
    pub slant: Slant,
    pub wraps: bool,
    pub color: String,
    pub background: String,
    /// Together with `background`, a gradient in this direction.
    pub background_end: String,
    pub angle: f32,
    pub border: String,
    pub thickness: f32,
    pub radius: f32,
    pub edge: Edge,
    /// Only for parts of the launcher itself, in a skin that `is_clear`.
    pub behind: Behind,
    pub shadow: String,
    pub shadow_x: f32,
    pub shadow_y: f32,
    pub shadow_blur: f32,
    pub padding: f32,
    /// Between its edge and the button inside, which shows that it is pointed
    /// at. For `filter` and `location`.
    pub inset: f32,
    /// Only as wide as its text.
    pub hugs: bool,
    /// Draws the icons of Lumos as a plain symbol in `color`.
    pub is_symbol: bool,
    /// A picture beside the theme.
    pub file: String,
    pub opacity: f32,
    pub layer: Layer,
    /// In results: what is different about it in the selected one. It changes
    /// from one to the other. The rest of its fields are filled in from here.
    pub selected: Option<Box<Self>>,
    /// Background and text while the pointer is over an action.
    pub hover_background: String,
    pub hover_color: String,
    /// How it comes in when Lumos opens, see [`Motion`].
    pub enter: Enter,
    /// Milliseconds before that.
    pub delay: f32,
    /// What it does all the time.
    #[serde(rename = "loop")]
    pub repeat: Loop,
    /// Milliseconds until it starts over.
    pub loop_time: f32,
    /// Turned clockwise around its middle, in degrees.
    pub turn: f32,
    /// Outside of the results: about the result in this one of the `places`, from
    /// 1, and gone when there is none. `selected` is then about that result.
    pub place: u8,
    /// Begins this far behind the title, instead of at `x`.
    pub after_title: Option<f32>,
    /// Width of the text cursor, for a search.
    pub caret: f32,
}

impl Default for Part {
    fn default() -> Self {
        Self {
            show: Content::Box,
            when: When::Always,
            x: 0.0,
            y: 0.0,
            width: 0.0,
            height: 0.0,
            align: Align::Left,
            text: String::new(),
            before: String::new(),
            after: String::new(),
            letters: Letters::AsWritten,
            font: String::new(),
            size: 0.0,
            weight: 400,
            spacing: 0.0,
            slant: Slant::Upright,
            wraps: false,
            color: String::new(),
            background: String::new(),
            background_end: String::new(),
            angle: 180.0,
            border: String::new(),
            thickness: 0.0,
            radius: 0.0,
            edge: Edge::Plain,
            behind: Behind::Sharp,
            shadow: String::new(),
            shadow_x: 0.0,
            shadow_y: 0.0,
            shadow_blur: 0.0,
            padding: 0.0,
            inset: 0.0,
            hugs: false,
            is_symbol: false,
            file: String::new(),
            opacity: 1.0,
            layer: Layer::Below,
            selected: None,
            hover_background: String::new(),
            hover_color: String::new(),
            enter: Enter::None,
            delay: 0.0,
            repeat: Loop::None,
            loop_time: 2000.0,
            turn: 0.0,
            place: 0,
            after_title: None,
            caret: 0.0,
        }
    }
}

/// Completes what parts change when they are selected with what they are before.
pub(crate) fn complete(theme: &mut Table) {
    let Some(skin) = theme.get_mut("skin") else {
        return;
    };
    let parts = skin
        .get_mut("results")
        .and_then(|results| results.get_mut("parts"));
    let parts = parts.and_then(Value::as_array_mut).into_iter().flatten();
    parts.for_each(complete_part);
    let thumb = skin
        .get_mut("scrollbar")
        .and_then(|scrollbar| scrollbar.get_mut("thumb"));
    thumb.into_iter().for_each(complete_part);
}

fn complete_part(part: &mut Value) {
    let Some(part) = part.as_table_mut() else {
        return;
    };
    if let Some(Value::Table(changes)) = part.remove("selected") {
        let mut selected = part.clone();
        selected.extend(changes);
        part.insert("selected".to_string(), Value::Table(selected));
    }
}

impl Skin {
    /// Whether a calculation takes the place of a result, for themes without a
    /// preview.
    pub fn lists_calculations(&self) -> bool {
        let has_preview = self.parts.iter().any(|part| part.show == Content::Preview);
        self.results.places.is_empty() && self.results.columns <= 1 && !has_preview
    }

    /// What is wrong with it, if anything.
    pub fn problem(&self) -> Option<String> {
        let is_between = |value: f32, least: f32, most: f32| (least..=most).contains(&value);
        if !is_between(self.width, 300.0, 1600.0) || !is_between(self.height, 160.0, 1200.0) {
            return Some("a skin must be 300 to 1600 wide and 160 to 1200 high".to_string());
        }
        if !is_between(self.results.row_height, 14.0, 300.0) {
            return Some("row_height of the results must be 14 to 300".to_string());
        }
        let results = &self.results;
        if !is_between(results.details_height, 0.0, 600.0)
            || !is_between(results.least_height, 0.0, 1200.0)
        {
            return Some("details_height must be 0 to 600, least_height 0 to 1200".to_string());
        }
        if self.results.places.len() > 64
            || (!self.results.places.is_empty() && self.results.row_width <= 0.0)
        {
            return Some("places need a row_width, and there can be 64".to_string());
        }
        if self.parts.len() > 200 || self.results.parts.len() > 24 {
            return Some("a skin can have 200 parts, and a result 24".to_string());
        }
        let motion = &self.motion;
        let times = [motion.time, motion.cascade, motion.glide];
        if times.iter().any(|time| !is_between(*time, 0.0, MOST_MS)) {
            return Some(format!("times of motion must be 0 to {MOST_MS}"));
        }
        if !is_between(motion.damping, 0.3, 1.0) || !is_between(motion.stretch, 0.0, 3.0) {
            return Some("damping must be 0.3 to 1, and stretch 0 to 3".to_string());
        }
        if let Some(menu) = &self.menu
            && (!is_between(menu.row_height, 14.0, 80.0) || !is_between(menu.width, 120.0, 800.0))
        {
            return Some("a menu must be 120 to 800 wide, with rows of 14 to 80".to_string());
        }
        if let Some(calculation) = &self.calculation
            && self.lists_calculations()
            && !is_between(calculation.height, 14.0, 600.0)
        {
            return Some("a calculation must be 14 to 600 high".to_string());
        }
        if let Some(scrollbar) = &self.scrollbar
            && !is_between(scrollbar.width, 4.0, 40.0)
        {
            return Some("a scrollbar must be 4 to 40 wide".to_string());
        }
        let morphs = self.results.parts.iter();
        let morphs = morphs.chain(self.scrollbar.iter().map(|scrollbar| &scrollbar.thumb));
        let morphs = morphs.filter_map(|part| part.selected.as_deref());
        let singles = [&self.search, &self.actions.first, &self.actions.other];
        let styles = [
            &self.key,
            &self.button,
            &self.first_button,
            &self.field,
            &self.focused_field,
            &self.tile,
            &self.selected_tile,
        ];
        let menu = self.menu.iter();
        let of_menu = menu.flat_map(|menu| menu.parts.iter().chain([&menu.frame, &menu.search]));
        let parts = self.parts.iter().chain(&self.results.parts).chain(singles);
        let parts = parts.chain(styles.into_iter().flatten()).chain(of_menu);
        let parts = parts.chain(morphs).chain(&self.actions.frame);
        let parts = parts.chain(&self.results.section);
        let of_scrollbar = self.scrollbar.iter().flat_map(|scrollbar| {
            let optional = scrollbar.track.iter().chain(&scrollbar.button);
            optional.chain([&scrollbar.thumb])
        });
        let parts = parts.chain(of_scrollbar);
        let of_calculation = self.calculation.iter();
        let parts = parts.chain(of_calculation.flat_map(|calculation| &calculation.parts));
        if parts
            .clone()
            .any(|part| !is_between(part.delay, 0.0, MOST_MS))
        {
            return Some(format!("delay must be 0 to {MOST_MS}"));
        }
        if parts
            .clone()
            .any(|part| !is_between(part.loop_time, 200.0, 600_000.0))
        {
            return Some("loop_time must be 200 to 600000".to_string());
        }
        parts.flat_map(Part::colors).find_map(|color| {
            let is_known = color.is_empty() || super::theme::is_color(color);
            (!is_known).then(|| format!("{color} is not a colour"))
        })
    }
}

impl Part {
    fn colors(&self) -> [&str; 7] {
        [
            &self.color,
            &self.background,
            &self.background_end,
            &self.border,
            &self.shadow,
            &self.hover_background,
            &self.hover_color,
        ]
    }
}
