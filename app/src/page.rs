//! Pages opened by `ListView` commands: their filter, side pane and actions.

use crate::{
    DetailData, DetailRow, LauncherWindow, OPEN_PAGES, POPOVER_ACTION_SOURCE, PopoverActionSource,
    PopoverItem, PreviewKind, ResultItem, UNFILTERED_POPOVER_ITEMS, current_page, hide_window,
    leave_page, open_settings, parse_shortcut_keys, show_actions_popover, update_results,
};
use api::{AfterAction, ItemDetail, Preview};
use launcher::{LauncherCore, ListView};
use platform::PlatformServices;
use platform::image::RgbaImage;
use slint::{
    Color, ComponentHandle, Image, Model, ModelRc, Rgba8Pixel, SharedPixelBuffer, SharedString,
    VecModel,
};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

/// `popover-mode` of the filter menu.
pub const FILTER_POPOVER: i32 = 3;

type Core = Rc<RefCell<LauncherCore>>;

pub fn setup_callbacks(
    window: &LauncherWindow,
    core: &Core,
    platform: &Arc<dyn PlatformServices>,
    is_visible: &Arc<AtomicBool>,
) {
    let (weak, visible) = (window.as_weak(), is_visible.clone());
    window.on_open_settings(move || {
        if let Some(window) = weak.upgrade() {
            hide_window(&window, &visible);
            open_settings(&window);
        }
    });

    let (weak, core_clone) = (window.as_weak(), core.clone());
    window.on_selection_changed(move || {
        if let Some(window) = weak.upgrade() {
            refresh(&window, &core_clone);
        }
    });

    let (weak, core_clone) = (window.as_weak(), core.clone());
    window.on_leave_page(move || {
        if let Some(window) = weak.upgrade() {
            leave_page(&window, &core_clone);
        }
    });

    let (weak, core_clone) = (window.as_weak(), core.clone());
    window.on_open_filter_popover(move || {
        if let Some(window) = weak.upgrade() {
            open_filter_popover(&window, &core_clone);
        }
    });

    let (weak, core) = (window.as_weak(), core.clone());
    let (platform, is_visible) = (platform.clone(), is_visible.clone());
    window.on_control_key(move |text, shift| {
        weak.upgrade().is_some_and(|window| {
            run_shortcut(&window, &core, &platform, &is_visible, &text, shift)
        })
    });
}

pub fn current_filter() -> usize {
    OPEN_PAGES.with_borrow(|pages| pages.last().map_or(0, |page| page.filter))
}

fn selected_item(window: &LauncherWindow) -> Option<ResultItem> {
    let index = usize::try_from(window.get_selected_index()).ok()?;
    window.get_results().row_data(index)
}

/// Section names arrive on every row; keep them on the first of each and work
/// out where rows start, since headings make their heights uneven.
pub fn lay_out_sections(window: &LauncherWindow, items: &mut [ResultItem]) {
    let row_height = window.get_row_height();
    let section_height = window.get_section_height();
    let mut previous = SharedString::default();
    let mut top = 0.0;
    window.set_has_sections(items.iter().any(|item| !item.section.is_empty()));
    for item in items {
        item.top = top;
        if item.section == previous {
            item.section = SharedString::default();
        } else {
            previous = item.section.clone();
            top += section_height;
        }
        top += row_height;
    }
    window.set_results_height(top);
}

/// Bring everything that depends on the page or the selected item up to date.
pub fn refresh(window: &LauncherWindow, core: &Core) {
    let page = current_page();
    let selected = selected_item(window);
    let core = core.borrow();

    let filters = page.as_ref().map(|view| core.page_filters(view));
    let filter_title = filters.and_then(|filters| filters.into_iter().nth(current_filter()));
    window.set_filter_title(filter_title.unwrap_or_default().into());

    let selection = page.as_ref().zip(selected.as_ref());
    let detail = selection.and_then(|(view, item)| core.view_detail(view, &item.id));
    window.set_has_detail(detail.is_some());
    window.set_detail(detail.map(detail_data).unwrap_or_default());

    let actions = selection.map(|(view, item)| core.view_actions(view, &item.id));
    let primary = actions.and_then(|actions| actions.into_iter().next());
    window.set_primary_title(
        primary
            .map(|action| action.title)
            .unwrap_or_default()
            .into(),
    );
}

