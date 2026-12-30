//! Turns the skin of a theme into what `Skin.slint` draws.

use crate::theme::{Look, color};
use crate::{
    CardShape, Miniature, MotionEase, Part, PartAlign, PartEdge, PartEnter, PartKind, PartLoop,
    PartWhen, Place, Skin,
};
use api::PageAction;
use platform::{GlassMotion, GlassPane, PaneEntrance, PaneTime};
use runtime::skin::{
    self, Align, Behind, Content, Ease, Edge, Enter, Layer, Letters, Loop, Slant, When,
};
use slint::{Color, Image, ModelRc, SharedString, VecModel};
use std::cell::{Cell, RefCell};
use std::path::Path;

const MOST_IN_MINIATURE: u8 = 16;
const EMPTY_TITLE_SIZE: f32 = 17.0;

thread_local! {
    /// How the theme writes an action.
    static ACTION: RefCell<String> = const { RefCell::new(String::new()) };
    static MOST_ACTIONS: Cell<usize> = const { Cell::new(usize::MAX) };
}

/// Colours, fonts and pictures that the parts name.
struct Source<'a> {
    look: &'a Look,
    folder: &'a Path,
}

#[derive(Clone, Copy)]
struct Room {
    width: f32,
    height: f32,
}

impl Room {
    /// Resolves lengths that count from the other edge.
    fn place(self, x: f32, y: f32, width: f32, height: f32) -> Place {
        let from = |start: f32, whole: f32| if start < 0.0 { whole + start } else { start };
        let (x, y) = (from(x, self.width), from(y, self.height));
        let reach = |length: f32, start: f32, whole: f32| {
            let reached = if length > 0.0 {
                length
            } else {
                whole - start + length
            };
            reached.max(0.0)
        };
        Place {
            x,
            y,
            width: reach(width, x, self.width),
            height: reach(height, y, self.height),
        }
    }
}

fn alignment(align: Align) -> PartAlign {
    match align {
        Align::Left => PartAlign::Left,
        Align::Center => PartAlign::Center,
        Align::Right => PartAlign::Right,
    }
}

fn kind(show: Content) -> PartKind {
    match show {
        Content::Box => PartKind::Box,
        Content::Text => PartKind::Text,
        Content::Picture => PartKind::Picture,
        Content::Icon => PartKind::Icon,
        Content::Title => PartKind::Title,
        Content::Subtitle => PartKind::Subtitle,
        Content::Kind => PartKind::Kind,
        Content::Used => PartKind::Used,
        Content::Index => PartKind::Index,
        Content::Count => PartKind::Count,
        Content::Message => PartKind::Message,
        Content::State => PartKind::State,
        Content::Progress => PartKind::Progress,
        Content::Keys => PartKind::Keys,
        Content::Short => PartKind::Short,
        Content::Check => PartKind::Check,
        Content::Preview => PartKind::Preview,
        Content::Facts => PartKind::Facts,
        Content::Details => PartKind::Details,
        Content::Expression => PartKind::Expression,
        Content::Answer => PartKind::Answer,
        Content::About => PartKind::About,
        Content::Menu => PartKind::Menu,
        Content::Filter => PartKind::Filter,
        Content::Filters => PartKind::Filters,
        Content::Close => PartKind::Close,
        Content::Handle => PartKind::Handle,
        Content::Location => PartKind::Location,
    }
}

fn when(when: When) -> PartWhen {
    match when {
        When::Always => PartWhen::Always,
        When::Selected => PartWhen::Selected,
        When::NotSelected => PartWhen::NotSelected,
        When::Hovered => PartWhen::Hovered,
        When::Details => PartWhen::Details,
        When::List => PartWhen::List,
        When::Results => PartWhen::Results,
        When::Foot => PartWhen::Foot,
        When::Page => PartWhen::Page,
    }
}

fn entrance(enter: Enter) -> PartEnter {
    match enter {
        Enter::None => PartEnter::None,
        Enter::Fade => PartEnter::Fade,
        Enter::Rise => PartEnter::Rise,
        Enter::Fall => PartEnter::Fall,
        Enter::Left => PartEnter::Left,
        Enter::Right => PartEnter::Right,
        Enter::Grow => PartEnter::Grow,
        Enter::Wipe => PartEnter::Wipe,
    }
}

fn repetition(repeat: Loop) -> PartLoop {
    match repeat {
        Loop::None => PartLoop::None,
        Loop::Blink => PartLoop::Blink,
        Loop::Pulse => PartLoop::Pulse,
        Loop::Spin => PartLoop::Spin,
    }
}

