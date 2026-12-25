//! What Lumos says while it is closed: a small window that never takes the
//! focus. It exists only as long as there is something in it.

use crate::palette::{Palette, known_icon};
use crate::{Drawing, LumosTheme, MessageWindow, SETTINGS, icons, progress, theme};
use launcher::Message;
use platform::Corners;
use platform::windows::window as native;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use slint::{ComponentHandle, Timer, TimerMode};
use std::cell::{Cell, RefCell};
use std::error::Error;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

thread_local! {
    static SHOWN: RefCell<Option<Shown>> = const { RefCell::new(None) };
    static WAKE: Timer = Timer::default();
}

struct Shown {
    window: MessageWindow,
    message: Message,
    corners: Corners,
    is_ready: Cell<bool>,
}

/// Shows, changes or removes the message, as the running actions require.
pub fn refresh(palette: &Palette) {
    WAKE.with(Timer::stop);
    if palette.is_visible.load(Ordering::SeqCst) {
        close();
        return;
    }
    let (message, wake) = {
        let core = palette.core.borrow();
        let mut jobs = core.jobs();
        jobs.message(!palette.platform.accepts_messages(), Instant::now())
    };
    if let Some(wake) = wake {
        let palette = palette.clone();
        WAKE.with(|timer| timer.start(TimerMode::SingleShot, wake, move || refresh(&palette)));
    }
    match message {
        Some(message) => {
            if let Err(e) = show(palette, message) {
                eprintln!("Failed to show a message: {e}");
            }
        }
        None => close(),
    }
}

fn close() {
    if let Some(shown) = SHOWN.take() {
        let _ = shown.window.hide();
    }
}

fn show(palette: &Palette, message: Message) -> Result<(), slint::PlatformError> {
    let mut shown = match SHOWN.take() {
        Some(shown) => shown,
        None => create(palette, message.clone())?,
    };
    if shown.message.is_aside != message.is_aside {
        shown.window.invoke_enter();
    }
    shown.message = message;
    fill(&shown);
    SHOWN.set(Some(shown));
    place();
    Ok(())
}

fn create(palette: &Palette, message: Message) -> Result<Shown, slint::PlatformError> {
    let window = MessageWindow::new()?;
    icons::provide(&window.global());
    icons::provide_drawing(&window.global::<Drawing>());
    // See `settings_window::open`.
    let _ = window.window().set_rendering_notifier(|_, _| {});
    let mut corners = Corners::Small;
    if let Some(settings) = SETTINGS.with_borrow(Clone::clone) {
        let look = theme::look(settings.as_ref(), palette.platform.as_ref());
        theme::apply_to_message(&window, &look);
        corners = look.corners();
    }
    let opener = palette.clone();
    window.on_clicked(move || {
        // The window cannot go away while it handles the click.
        let opener = opener.clone();
        Timer::single_shot(Duration::ZERO, move || {
            if let Some(window) = opener.window.upgrade() {
                opener.show(&window);
            }
        });
    });
    window.on_resized(|| Timer::single_shot(Duration::ZERO, place));
    window.on_pointed_at(|| {
        Timer::single_shot(Duration::ZERO, || {
            SHOWN.with_borrow(|shown| {
                if let Some(shown) = shown {
                    fill(shown);
                }
            });
            place();
        });
    });
    Ok(Shown {
        window,
        message,
        corners,
        is_ready: Cell::new(false),
    })
}

fn fill(
    Shown {
        window, message, ..
    }: &Shown,
) {
    let job = &message.job;
    let icon = known_icon(&job.chosen.item);
    window.set_has_image(icon.is_some());
    window.set_image(icon.unwrap_or_default());
    window.set_icon_name(job.chosen.item.icon.as_deref().unwrap_or_default().into());
    window.set_subject(job.chosen.item.title.as_str().into());
    window.set_words(job.words().into());
    window.set_sign(progress::sign(job));
    window.set_part(progress::part(job));
    window.set_has_words(message.has_words || window.get_is_pointed_at());
}

/// Windows learns of the window some time after it is made.
fn place() {
    const RETRY: Duration = Duration::from_millis(5);
    let is_placed = SHOWN.with_borrow(|shown| {
        let Some(shown) = shown else {
            return true;
        };
        let handle = shown.window.window().window_handle();
        let Ok(handle) = handle.window_handle() else {
            return false;
        };
        if let Err(e) = place_at(shown, handle.as_raw()) {
            eprintln!("Failed to show a message: {e}");
        }
        true
    });
    if !is_placed {
        Timer::single_shot(RETRY, place);
    }
}

fn place_at(shown: &Shown, handle: RawWindowHandle) -> Result<(), Box<dyn Error>> {
    let window = &shown.window;
    if !shown.is_ready.replace(true) {
        native::cloak_window(handle)?;
        native::setup_tool_window_style(handle)?;
        native::style(
            handle,
            shown.corners,
            window.global::<LumosTheme>().get_is_dark(),
        );
        window.show()?;
        native::hide_window(handle)?;
        window.invoke_enter();
    }
    let scale = window.window().scale_factor();
    let pixels = |length: f32| (length * scale).ceil() as i32;
    let size = (
        pixels(window.get_wanted_width()),
        pixels(window.get_wanted_height()),
    );
    native::show_message(handle, size, shown.message.is_aside)?;
    Ok(())
}