fn detail_data(detail: ItemDetail) -> DetailData {
    let rows: Vec<DetailRow> = detail
        .metadata
        .into_iter()
        .map(|item| DetailRow {
            label: item.label.into(),
            value: item.value.into(),
        })
        .collect();
    let mut data = DetailData {
        rows: ModelRc::new(VecModel::from(rows)),
        ..DetailData::default()
    };
    match detail.preview {
        Preview::Text(text) => {
            data.kind = PreviewKind::Text;
            data.text = text.into();
        }
        Preview::Png(png) => {
            if let Some(image) = RgbaImage::from_png(&png) {
                data.kind = PreviewKind::Image;
                data.image = Image::from_rgba8(SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(
                    &image.pixels,
                    image.width,
                    image.height,
                ));
            }
        }
        Preview::Color(rgb) => {
            data.kind = PreviewKind::Color;
            data.color = Color::from_argb_encoded(0xFF00_0000 | rgb);
        }
    }
    data
}

pub fn run_action(
    window: &LauncherWindow,
    core: &Core,
    platform: &Arc<dyn PlatformServices>,
    is_visible: &AtomicBool,
    view: &ListView,
    item_id: &str,
    action_id: &str,
) {
    let outcome = core.borrow().run_view_action(view, item_id, action_id);
    match outcome {
        Ok(AfterAction::Close) => hide_window(window, is_visible),
        Ok(AfterAction::Paste) => {
            hide_window(window, is_visible);
            platform.paste_into_active_app();
        }
        Ok(AfterAction::Reload) => {
            let selected = window.get_selected_index();
            update_results(window, core, &window.get_search_text());
            let last = window.get_results().row_count() as i32 - 1;
            window.set_selected_index(selected.min(last).max(0));
            refresh(window, core);
        }
        Err(e) => eprintln!("Failed to run {action_id}: {e}"),
    }
}

/// Runs the selected item's action with this shortcut, if it has one.
fn run_shortcut(
    window: &LauncherWindow,
    core: &Core,
    platform: &Arc<dyn PlatformServices>,
    is_visible: &AtomicBool,
    text: &str,
    shift: bool,
) -> bool {
    let Some((view, item)) = current_page().zip(selected_item(window)) else {
        return false;
    };
    let key = match text {
        "\n" => "Enter".to_string(),
        _ => text.to_uppercase(),
    };
    let shortcut = format!("Ctrl {}{key}", if shift { "Shift " } else { "" });
    let actions = core.borrow().view_actions(&view, &item.id);
    let Some(action) = actions.iter().find(|action| action.shortcut == shortcut) else {
        return false;
    };
    run_action(
        window, core, platform, is_visible, &view, &item.id, &action.id,
    );
    true
}

/// `false` when the page leaves its items to the generic actions.
pub fn open_actions_popover(window: &LauncherWindow, core: &Core) -> bool {
    let Some((view, item)) = current_page().zip(selected_item(window)) else {
        return false;
    };
    let actions = core.borrow().view_actions(&view, &item.id);
    if actions.is_empty() {
        return false;
    }
    let items = actions
        .iter()
        .map(|action| menu_item(&action.id, &action.title, &action.shortcut))
        .collect();
    POPOVER_ACTION_SOURCE.set(Some(PopoverActionSource::Page { item_id: item.id }));
    show_actions_popover(window, &item.title, items);
    true
}

fn open_filter_popover(window: &LauncherWindow, core: &Core) {
    let Some(view) = current_page() else {
        return;
    };
    let items: Vec<PopoverItem> = core
        .borrow()
        .page_filters(&view)
        .iter()
        .enumerate()
        .map(|(index, title)| menu_item(&index.to_string(), title, ""))
        .collect();
    UNFILTERED_POPOVER_ITEMS.set(items.clone());
    window.set_popover_header_title(SharedString::default());
    window.set_popover_mode(FILTER_POPOVER);
    window.set_popover_items(ModelRc::new(VecModel::from(items)));
    window.set_popover_selected_index(current_filter() as i32);
    window.set_popover_search_text(SharedString::default());
    window.set_popover_open(true);
}

pub fn choose_filter(window: &LauncherWindow, core: &Core, id: &str) {
    let Ok(filter) = id.parse() else {
        return;
    };
    OPEN_PAGES.with_borrow_mut(|pages| {
        if let Some(page) = pages.last_mut() {
            page.filter = filter;
        }
    });
    update_results(window, core, &window.get_search_text());
}

fn menu_item(id: &str, title: &str, shortcut: &str) -> PopoverItem {
    PopoverItem {
        id: id.into(),
        title: title.into(),
        shortcut: shortcut.into(),
        shortcut_keys: parse_shortcut_keys(shortcut),
        ..PopoverItem::default()
    }
}