impl Source<'_> {
    fn color(&self, name: &str, usual: Color) -> Color {
        self.look.color(name).map_or(usual, color)
    }

    /// Without glass, what is behind the launcher would be sharp.
    fn readable(&self, parts: &[skin::Part], has_glass: bool) -> Vec<skin::Part> {
        let mut parts = parts.to_vec();
        for part in &mut parts {
            if !has_glass && part.behind == Behind::Blurred {
                part.background = self.solid(&part.background);
            }
        }
        parts
    }

    /// The same colour without letting anything through.
    fn solid(&self, name: &str) -> String {
        let color = self.look.color(name);
        color.map_or_else(String::new, |color| {
            format!("#{:02x}{:02x}{:02x}", color.red, color.green, color.blue)
        })
    }

    fn part(&self, part: &skin::Part, room: Room) -> Part {
        let theme = &self.look.theme;
        let text = self.color("text", Color::default());
        let mut own = self.color(&part.color, text);
        if part.color == "background" {
            // What is see-through as a pane has to stay readable as text.
            own = own.with_alpha(1.0);
        }
        let background = self.color(&part.background, Color::default());
        let place = room.place(part.x, part.y, part.width, part.height);
        let picture = (!part.file.is_empty()).then(|| self.folder.join(&part.file));
        let picture = picture.and_then(|file| Image::load_from_path(&file).ok());
        let size = if part.size > 0.0 {
            part.size
        } else {
            f32::from(theme.font_size)
        };
        let font = if part.font.is_empty() {
            &theme.font
        } else {
            &part.font
        };
        Part {
            show: kind(part.show),
            when: when(part.when),
            x: place.x,
            y: place.y,
            width: place.width,
            height: place.height,
            reaches_end: part.height <= 0.0,
            align: alignment(part.align),
            text: part.text.as_str().into(),
            before: part.before.as_str().into(),
            after: part.after.as_str().into(),
            letters: match part.letters {
                Letters::AsWritten => 0,
                Letters::Small => -1,
                Letters::Large => 1,
            },
            font: font.as_str().into(),
            size,
            weight: i32::from(part.weight),
            spacing: part.spacing,
            is_italic: part.slant == Slant::Italic,
            wraps: part.wraps,
            color: own,
            hover_background: self.color(&part.hover_background, background),
            hover_color: self.color(&part.hover_color, own),
            background,
            background_end: self.color(&part.background_end, background),
            angle: part.angle,
            border: self.color(&part.border, Color::default()),
            thickness: part.thickness,
            radius: part.radius,
            edge: match part.edge {
                Edge::Plain => PartEdge::Plain,
                Edge::Raised => PartEdge::Raised,
                Edge::Sunken => PartEdge::Sunken,
            },
            shadow: self.color(&part.shadow, Color::default()),
            shadow_x: part.shadow_x,
            shadow_y: part.shadow_y,
            shadow_blur: part.shadow_blur,
            padding: part.padding,
            inset: part.inset,
            hugs: part.hugs,
            is_symbol: part.is_symbol,
            picture: picture.unwrap_or_default(),
            opacity: part.opacity,
            enter: entrance(part.enter),
            morphs: part.selected.is_some(),
            is_above: part.layer == Layer::Above,
            blurs: part.behind == Behind::Blurred,
            delay: part.delay,
            r#loop: if self.look.has_motion {
                repetition(part.repeat)
            } else {
                PartLoop::None
            },
            turn: part.turn,
            place: i32::from(part.place),
            loop_time: part.loop_time,
            caret: part.caret,
            follows: part.after_title.is_some(),
            is_set: true,
            ..Part::default()
        }
    }

    fn parts(&self, parts: &[skin::Part], room: impl Fn(&skin::Part) -> Room) -> ModelRc<Part> {
        let own = parts.iter().map(|part| self.part(part, room(part)));
        let mut own: Vec<Part> = own.collect();
        let title = own
            .iter()
            .find(|part| part.show == PartKind::Title)
            .cloned();
        if let Some(title) = title {
            for (part, theirs) in own.iter_mut().zip(parts) {
                let Some(distance) = theirs.after_title else {
                    continue;
                };
                let end = part.x + part.width;
                part.x = title.x + distance;
                part.width = (end - part.x).max(0.0);
                part.lead_font = title.font.clone();
                part.lead_size = title.size;
                part.lead_weight = title.weight;
                part.lead_spacing = title.spacing;
            }
        }
        ModelRc::new(VecModel::from(own))
    }
}

/// The parts that blur what is behind them.
pub fn glass(look: &Look) -> (Vec<GlassPane>, GlassMotion) {
    let still = GlassMotion {
        time: 0.0,
        distance: 0.0,
        goes_too_far: false,
    };
    let skin = look.skin().filter(|skin| skin.is_clear);
    let Some(skin) = skin.filter(|_| look.has_transparency) else {
        return (Vec::new(), still);
    };
    let window = Room {
        width: skin.width,
        height: skin.height,
    };
    let blurred = skin.parts.iter();
    let blurred =
        blurred.filter(|part| part.behind == Behind::Blurred && part.layer == Layer::Below);
    let panes = blurred.map(|part| {
        let place = window.place(part.x, part.y, part.width, part.height);
        let results = window.place(0.0, skin.results.y, 0.0, 0.0).y;
        GlassPane {
            can_shrink: shrinks(skin, window)
                && place.y <= results
                && place.y + place.height > results,
            x: place.x,
            y: place.y,
            width: place.width,
            height: place.height,
            radius: part.radius,
            entrance: match part.enter {
                Enter::Rise => PaneEntrance::Rise,
                Enter::Fall => PaneEntrance::Fall,
                Enter::Left => PaneEntrance::Left,
                Enter::Right => PaneEntrance::Right,
                _ => PaneEntrance::None,
            },
            delay: part.delay,
            time: match part.when {
                When::List => PaneTime::List,
                When::Results => PaneTime::Results,
                When::Page => PaneTime::Page,
                _ => PaneTime::Always,
            },
        }
    });
    let motion = if look.has_motion {
        GlassMotion {
            time: skin.motion.time,
            distance: skin.motion.distance,
            goes_too_far: skin.motion.ease == Ease::Back,
        }
    } else {
        still
    };
    (panes.collect(), motion)
}

