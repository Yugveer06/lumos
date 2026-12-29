//! Blurs what is behind parts of the launcher. Windows itself only does that for
//! a whole window, so the panes are in one of their own, right below the launcher.

use super::window::hwnd_from;
use crate::{Content, GlassMotion, GlassPane, PaneEntrance, PaneTime, PlatformError};
use raw_window_handle::RawWindowHandle;
use std::cell::{Cell, RefCell};
use windows::Foundation::TimeSpan;
use windows::System::DispatcherQueueController;
use windows::UI::Composition::Desktop::DesktopWindowTarget;
use windows::UI::Composition::{
    CompositionEasingFunction, Compositor, ContainerVisual, RectangleClip, SpriteVisual,
};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DWMWA_CLOAKED, DWMWA_TRANSITIONS_FORCEDISABLED, DWMWA_USE_HOSTBACKDROPBRUSH,
    DWMWINDOWATTRIBUTE, DwmGetWindowAttribute, DwmSetWindowAttribute,
};
use windows::Win32::System::WinRT::Composition::ICompositorDesktopInterop;
use windows::Win32::System::WinRT::{
    CreateDispatcherQueueController, DQTAT_COM_NONE, DQTYPE_THREAD_CURRENT, DispatcherQueueOptions,
};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, GetWindowRect, IsWindowVisible, SW_HIDE, SWP_NOACTIVATE,
    SWP_SHOWWINDOW, SetWindowPos, ShowWindow, WM_WINDOWPOSCHANGED, WS_EX_NOACTIVATE,
    WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};
use windows::core::{BOOL, Interface, Result, h, w};
use windows_numerics::{Vector2, Vector3};

const SUBCLASS: usize = 204;
const USUAL_DPI: u16 = 96;

thread_local! {
    static CONTENT: Cell<Content> = const { Cell::new(Content::Nothing) };
    static SHRUNK_BY: Cell<f32> = const { Cell::new(0.0) };
    static GLASS: RefCell<Option<Glass>> = const { RefCell::new(None) };
    /// Windows wants one for each thread, for as long as it lives.
    static QUEUE: RefCell<Option<DispatcherQueueController>> = const { RefCell::new(None) };
}

struct Glass {
    launcher: HWND,
    window: OwnWindow,
    compositor: Compositor,
    // Shows nothing any more once this is dropped.
    _target: DesktopWindowTarget,
    root: ContainerVisual,
    panes: Vec<(GlassPane, SpriteVisual, RectangleClip)>,
    motion: GlassMotion,
    is_shown: bool,
}

/// Destroyed when dropped.
struct OwnWindow(HWND);

impl Drop for OwnWindow {
    fn drop(&mut self) {
        // SAFETY: Made by this thread, and used nowhere else.
        let _ = unsafe { DestroyWindow(self.0) };
    }
}

/// Without panes, everything made for them goes away again.
pub fn set(
    handle: RawWindowHandle,
    panes: &[GlassPane],
    motion: GlassMotion,
) -> std::result::Result<(), PlatformError> {
    let launcher = HWND(hwnd_from(handle)?);
    GLASS.take();
    if panes.is_empty() {
        return Ok(());
    }
    let glass = Glass::new(launcher, panes, motion);
    let glass = glass.map_err(|e| PlatformError::Win32Failed(e.message()))?;
    glass.show(CONTENT.get());
    GLASS.set(Some(glass));
    // SAFETY: A live window of this thread; doing it again changes nothing.
    let _ = unsafe { SetWindowSubclass(launcher, Some(follow_launcher), SUBCLASS, 0) };
    follow();
    Ok(())
}

/// Some panes are only there for results, others only for a grid or a form.
pub fn show(content: Content) {
    CONTENT.set(content);
    GLASS.with_borrow(|glass| {
        if let Some(glass) = glass {
            glass.show(content);
        }
    });
}

/// Leaves room free above the panes that can shrink.
pub fn shrink(by: f32) {
    SHRUNK_BY.set(by);
    GLASS.with_borrow(|glass| {
        if let Some(glass) = glass {
            let _ = glass.fit();
        }
    });
}

