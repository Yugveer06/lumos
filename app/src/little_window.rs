//! What the windows beside the launcher have in common: they have no frame,
//! are in no list of windows, and never flash before they are drawn.

use crate::{Drawing, Icons, LumosTheme, SETTINGS, icons, theme};
use platform::windows::window as native;
use platform::{Corners, PlatformServices};
use raw_window_handle::RawWindowHandle;
use slint::{ComponentHandle, Global};
use std::error::Error;

/// Gives a new window its look and its icons.
pub fn dress<W: ComponentHandle>(window: &W, platform: &dyn PlatformServices) -> Corners
where
    for<'a> LumosTheme<'a>: Global<'a, W>,
    for<'a> Icons<'a>: Global<'a, W>,
    for<'a> Drawing<'a>: Global<'a, W>,
{
    icons::provide(&window.global());
    icons::provide_drawing(&window.global());
    // See `settings_window::open`.
    let _ = window.window().set_rendering_notifier(|_, _| {});
    SETTINGS
        .with_borrow(Clone::clone)
        .map_or(Corners::Small, |settings| {
            let look = theme::look(settings.as_ref(), platform);
            theme::set_tokens(&window.global(), &look);
            look.corners()
        })
}

/// Call once Windows knows the window. Afterwards it is drawn, but hidden.
pub fn prepare<W: ComponentHandle>(
    window: &W,
    handle: RawWindowHandle,
    corners: Corners,
) -> Result<(), Box<dyn Error>>
where
    for<'a> LumosTheme<'a>: Global<'a, W>,
{
    native::cloak_window(handle)?;
    native::setup_tool_window_style(handle)?;
    let is_dark = window.global::<LumosTheme>().get_is_dark();
    native::style(handle, corners, is_dark);
    window.show()?;
    native::hide_window(handle)?;
    Ok(())
}

/// The size in pixels.
pub fn pixels(window: &impl ComponentHandle, width: f32, height: f32) -> (i32, i32) {
    let scale = window.window().scale_factor();
    let pixels = |length: f32| (length * scale).ceil() as i32;
    (pixels(width), pixels(height))
}