/// Takes over the skin of the theme, if it has one. Without glass, the parts
/// that should be are solid, so that they stay readable.
pub fn apply(target: &Skin<'_>, look: &Look, folder: &Path, has_glass: bool) {
    const WIDTH: f32 = 682.0;
    const HEIGHT: f32 = 430.0;
    let skin = look.skin();
    target.set_is_custom(skin.is_some());
    target.set_is_clear(skin.is_some_and(|skin| skin.is_clear));
    let Some(skin) = skin else {
        target.set_width(WIDTH);
        target.set_height(HEIGHT);
        target.set_columns(1);
        target.set_growth(0.0);
        target.set_details_height(0.0);
        target.set_least_results(0.0);
        target.set_shows_use(false);
        target.set_scrolls_in_rows(false);
        target.set_hides_scrollbar(false);
        let none = skin::Skin::default();
        apply_controls(
            target,
            &Source { look, folder },
            &none,
            Room {
                width: WIDTH,
                height: HEIGHT,
            },
        );
        ACTION.take();
        MOST_ACTIONS.set(usize::MAX);
        target.set_actions_frame(Part::default());
        target.set_has_foot(false);
        return;
    };
    let source = Source { look, folder };
    let window = Room {
        width: skin.width,
        height: skin.height,
    };
    target.set_width(skin.width);
    target.set_height(skin.height);
    apply_parts(target, &source, skin, window, has_glass);
    target.set_search(source.part(&skin.search, window));

    let row_width = apply_results(target, &source, skin, window);
    let actions = &skin.actions;
    let room = if actions.is_in_result {
        Room {
            width: row_width,
            height: skin.results.row_height + skin.results.growth,
        }
    } else {
        window
    };
    let place = room.place(actions.x, actions.y, actions.width, actions.height);
    let button = |part: &skin::Part| Part {
        // Without one, a button is as wide as its text.
        width: part.width.max(0.0),
        height: part.height.max(0.0),
        ..source.part(part, room)
    };
    target.set_first_action(button(&actions.first));
    target.set_other_action(button(&actions.other));
    target.set_actions(place);
    target.set_actions_align(alignment(actions.align));
    target.set_actions_have_keys(actions.has_keys);
    MOST_ACTIONS.set(match actions.most {
        0 => usize::MAX,
        most => usize::from(most),
    });
    target.set_actions_frame(actions.frame.as_ref().map_or_else(Part::default, |frame| {
        let frame = source.readable(std::slice::from_ref(frame), look.has_transparency);
        source.part(&frame[0], window)
    }));
    target.set_actions_gap(actions.gap);
    target.set_actions_are_column(actions.is_column);
    target.set_actions_in_result(actions.is_in_result);
    ACTION.set(actions.text.clone());
    target.set_hides_scrollbar(skin.results.hides_scrollbar);
    apply_foot(target, skin, window);
    apply_controls(target, &source, skin, window);
    apply_motion(target, skin, look.has_motion);
}

/// Where the row at the bottom begins that says where the user is. Pages leave
/// it free, so that it looks the same as below the results. `None` if the theme
/// has this elsewhere, or lets it float above the page.
fn foot_of(skin: &skin::Skin, window: Room) -> Option<f32> {
    /// How far above the name its line or surface may begin.
    const EDGE: f32 = 12.0;
    let usual = usual_location();
    let mut parts = skin.parts.iter();
    let location = parts.find(|part| part.show == Content::Location);
    let location = location.unwrap_or(&usual);
    let top = |part: &skin::Part| window.place(part.x, part.y, part.width, part.height).y;
    let name = top(location);
    if skin.actions.frame.is_some() || location.layer == Layer::Above || name < window.height / 2.0
    {
        return None;
    }
    let tops = skin.parts.iter();
    let tops = tops.filter(|part| matches!(part.when, When::List | When::Results));
    let tops = tops
        .map(top)
        .filter(|top| (name - EDGE..=name).contains(top));
    Some(tops.fold(name, f32::min))
}