/// Goes where the launcher is, unless nobody can see that yet.
pub fn follow() {
    GLASS.with_borrow_mut(|glass| {
        if let Some(glass) = glass {
            glass.follow();
        }
    });
}

unsafe extern "system" fn follow_launcher(
    window: HWND,
    message: u32,
    first: WPARAM,
    second: LPARAM,
    _id: usize,
    _data: usize,
) -> LRESULT {
    if message == WM_WINDOWPOSCHANGED {
        follow();
    }
    // SAFETY: Hands on what Windows passed.
    unsafe { DefSubclassProc(window, message, first, second) }
}

fn set_attribute(window: HWND, attribute: DWMWINDOWATTRIBUTE) -> Result<()> {
    let is_on = BOOL(1);
    // SAFETY: Both attributes are one BOOL.
    unsafe {
        DwmSetWindowAttribute(
            window,
            attribute,
            (&raw const is_on).cast(),
            size_of::<BOOL>() as u32,
        )
    }
}

fn is_cloaked(window: HWND) -> bool {
    let mut reasons = 0u32;
    // SAFETY: The attribute is one u32.
    let known = unsafe {
        DwmGetWindowAttribute(
            window,
            DWMWA_CLOAKED,
            (&raw mut reasons).cast(),
            size_of::<u32>() as u32,
        )
    };
    known.is_ok() && reasons != 0
}

fn start_queue() -> Result<()> {
    if QUEUE.with_borrow(Option::is_some) {
        return Ok(());
    }
    let options = DispatcherQueueOptions {
        dwSize: size_of::<DispatcherQueueOptions>() as u32,
        threadType: DQTYPE_THREAD_CURRENT,
        apartmentType: DQTAT_COM_NONE,
    };
    // SAFETY: The options are complete, and this thread handles its messages.
    QUEUE.set(Some(unsafe { CreateDispatcherQueueController(options) }?));
    Ok(())
}

fn milliseconds(time: f32) -> TimeSpan {
    TimeSpan {
        Duration: (time * 10_000.0) as i64,
    }
}

impl Glass {
    fn new(launcher: HWND, panes: &[GlassPane], motion: GlassMotion) -> Result<Self> {
        start_queue()?;
        let compositor = Compositor::new()?;
        let style = WS_EX_NOREDIRECTIONBITMAP
            | WS_EX_TOPMOST
            | WS_EX_TOOLWINDOW
            | WS_EX_NOACTIVATE
            | WS_EX_TRANSPARENT;
        // SAFETY: An ordinary window of a class that Windows brings along.
        let window = unsafe {
            CreateWindowExW(
                style,
                w!("Static"),
                None,
                WS_POPUP,
                0,
                0,
                0,
                0,
                None,
                None,
                None,
                None,
            )
        }?;
        let window = OwnWindow(window);
        set_attribute(window.0, DWMWA_USE_HOSTBACKDROPBRUSH)?;
        set_attribute(window.0, DWMWA_TRANSITIONS_FORCEDISABLED)?;
        let desktop: ICompositorDesktopInterop = compositor.cast()?;
        // SAFETY: The window is live.
        let target = unsafe { desktop.CreateDesktopWindowTarget(window.0, false) }?;
        let root = compositor.CreateContainerVisual()?;
        target.SetRoot(&root)?;
        let blur = compositor.CreateHostBackdropBrush()?;
        let mut visuals = Vec::with_capacity(panes.len());
        for pane in panes {
            let visual = compositor.CreateSpriteVisual()?;
            visual.SetBrush(&blur)?;
            let corner = Vector2::new(pane.radius, pane.radius);
            let clip = compositor.CreateRectangleClipWithSidesAndRadius(
                0.0,
                0.0,
                pane.width,
                pane.height,
                corner,
                corner,
                corner,
                corner,
            )?;
            visual.SetClip(&clip)?;
            root.Children()?.InsertAtTop(&visual)?;
            visuals.push((*pane, visual, clip));
        }
        let glass = Self {
            launcher,
            window,
            compositor,
            _target: target,
            root,
            panes: visuals,
            motion,
            is_shown: false,
        };
        glass.fit()?;
        Ok(glass)
    }

