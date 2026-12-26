//! Pages that are a form instead of a list.

use crate::palette::{
    Core, OPEN_PAGES, OpenPage, current_page, leave_page, search_for, update_results,
};
use crate::{FormInput, HOTKEYS, LauncherWindow, plugins, settings_window};
use launcher::ListView;
use slint::{Model, ModelRc, SharedString, VecModel};
use std::collections::HashMap;

/// What the open form saves to; without an item it creates one.
#[derive(Clone)]
pub struct FormTarget {
    pub item_id: Option<String>,
}

pub fn is_form_open() -> bool {
    OPEN_PAGES.with_borrow(|pages| pages.last().is_some_and(|page| page.form.is_some()))
}

pub fn open_form(window: &LauncherWindow, core: &Core, view: ListView, item_id: Option<String>) {
    let Some(form) = core.borrow().form(&view, item_id.as_deref()) else {
        eprintln!("{} has no form", view.title);
        return;
    };
    let inputs: Vec<FormInput> = form
        .fields
        .into_iter()
        .map(|field| FormInput {
            id: field.id.into(),
            label: field.label.into(),
            placeholder: field.placeholder.unwrap_or_default().into(),
            description: field.description.unwrap_or_default().into(),
            error: SharedString::default(),
            value: field.value.into(),
            is_multiline: field.is_multiline,
        })
        .collect();
    OPEN_PAGES.with_borrow_mut(|pages| {
        pages.push(OpenPage {
            view,
            parent_query: window.get_search_text(),
            filter: 0,
            form: Some(FormTarget { item_id }),
        });
    });
    crate::place::refresh(window, &core.borrow());
    window.set_search_text(SharedString::default());
    window.set_page_title(form.title.into());
    window.set_form_has_text(inputs.iter().any(|input| input.is_multiline));
    window.set_form_inputs(ModelRc::new(VecModel::from(inputs)));
    window.set_form_open(true);
    update_results(window, core, "");
    window.set_form_submit_title(form.submit_title.into());
}

pub fn submit_form(window: &LauncherWindow, core: &Core) {
    let open = OPEN_PAGES.with_borrow(|pages| {
        let page = pages.last()?;
        Some((page.view.clone(), page.form.clone()?))
    });
    let Some((view, target)) = open else {
        return;
    };
    let inputs = window.get_form_inputs();
    let values: HashMap<String, String> = inputs
        .iter()
        .map(|input| (input.id.into(), input.value.into()))
        .collect();
    let saved = core
        .borrow()
        .submit_form(&view, target.item_id.as_deref(), &values);
    match saved {
        Ok(search) => {
            plugins::rescan();
            leave_page(window, core);
            if current_page().is_none() {
                search_for(window, core, &search);
            }
            user_commands_changed();
        }
        Err(error) => {
            for (row, mut input) in inputs.iter().enumerate() {
                input.error = if input.id == error.field_id.as_str() {
                    error.message.as_str().into()
                } else {
                    SharedString::default()
                };
                inputs.set_row_data(row, input);
            }
        }
    }
}

/// Shortcuts and the settings window list the commands that users make.
pub fn user_commands_changed() {
    if let Some(hotkeys) = HOTKEYS.with_borrow(Clone::clone) {
        hotkeys.follow_commands();
    }
    settings_window::refresh();
}