/// Pages have the same actions in the row at the bottom, also if the theme
/// has them beside the selected result.
fn apply_foot(target: &Skin<'_>, skin: &skin::Skin, window: Room) {
    let foot = foot_of(skin, window);
    target.set_has_foot(foot.is_some());
    let Some(foot) = foot else {
        return;
    };
    let page = target.get_page();
    target.set_page(Place {
        height: page.height.min(foot - page.y),
        ..page
    });
    let actions = target.get_actions();
    let are_there = !skin.actions.is_in_result && !skin.actions.is_column && actions.y >= foot;
    let location = target.get_location();
    let padding = skin
        .parts
        .iter()
        .find(|part| part.show == Content::Location);
    let edge = location.x + padding.map_or(0.0, |part| part.padding);
    let x = (location.x + location.width).min(window.width / 3.0);
    target.set_foot_align(if are_there {
        target.get_actions_align()
    } else {
        PartAlign::Right
    });
    target.set_foot(if are_there {
        actions
    } else {
        // Buttons can be higher than the name beside them.
        let height = target.get_first_action().height.max(location.height);
        Place {
            x,
            y: location.y + (location.height - height) / 2.0,
            width: window.width - edge - x,
            height,
        }
    });
}

fn apply_parts(
    target: &Skin<'_>,
    source: &Source<'_>,
    skin: &skin::Skin,
    window: Room,
    has_glass: bool,
) {
    let mut own = source.readable(&skin.parts, has_glass);
    if !own.iter().any(|part| part.show == Content::Location) {
        own.push(usual_location());
    }
    if let Some(foot) = foot_of(skin, window) {
        for part in &mut own {
            let place = window.place(part.x, part.y, part.width, part.height);
            part.when = match part.when {
                When::List if place.y >= foot => When::Always,
                When::Results if place.y >= foot => When::Foot,
                other => other,
            };
        }
    }
    let (above, own): (Vec<_>, Vec<_>) =
        own.into_iter().partition(|part| part.layer == Layer::Above);
    let place_of = |show| {
        let part = own.iter().chain(&above).find(|part| part.show == show);
        part.map_or_else(
            || {
                window.place(
                    skin.search.x,
                    skin.search.y,
                    skin.search.width,
                    skin.search.height,
                )
            },
            |part| window.place(part.x, part.y, part.width, part.height),
        )
    };
    target.set_menu_button(place_of(Content::Menu));
    let has_chips = skin.parts.iter().any(|part| part.show == Content::Filters);
    target.set_filter_button(place_of(if has_chips {
        Content::Filters
    } else {
        Content::Filter
    }));
    target.set_filter_beside_search(
        filter_beside_search(skin, window)
            .map_or_else(Part::default, |filter| source.part(filter, window)),
    );
    target.set_location(place_of(Content::Location));
    target.set_parts(source.parts(&own, |_| window));
    target.set_above_parts(source.parts(&above, |_| window));
}

/// The filter, if it ends the row that the search is in and gets out of its way
/// when it says little.
fn filter_beside_search(skin: &skin::Skin, window: Room) -> Option<&skin::Part> {
    let search = &skin.search;
    let place = window.place(search.x, search.y, search.width, search.height);
    let filter = skin
        .parts
        .iter()
        .find(|part| part.show == Content::Filter)?;
    let beside = window.place(filter.x, filter.y, filter.width, filter.height);
    let is_beside = beside.y < place.y + place.height
        && place.y < beside.y + beside.height
        && beside.x + beside.width > place.x + place.width;
    (filter.hugs && filter.align == Align::Right && search.align == Align::Left && is_beside)
        .then_some(filter)
}

/// What begins above the results moves down with them, which the search cannot.
fn shrinks(skin: &skin::Skin, window: Room) -> bool {
    let top = |y| window.place(0.0, y, 0.0, 0.0).y;
    skin.results.least_height > 0.0
        && skin.results.places.is_empty()
        && top(skin.search.y) > top(skin.results.y)
}