    fn fit(&self) -> Result<()> {
        for (pane, visual, clip) in &self.panes {
            let height = pane.height - shrunk_by(pane);
            visual.SetSize(Vector2::new(pane.width, height))?;
            clip.SetBottom(height)?;
            visual.SetOffset(place(pane))?;
        }
        Ok(())
    }

    fn show(&self, content: Content) {
        for (pane, visual, _) in &self.panes {
            let is_visible = match pane.time {
                PaneTime::Always => true,
                PaneTime::List => content != Content::Page,
                PaneTime::Results => content == Content::Results,
                PaneTime::Page => content == Content::Page,
            };
            let _ = visual.SetIsVisible(is_visible);
        }
    }

    fn follow(&mut self) {
        // SAFETY: Both windows live on this thread, and the rectangle is written
        // before it is read.
        unsafe {
            if !IsWindowVisible(self.launcher).as_bool() || is_cloaked(self.launcher) {
                if self.is_shown {
                    let _ = ShowWindow(self.window.0, SW_HIDE);
                    self.is_shown = false;
                }
                return;
            }
            let mut place = RECT::default();
            if GetWindowRect(self.launcher, &raw mut place).is_err() {
                return;
            }
            let dpi = u16::try_from(GetDpiForWindow(self.launcher)).unwrap_or(USUAL_DPI);
            let scale = f32::from(dpi) / f32::from(USUAL_DPI);
            let _ = self.root.SetScale(Vector3::new(scale, scale, 1.0));
            if !self.is_shown {
                self.is_shown = true;
                let _ = self.enter();
            }
            let _ = SetWindowPos(
                self.window.0,
                Some(self.launcher),
                place.left,
                place.top,
                place.right - place.left,
                place.bottom - place.top,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
        }
    }

    /// Moves like the panes that the launcher draws above these.
    fn enter(&self) -> Result<()> {
        if self.motion.time <= 0.0 {
            return Ok(());
        }
        let easing = self.easing()?;
        for (pane, visual, _) in &self.panes {
            let distance = self.motion.distance;
            let (x, y) = match pane.entrance {
                PaneEntrance::None => continue,
                PaneEntrance::Rise => (0.0, distance),
                PaneEntrance::Fall => (0.0, -distance),
                PaneEntrance::Left => (-distance, 0.0),
                PaneEntrance::Right => (distance, 0.0),
            };
            let end = place(pane);
            let start = Vector3::new(end.X + x, end.Y + y, 0.0);
            let movement = self.compositor.CreateVector3KeyFrameAnimation()?;
            movement.InsertKeyFrame(0.0, start)?;
            movement.InsertKeyFrameWithEasingFunction(1.0, end, &easing)?;
            movement.SetDuration(milliseconds(self.motion.time))?;
            movement.SetDelayTime(milliseconds(pane.delay))?;
            visual.SetOffset(start)?;
            visual.StartAnimation(h!("Offset"), &movement)?;
        }
        Ok(())
    }

    fn easing(&self) -> Result<CompositionEasingFunction> {
        let (first, second) = if self.motion.goes_too_far {
            (Vector2::new(0.34, 1.56), Vector2::new(0.64, 1.0))
        } else {
            (Vector2::new(0.33, 1.0), Vector2::new(0.68, 1.0))
        };
        self.compositor
            .CreateCubicBezierEasingFunction(first, second)?
            .cast()
    }
}

fn place(pane: &GlassPane) -> Vector3 {
    Vector3::new(pane.x, pane.y + shrunk_by(pane), 0.0)
}

fn shrunk_by(pane: &GlassPane) -> f32 {
    if pane.can_shrink {
        SHRUNK_BY.get().clamp(0.0, pane.height)
    } else {
        0.0
    }
}