/// Returns the width of a result.
fn apply_results(target: &Skin<'_>, source: &Source<'_>, skin: &skin::Skin, window: Room) -> f32 {
    let results = &skin.results;
    let place = window.place(results.x, results.y, results.width, results.height);
    let columns = f32::from(results.columns.max(1));
    let row_width = if results.places.is_empty() {
        place.width / columns
    } else {
        results.row_width
    };
    let area = Room {
        width: place.width,
        height: place.height,
    };
    let places = results.places.iter();
    let places = places.map(|spot| area.place(spot.x, spot.y, row_width, results.row_height));
    target.set_places(ModelRc::new(VecModel::from(places.collect::<Vec<_>>())));
    let grown = Room {
        width: row_width,
        height: results.row_height + results.growth,
    };
    let usual = Room {
        height: results.row_height,
        ..grown
    };
    let unfolded = Room {
        height: grown.height + results.details_height,
        ..grown
    };
    target.set_row_parts(source.parts(&results.parts, |part| match part.when {
        When::Selected => grown,
        When::Details => unfolded,
        _ => usual,
    }));
    let chosen: Vec<skin::Part> = results
        .parts
        .iter()
        .map(|part| part.selected.as_deref().unwrap_or(part).clone())
        .collect();
    target.set_chosen_row_parts(source.parts(&chosen, |_| grown));
    target.set_results_end(results.end);
    let page = skin.page.as_ref();
    let page = page.map(|page| window.place(page.x, page.y, page.width, page.height));
    target.set_page(page.unwrap_or_else(|| place.clone()));
    let empty = skin.empty.clone().unwrap_or_else(|| skin::Part {
        x: results.x,
        y: results.y,
        width: results.width,
        align: Align::Center,
        font: source.look.theme.heading_font.clone(),
        size: EMPTY_TITLE_SIZE,
        weight: 600,
        ..skin::Part::default()
    });
    target.set_empty(source.part(&empty, window));
    target.set_results(place);
    apply_calculation(target, source, skin, window, row_width);
    target.set_row_height(results.row_height);
    target.set_columns(i32::from(results.columns.max(1)));
    target.set_growth(results.growth);
    target.set_details_height(results.details_height);
    target.set_least_results(if shrinks(skin, window) {
        results.least_height
    } else {
        0.0
    });
    let mut parts = results.parts.iter();
    target.set_shows_use(parts.any(|part| part.show == Content::Used));
    target.set_section_x(results.section_x);
    let section = results.section.as_ref();
    target.set_section(section.map_or_else(Part::default, |part| source.part(part, window)));

    row_width
}

fn apply_calculation(
    target: &Skin<'_>,
    source: &Source<'_>,
    skin: &skin::Skin,
    window: Room,
    row_width: f32,
) {
    let calculation = skin.calculation.clone();
    let calculation = calculation.unwrap_or_else(|| usual_calculation(skin.results.section_x));
    let preview = preview_of(skin, window).filter(can_hold_calculation);
    target.set_previews_calculations(preview.is_some());
    let room = preview.map_or(
        Room {
            width: row_width,
            height: calculation.height,
        },
        |place| Room {
            width: place.width,
            height: place.height,
        },
    );
    target.set_calculation_parts(source.parts(&calculation.parts, |_| room));
    target.set_calculation_height(calculation.height);
    target.set_lists_calculations(skin.lists_calculations());
}

/// For themes that say nothing about it.
fn usual_calculation(inset: f32) -> skin::Calculation {
    let line = |show, y, height, size, weight, color: &str| skin::Part {
        show,
        x: inset,
        y,
        width: -inset,
        height,
        size,
        weight,
        color: color.to_string(),
        ..skin::Part::default()
    };
    skin::Calculation {
        height: 82.0,
        parts: vec![
            line(Content::Expression, 6.0, 20.0, 14.0, 400, "text-secondary"),
            line(Content::Answer, 26.0, 36.0, 28.0, 600, "text"),
            line(Content::About, 60.0, 18.0, 12.5, 400, "text-muted"),
        ],
    }
}

fn preview_of(skin: &skin::Skin, window: Room) -> Option<Place> {
    let part = skin
        .parts
        .iter()
        .find(|part| part.show == Content::Preview)?;
    Some(window.place(part.x, part.y, part.width, part.height))
}

fn can_hold_calculation(preview: &Place) -> bool {
    preview.width >= 300.0
}

/// So that nobody is lost in a theme that forgot about it.
fn usual_location() -> skin::Part {
    skin::Part {
        show: Content::Location,
        when: When::List,
        x: 8.0,
        y: -34.0,
        width: 220.0,
        height: 26.0,
        padding: 6.0,
        ..skin::Part::default()
    }
}

/// Leaves the title enough room beside a single key.
fn narrowed(part: &skin::Part) -> skin::Part {
    const LARGEST: f32 = 17.0;
    const KEY_ROOM: f32 = 56.0;
    let mut part = part.clone();
    if part.show == Content::Title {
        part.width = -KEY_ROOM;
        if part.size > LARGEST {
            part.size = LARGEST;
            part.spacing = 0.0;
        }
    }
    part
}

/// What the launcher shares with its other windows.
#[cfg(target_os = "windows")]
pub fn apply_to_menu(target: &Skin<'_>, look: &Look, folder: &Path) {
    if let Some(skin) = look.skin() {
        let window = Room {
            width: skin.width,
            height: skin.height,
        };
        apply_controls(target, &Source { look, folder }, skin, window);
    }
}

fn apply_motion(target: &Skin<'_>, skin: &skin::Skin, has_motion: bool) {
    let none = skin::Motion::default();
    let motion = if has_motion { &skin.motion } else { &none };
    let rows = (skin.height / skin.results.row_height).ceil();
    let parts = skin.parts.iter().chain(&skin.results.parts);
    target.set_has_loops(has_motion && parts.clone().any(|part| part.repeat != Loop::None));
    let last = parts.map(|part| part.delay).fold(0.0, f32::max);
    target.set_motion_time(motion.time);
    target.set_motion_distance(motion.distance);
    target.set_motion_ease(match motion.ease {
        Ease::Smooth => MotionEase::Smooth,
        Ease::Linear => MotionEase::Linear,
        Ease::Fluid => MotionEase::Fluid,
        Ease::Spring => MotionEase::Spring,
        Ease::Back => MotionEase::Back,
        Ease::Steps => MotionEase::Steps,
    });
    target.set_motion_length(if motion.time > 0.0 {
        last + rows * motion.cascade + motion.time
    } else {
        0.0
    });
    target.set_cascade(motion.cascade);
    target.set_glide(motion.glide);
    target.set_damping(motion.damping);
    target.set_stretch(motion.stretch);
    target.set_scrolls_in_rows(skin.motion.scrolls_in_rows);
}

fn apply_scrollbar(target: &Skin<'_>, source: &Source<'_>, scrollbar: Option<&skin::Scrollbar>) {
    let style = |part: Option<&skin::Part>| {
        let room = |part: &skin::Part| Room {
            width: scrollbar.map_or(0.0, |scrollbar| scrollbar.width),
            height: part.height,
        };
        part.map_or_else(Part::default, |part| source.part(part, room(part)))
    };
    let thumb = scrollbar.map(|scrollbar| &scrollbar.thumb);
    target.set_scrollbar_thumb(style(thumb));
    target.set_scrollbar_pointed_thumb(style(
        thumb.map(|thumb| thumb.selected.as_deref().unwrap_or(thumb)),
    ));
    target.set_scrollbar_track(style(scrollbar.and_then(|bar| bar.track.as_ref())));
    target.set_scrollbar_button(style(scrollbar.and_then(|bar| bar.button.as_ref())));
    target.set_scrollbar_width(scrollbar.map_or(0.0, |scrollbar| scrollbar.width));
    target.set_scrollbar_fades(scrollbar.is_some_and(|scrollbar| scrollbar.fades));
}

fn apply_controls(target: &Skin<'_>, source: &Source<'_>, skin: &skin::Skin, window: Room) {
    // These have no place of their own, only a size.
    let style = |part: &Option<skin::Part>| {
        let part = part.as_ref();
        part.map_or_else(Part::default, |part| Part {
            width: part.width.max(0.0),
            height: part.height.max(0.0),
            ..source.part(part, window)
        })
    };
    target.set_key(style(&skin.key));
    target.set_button(style(&skin.button));
    target.set_first_button(style(if skin.first_button.is_some() {
        &skin.first_button
    } else {
        &skin.button
    }));
    target.set_field(style(&skin.field));
    target.set_focused_field(style(if skin.focused_field.is_some() {
        &skin.focused_field
    } else {
        &skin.field
    }));
    target.set_tile(style(&skin.tile));
    target.set_selected_tile(style(if skin.selected_tile.is_some() {
        &skin.selected_tile
    } else {
        &skin.tile
    }));
    apply_scrollbar(target, source, skin.scrollbar.as_ref());
    let Some(menu) = &skin.menu else {
        target.set_menu_row_height(0.0);
        target.set_menu_least_height(0.0);
        target.set_menu_frame(Part::default());
        target.set_menu_is_placed(false);
        return;
    };
    let head = Room {
        width: menu.width,
        height: menu.head,
    };
    let row = Room {
        width: menu.width - 2.0 * menu.padding,
        height: menu.row_height,
    };
    target.set_menu_width(menu.width);
    target.set_menu_row_height(menu.row_height);
    target.set_menu_least_height(menu.height);
    target.set_menu_search_is_below(menu.search_is_below);
    target.set_menu_hides_lines(menu.hides_lines);
    let named = menu.parts.iter();
    let named = named.filter(|part| matches!(part.show, Content::Icon | Content::Title));
    target.set_menu_section_x(
        named
            .map(|part| part.x)
            .fold(f32::INFINITY, f32::min)
            .min(40.0),
    );
    target.set_menu_head(menu.head);
    target.set_menu_padding(menu.padding);
    let frame = source.readable(
        std::slice::from_ref(&menu.frame),
        source.look.has_transparency,
    );
    target.set_menu_frame(source.part(&frame[0], window));
    target.set_menu_search(source.part(&menu.search, head));
    target.set_menu_parts(source.parts(&menu.parts, |_| row));
    let narrow = Room {
        width: target.get_narrow_menu_width(),
        ..row
    };
    let parts: Vec<skin::Part> = menu.parts.iter().map(narrowed).collect();
    target.set_narrow_menu_parts(source.parts(&parts, |_| narrow));
    if let (Some(x), Some(y)) = (menu.x, menu.y) {
        target.set_menu_place(window.place(x, y, 0.0, 0.0));
        target.set_menu_goes_up(y < 0.0);
        target.set_menu_is_placed(true);
    } else {
        target.set_menu_is_placed(false);
    }
}

/// How many actions are shown before the one that opens the menu.
pub fn most_actions() -> usize {
    MOST_ACTIONS.get()
}

/// A part on its way from one look to another.
pub fn mixed(from: &Part, to: &Part, amount: f32) -> Part {
    let between = |from: f32, to: f32| from + (to - from) * amount;
    let color = |from: Color, to: Color| to.mix(&from, amount);
    Part {
        x: between(from.x, to.x),
        y: between(from.y, to.y),
        width: between(from.width, to.width),
        height: between(from.height, to.height),
        size: between(from.size, to.size),
        spacing: between(from.spacing, to.spacing),
        radius: between(from.radius, to.radius),
        thickness: between(from.thickness, to.thickness),
        opacity: between(from.opacity, to.opacity),
        color: color(from.color, to.color),
        background: color(from.background, to.background),
        background_end: color(from.background_end, to.background_end),
        border: color(from.border, to.border),
        ..if amount < 0.5 {
            from.clone()
        } else {
            to.clone()
        }
    }
}

/// An action, written the way the theme wants it.
pub fn label(action: &PageAction) -> SharedString {
    ACTION.with_borrow(|text| {
        if text.is_empty() {
            return action.title.as_str().into();
        }
        text.replace("{title}", &action.title)
            .replace("{keys}", &action.shortcut)
            .replace("{short}", &short(&action.shortcut))
            .into()
    })
}

/// Keys in one word.
pub fn short(keys: &str) -> String {
    keys.replace("Ctrl ", "^").replace(' ', "-")
}

/// Boxes and bars in place of the launcher, for choosing a theme.
pub fn miniature(look: &Look) -> Miniature {
    let Some(skin) = look.skin() else {
        return Miniature::default();
    };
    let source = Source {
        look,
        folder: Path::new(""),
    };
    let window = Room {
        width: skin.width,
        height: skin.height,
    };
    let mut shapes = Vec::new();
    let mut draw = |part: &skin::Part, room: Room, at: (f32, f32), row: usize| {
        let mut part = source.part(part, room);
        part.x += at.0;
        part.y += at.1;
        shapes.extend(outline(&part, row));
    };
    for part in &skin.parts {
        if !matches!(part.when, When::Page | When::Selected) || part.place == 1 {
            let is_other = part.place == 1 && part.when == When::NotSelected;
            if !is_other {
                draw(part, window, (0.0, 0.0), 0);
            }
        }
    }
    draw(
        &skin::Part {
            show: Content::Title,
            ..skin.search.clone()
        },
        window,
        (0.0, 0.0),
        0,
    );

    let results = &skin.results;
    let area = window.place(results.x, results.y, results.width, results.height);
    let columns = results.columns.max(1);
    let width = if results.places.is_empty() {
        area.width / f32::from(columns)
    } else {
        results.row_width
    };
    for index in 0..MOST_IN_MINIATURE {
        let is_selected = index == 0;
        let growth = if is_selected { results.growth } else { 0.0 };
        let below = results.growth - growth;
        let at = match results.places.get(usize::from(index)) {
            Some(spot) => (spot.x, spot.y),
            None if results.places.is_empty() => (
                f32::from(index % columns) * width,
                f32::from(index / columns) * results.row_height + below,
            ),
            None => break,
        };
        let room = Room {
            width,
            height: results.row_height + growth,
        };
        if at.1 + room.height > area.height {
            continue;
        }
        for part in &results.parts {
            let is_shown = match part.when {
                When::Always => true,
                When::Selected => is_selected,
                When::NotSelected => !is_selected,
                When::Hovered
                | When::Details
                | When::List
                | When::Results
                | When::Foot
                | When::Page => false,
            };
            if is_shown {
                draw(
                    part,
                    room,
                    (area.x + at.0, area.y + at.1),
                    usize::from(index),
                );
            }
        }
    }
    Miniature {
        width: skin.width,
        height: skin.height,
        shapes: ModelRc::new(VecModel::from(shapes)),
    }
}

/// The box of a part, and a bar for its text.
fn outline(part: &Part, row: usize) -> Vec<CardShape> {
    const LETTERS: [f32; 5] = [15.0, 9.0, 12.0, 7.0, 11.0];
    let mut shapes = Vec::new();
    if part.background.alpha() > 0 || part.thickness > 0.0 {
        shapes.push(CardShape {
            x: part.x,
            y: part.y,
            width: part.width,
            height: part.height,
            radius: part.radius,
            thickness: part.thickness,
            turn: part.turn,
            background: part.background,
            border: part.border,
        });
    }
    let letters = match part.show {
        PartKind::Title => LETTERS[row % LETTERS.len()],
        PartKind::Text => part.text.chars().fold(0.0, |count, _| count + 1.0),
        PartKind::Subtitle => 18.0,
        PartKind::Kind | PartKind::State | PartKind::Filter => 6.0,
        PartKind::Icon => {
            shapes.push(CardShape {
                x: part.x,
                y: part.y,
                width: part.width,
                height: part.height,
                radius: part.width / 4.0,
                background: part.color.with_alpha(0.5),
                ..CardShape::default()
            });
            return shapes;
        }
        _ => return shapes,
    };
    let width = (letters * part.size * 0.5).min(part.width);
    let height = part.size * 0.55;
    shapes.push(CardShape {
        x: part.x
            + match part.align {
                PartAlign::Left => 0.0,
                PartAlign::Center => (part.width - width) / 2.0,
                PartAlign::Right => part.width - width,
            },
        y: part.y + (part.height - height) / 2.0,
        width,
        height,
        background: part.color,
        ..CardShape::default()
    });
    shapes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn calculations_are_shown_once_and_where_they_fit() {
        let window = Room {
            width: 760.0,
            height: 580.0,
        };
        let shown = |skin: &skin::Skin| {
            let preview = preview_of(skin, window).filter(can_hold_calculation);
            (skin.lists_calculations(), preview.is_some())
        };
        let with_preview = |width| skin::Skin {
            parts: vec![skin::Part {
                show: Content::Preview,
                width,
                ..skin::Part::default()
            }],
            ..skin::Skin::default()
        };
        let mut plain = skin::Skin::default();
        assert_eq!(shown(&plain), (true, false));
        assert_eq!(shown(&with_preview(354.0)), (false, true));
        assert_eq!(shown(&with_preview(146.0)), (false, false));
        plain.results.columns = 2;
        assert_eq!(shown(&plain), (false, false));
        plain.results.columns = 1;
        plain.results.places.push(skin::Spot { x: 0.0, y: 0.0 });
        assert_eq!(shown(&plain), (false, false));
    }

    #[test]
    fn pages_leave_the_row_at_the_bottom_free() {
        let window = Room {
            width: 700.0,
            height: 440.0,
        };
        let part = |show, y, height| skin::Part {
            show,
            when: When::List,
            y,
            height,
            ..skin::Part::default()
        };
        let skin = |parts| skin::Skin {
            parts,
            ..skin::Skin::default()
        };
        let frame = part(Content::Box, 67.0, -46.0);
        let line = part(Content::Box, -38.0, 1.0);
        let name = part(Content::Location, -32.0, 26.0);
        let below_line = skin(vec![frame.clone(), line, name.clone()]);
        assert_eq!(foot_of(&below_line, window), Some(402.0));
        let mut of_results = below_line.clone();
        of_results.parts[1].when = When::Results;
        assert_eq!(foot_of(&of_results, window), Some(402.0));
        let alone = skin(vec![frame.clone(), name]);
        assert_eq!(foot_of(&alone, window), Some(408.0));
        assert_eq!(foot_of(&skin(vec![frame]), window), Some(406.0));
        let on_top = skin(vec![part(Content::Location, 10.0, 26.0)]);
        assert_eq!(foot_of(&on_top, window), None);
    }

    #[test]
    fn only_results_above_the_search_shrink() {
        let window = Room {
            width: 700.0,
            height: 440.0,
        };
        let skin = |search, least_height, places| skin::Skin {
            search: skin::Part {
                y: search,
                ..skin::Part::default()
            },
            results: skin::Results {
                y: 60.0,
                least_height,
                places,
                ..skin::Results::default()
            },
            ..skin::Skin::default()
        };
        let spot = vec![skin::Spot { x: 0.0, y: 0.0 }];
        assert!(shrinks(&skin(-40.0, 100.0, Vec::new()), window));
        assert!(!shrinks(&skin(12.0, 100.0, Vec::new()), window));
        assert!(!shrinks(&skin(-40.0, 100.0, spot), window));
        assert!(!shrinks(&skin(-40.0, 0.0, Vec::new()), window));
    }

    #[test]
    fn only_a_filter_that_ends_the_row_leaves_room_to_the_search() {
        let window = Room {
            width: 700.0,
            height: 440.0,
        };
        let skin = |x, y, hugs| skin::Skin {
            search: skin::Part {
                y: 10.0,
                width: 400.0,
                height: 30.0,
                ..skin::Part::default()
            },
            parts: vec![skin::Part {
                show: Content::Filter,
                x,
                y,
                width: 200.0,
                height: 20.0,
                align: Align::Right,
                hugs,
                ..skin::Part::default()
            }],
            ..skin::Skin::default()
        };
        let is_beside = |skin| filter_beside_search(&skin, window).is_some();
        assert!(is_beside(skin(-210.0, 15.0, true)));
        assert!(!is_beside(skin(-210.0, 15.0, false)));
        assert!(!is_beside(skin(-210.0, 60.0, true)));
        assert!(!is_beside(skin(10.0, 15.0, true)));
    }

    #[test]
    fn lengths_below_zero_count_from_the_other_edge() {
        let room = Room {
            width: 100.0,
            height: 50.0,
        };
        let place = |x, y, width, height| {
            let place = room.place(x, y, width, height);
            [place.x, place.y, place.width, place.height].map(|length| length as i32)
        };
        assert_eq!(place(10.0, 5.0, 20.0, 8.0), [10, 5, 20, 8]);
        assert_eq!(place(10.0, 5.0, 0.0, 0.0), [10, 5, 90, 45]);
        assert_eq!(place(10.0, 5.0, -10.0, -5.0), [10, 5, 80, 40]);
        assert_eq!(place(-30.0, -20.0, 0.0, 10.0), [70, 30, 30, 10]);
    }
}
