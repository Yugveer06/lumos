//! Decides what a key press means when some keys have a meaning of their own.
//! Knows nothing of Windows but its key codes.

use super::keyboard::NO_KEY;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    VK_CONTROL, VK_LCONTROL, VK_LMENU, VK_LSHIFT, VK_LWIN, VK_MENU, VK_RCONTROL, VK_RMENU,
    VK_RSHIFT, VK_RWIN, VK_SHIFT,
};

/// Held longer, the super key was not meant as a tap.
const TAP_MS: u32 = 350;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Modifiers(u8);

impl Modifiers {
    pub const NONE: Self = Self(0);
    pub const CTRL: Self = Self(1);
    pub const ALT: Self = Self(2);
    pub const SHIFT: Self = Self(4);
    pub const WIN: Self = Self(8);
    /// The key that stands for all others.
    pub const SUPER: Self = Self(16);

    pub const fn with(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    pub const fn without(self, other: Self) -> Self {
        Self(self.0 & !other.0)
    }

    pub const fn has(self, other: Self) -> bool {
        self.0 & other.0 != 0
    }
}

/// With `VK_LWIN` as its key and no modifiers, it is either Windows key, pressed
/// and let go of alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Chord {
    pub modifiers: Modifiers,
    pub key: u16,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SuperKey {
    pub key: u16,
    /// Pressed when it was only tapped.
    pub tap: Option<u16>,
}

#[derive(Debug, Clone, Copy)]
pub struct KeyEvent {
    pub key: u16,
    pub is_down: bool,
    /// In milliseconds, from any start; it may wrap around.
    pub time: u32,
    /// Of the real modifiers, before this event.
    pub held: Modifiers,
}

/// A key to press or to let go of.
pub type Stroke = (u16, bool);

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Verdict {
    /// Nobody else gets to see the event.
    pub is_swallowed: bool,
    /// Position of the chord that was pressed.
    pub fires: Option<usize>,
    /// In place of the event.
    pub sends: Vec<Stroke>,
}

#[derive(Debug, Default)]
pub struct Chords {
    super_key: Option<SuperKey>,
    known: Vec<Chord>,
    held: Option<HeldSuper>,
    /// The Windows key is down, and nothing else was pressed since.
    is_win_alone: bool,
    /// Keys whose press nobody saw, so nobody must see their release.
    swallowed: Vec<u16>,
}

#[derive(Debug, Clone, Copy)]
struct HeldSuper {
    since: u32,
    was_used: bool,
    /// Other programs were told that all modifiers are down.
    is_passed_on: bool,
}

const ALL: [u16; 4] = [VK_LCONTROL, VK_LMENU, VK_LSHIFT, VK_LWIN];

fn is_modifier(key: u16) -> bool {
    [
        VK_CONTROL,
        VK_LCONTROL,
        VK_RCONTROL,
        VK_MENU,
        VK_LMENU,
        VK_RMENU,
        VK_SHIFT,
        VK_LSHIFT,
        VK_RSHIFT,
        VK_LWIN,
        VK_RWIN,
    ]
    .contains(&key)
}

impl Chords {
    pub fn new(super_key: Option<SuperKey>, chords: Vec<Chord>) -> Self {
        Self {
            super_key,
            known: chords,
            ..Self::default()
        }
    }

    pub fn judge(&mut self, event: KeyEvent) -> Verdict {
        if [VK_LWIN, VK_RWIN].contains(&event.key) {
            return self.judge_win(event);
        }
        if event.is_down {
            self.is_win_alone = false;
        }
        match self.super_key {
            Some(super_key) if super_key.key == event.key => self.judge_super(super_key, event),
            _ if is_modifier(event.key) => Verdict::default(),
            _ if event.is_down => self.judge_press(event),
            _ => Verdict {
                is_swallowed: self.forget_swallowed(event.key),
                ..Verdict::default()
            },
        }
    }

    fn judge_super(&mut self, super_key: SuperKey, event: KeyEvent) -> Verdict {
        let mut sends = Vec::new();
        if event.is_down {
            // Held keys repeat their press.
            self.held.get_or_insert(HeldSuper {
                since: event.time,
                was_used: false,
                is_passed_on: false,
            });
        } else if let Some(held) = self.held.take() {
            if held.is_passed_on {
                sends.extend(ALL.iter().rev().map(|key| (*key, false)));
            }
            let is_tap = !held.was_used && event.time.wrapping_sub(held.since) <= TAP_MS;
            if let Some(tap) = super_key.tap.filter(|_| is_tap) {
                sends.extend([(tap, true), (tap, false)]);
            }
        }
        Verdict {
            is_swallowed: true,
            fires: None,
            sends,
        }
    }

    /// Others see the press, which they need for shortcuts of their own.
    fn judge_win(&mut self, event: KeyEvent) -> Verdict {
        if event.is_down {
            // Held keys repeat their press.
            if !event.held.has(Modifiers::WIN) {
                self.is_win_alone = event.held == Modifiers::NONE && self.held.is_none();
            }
            return Verdict::default();
        }
        let was_alone = std::mem::take(&mut self.is_win_alone);
        let tap = Chord {
            modifiers: Modifiers::NONE,
            key: VK_LWIN,
        };
        let fires = self.known.iter().position(|chord| *chord == tap);
        let Some(fires) = fires.filter(|_| was_alone) else {
            return Verdict::default();
        };
        Verdict {
            is_swallowed: true,
            fires: Some(fires),
            sends: vec![(NO_KEY, true), (NO_KEY, false), (event.key, false)],
        }
    }

    fn judge_press(&mut self, event: KeyEvent) -> Verdict {
        if self.swallowed.contains(&event.key) {
            return Verdict {
                is_swallowed: true,
                ..Verdict::default()
            };
        }
        let pressed = Chord {
            modifiers: match self.held {
                // Those that are down were pressed on behalf of the super key.
                Some(held) if held.is_passed_on => Modifiers::SUPER,
                Some(_) => event.held.with(Modifiers::SUPER),
                None => event.held,
            },
            key: event.key,
        };
        let fires = self.known.iter().position(|chord| *chord == pressed);
        let mut sends = Vec::new();
        if let Some(held) = &mut self.held {
            held.was_used = true;
            if fires.is_none() {
                if !held.is_passed_on {
                    held.is_passed_on = true;
                    sends.extend(ALL.map(|key| (key, true)));
                    // In this order, the modifiers would come too late for it.
                    sends.push((event.key, true));
                }
                return Verdict {
                    is_swallowed: !sends.is_empty(),
                    fires,
                    sends,
                };
            }
        }
        if fires.is_some() {
            self.swallowed.push(event.key);
            if event.held.has(Modifiers::WIN) {
                sends.extend([(NO_KEY, true), (NO_KEY, false)]);
            }
        }
        Verdict {
            is_swallowed: fires.is_some(),
            fires,
            sends,
        }
    }

    fn forget_swallowed(&mut self, key: u16) -> bool {
        let position = self.swallowed.iter().position(|other| *other == key);
        position.map(|index| self.swallowed.remove(index)).is_some()
    }

    /// Windows did not tell of some releases, such as while the screen was
    /// locked. Returns what other programs still believe to be down.
    pub fn reset(&mut self) -> Vec<Stroke> {
        self.swallowed.clear();
        self.is_win_alone = false;
        let held = self.held.take().filter(|held| held.is_passed_on);
        held.map_or_else(Vec::new, |_| {
            ALL.iter().rev().map(|key| (*key, false)).collect()
        })
    }
}

/// Finds out which shortcut the user wants to set, where Windows would act on
/// the keys itself. Others go through.
#[derive(Debug, Default)]
pub struct Recorder {
    super_key: Option<u16>,
    held: Modifiers,
    is_win_alone: bool,
    swallowed: Vec<u16>,
    /// Told once all keys are up, so that nothing is left of them for others.
    pressed: Option<Chord>,
}

impl Recorder {
    pub fn new(super_key: Option<SuperKey>) -> Self {
        Self {
            super_key: super_key.map(|super_key| super_key.key),
            ..Self::default()
        }
    }

    /// Whether nobody else gets to see the event, and what was pressed.
    pub fn judge(&mut self, event: KeyEvent) -> (bool, Option<Chord>) {
        let is_swallowed = self.take_in(event);
        let is_over = self.held == Modifiers::NONE && self.swallowed.is_empty();
        (is_swallowed, self.pressed.take_if(|_| is_over))
    }

    fn take_in(&mut self, event: KeyEvent) -> bool {
        let is_win = [VK_LWIN, VK_RWIN].contains(&event.key);
        if is_win || self.super_key == Some(event.key) {
            self.take_in_held(event, is_win);
            return true;
        }
        if !event.is_down {
            let position = self.swallowed.iter().position(|key| *key == event.key);
            return position.map(|index| self.swallowed.remove(index)).is_some();
        }
        self.is_win_alone = false;
        if is_modifier(event.key) || self.held == Modifiers::NONE {
            return false;
        }
        if !self.swallowed.contains(&event.key) {
            self.swallowed.push(event.key);
            self.pressed = Some(Chord {
                modifiers: event.held.with(self.held),
                key: event.key,
            });
        }
        true
    }

    fn take_in_held(&mut self, event: KeyEvent, is_win: bool) {
        let modifier = if is_win {
            Modifiers::WIN
        } else {
            Modifiers::SUPER
        };
        if event.is_down {
            if !self.held.has(modifier) {
                let is_alone = self.held == Modifiers::NONE && event.held == Modifiers::NONE;
                self.is_win_alone = is_win && is_alone;
                self.held = self.held.with(modifier);
            }
            return;
        }
        self.held = self.held.without(modifier);
        if is_win && std::mem::take(&mut self.is_win_alone) {
            self.pressed = Some(Chord {
                modifiers: Modifiers::NONE,
                key: VK_LWIN,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CAPS: u16 = 0x14;
    const ESCAPE: u16 = 0x1B;
    const C: u16 = b'C' as u16;
    const V: u16 = b'V' as u16;
    const X: u16 = b'X' as u16;
    const NONE: Modifiers = Modifiers::NONE;
    const WIN: Modifiers = Modifiers::WIN;

    /// Super+C is the first chord, Win+V the second.
    fn chords() -> Chords {
        let super_key = SuperKey {
            key: CAPS,
            tap: Some(ESCAPE),
        };
        let chord = |modifiers, key| Chord { modifiers, key };
        Chords::new(
            Some(super_key),
            vec![chord(Modifiers::SUPER, C), chord(WIN, V)],
        )
    }

    fn press(chords: &mut Chords, key: u16, is_down: bool, time: u32, held: Modifiers) -> Verdict {
        chords.judge(KeyEvent {
            key,
            is_down,
            time,
            held,
        })
    }

    fn swallowed() -> Verdict {
        Verdict {
            is_swallowed: true,
            ..Verdict::default()
        }
    }

    #[test]
    fn a_super_shortcut_fires_once_and_nobody_else_sees_it() {
        let mut chords = chords();
        assert_eq!(press(&mut chords, CAPS, true, 0, NONE), swallowed());
        let fired = Verdict {
            fires: Some(0),
            ..swallowed()
        };
        assert_eq!(press(&mut chords, C, true, 50, NONE), fired);
        assert_eq!(press(&mut chords, C, true, 80, NONE), swallowed());
        assert_eq!(press(&mut chords, CAPS, false, 100, NONE), swallowed());
        assert_eq!(press(&mut chords, C, false, 120, NONE), swallowed());
        assert_eq!(press(&mut chords, C, true, 200, NONE), Verdict::default());
        assert_eq!(press(&mut chords, C, false, 210, NONE), Verdict::default());
    }

    #[test]
    fn a_tap_is_short_and_alone() {
        let tapped = |held_for: u32, start: u32, other: bool| {
            let mut chords = chords();
            press(&mut chords, CAPS, true, start, NONE);
            press(&mut chords, CAPS, true, start.wrapping_add(10), NONE);
            if other {
                press(&mut chords, C, true, start, NONE);
            }
            let end = start.wrapping_add(held_for);
            press(&mut chords, CAPS, false, end, NONE).sends
        };
        let escape = [(ESCAPE, true), (ESCAPE, false)];
        assert_eq!(tapped(100, 0, false), escape);
        assert_eq!(tapped(100, u32::MAX - 20, false), escape);
        assert_eq!(tapped(TAP_MS + 1, 0, false), []);
        assert_eq!(tapped(100, 0, true), []);
    }

    #[test]
    fn other_programs_get_all_modifiers_for_other_keys() {
        let mut chords = chords();
        press(&mut chords, CAPS, true, 0, NONE);
        let first = press(&mut chords, X, true, 10, NONE);
        let mut sent: Vec<Stroke> = ALL.iter().map(|key| (*key, true)).collect();
        sent.push((X, true));
        assert_eq!((first.is_swallowed, first.sends), (true, sent));
        assert_eq!(press(&mut chords, X, false, 20, NONE), Verdict::default());
        assert_eq!(press(&mut chords, X, true, 30, NONE), Verdict::default());
        let all = WIN
            .with(Modifiers::CTRL)
            .with(Modifiers::ALT)
            .with(Modifiers::SHIFT);
        assert_eq!(press(&mut chords, C, true, 35, all).fires, Some(0));
        let end = press(&mut chords, CAPS, false, 40, all);
        let released: Vec<Stroke> = ALL.iter().rev().map(|key| (*key, false)).collect();
        assert_eq!(end.sends, released);
    }

    #[test]
    fn win_shortcuts_do_not_open_start() {
        let mut chords = chords();
        let fired = press(&mut chords, V, true, 0, WIN);
        assert_eq!((fired.is_swallowed, fired.fires), (true, Some(1)));
        assert_eq!(fired.sends, [(NO_KEY, true), (NO_KEY, false)]);
        assert_eq!(press(&mut chords, V, false, 10, NONE), swallowed());
        let with_ctrl = WIN.with(Modifiers::CTRL);
        assert_eq!(press(&mut chords, V, true, 20, with_ctrl).fires, None);
        assert_eq!(press(&mut chords, V, true, 30, NONE), Verdict::default());
        assert_eq!(
            press(&mut chords, VK_LWIN, true, 40, NONE),
            Verdict::default()
        );
    }

    #[test]
    fn the_windows_key_alone_can_be_a_shortcut() {
        let tap = Chord {
            modifiers: NONE,
            key: VK_LWIN,
        };
        let mut with_tap = Chords::new(None, vec![tap]);
        for key in [VK_LWIN, VK_RWIN] {
            assert_eq!(press(&mut with_tap, key, true, 0, NONE), Verdict::default());
            assert_eq!(press(&mut with_tap, key, true, 9, WIN), Verdict::default());
            let opened = press(&mut with_tap, key, false, 900, WIN);
            assert_eq!((opened.is_swallowed, opened.fires), (true, Some(0)));
            assert_eq!(
                opened.sends,
                [(NO_KEY, true), (NO_KEY, false), (key, false)]
            );
        }
        press(&mut with_tap, VK_LWIN, true, 0, NONE);
        assert_eq!(press(&mut with_tap, X, true, 5, WIN), Verdict::default());
        press(&mut with_tap, X, false, 9, WIN);
        assert_eq!(
            press(&mut with_tap, VK_LWIN, false, 20, WIN),
            Verdict::default()
        );
        let ctrl = Modifiers::CTRL;
        press(&mut with_tap, VK_LWIN, true, 0, ctrl);
        assert_eq!(
            press(&mut with_tap, VK_LWIN, false, 5, WIN),
            Verdict::default()
        );

        let mut without = chords();
        press(&mut without, VK_LWIN, true, 0, NONE);
        assert_eq!(
            press(&mut without, VK_LWIN, false, 5, WIN),
            Verdict::default()
        );
    }

    #[test]
    fn a_recorder_takes_only_what_windows_would_act_on() {
        let super_key = SuperKey {
            key: CAPS,
            tap: None,
        };
        let mut recorder = Recorder::new(Some(super_key));
        let mut press = |key, is_down, held| {
            recorder.judge(KeyEvent {
                key,
                is_down,
                time: 0,
                held,
            })
        };
        let chord = |modifiers, key| Some(Chord { modifiers, key });
        assert_eq!(press(C, true, Modifiers::CTRL), (false, None));
        assert_eq!(press(C, false, Modifiers::CTRL), (false, None));

        assert_eq!(press(VK_LWIN, true, NONE), (true, None));
        assert_eq!(press(VK_LWIN, true, NONE), (true, None));
        assert_eq!(press(VK_LWIN, false, NONE), (true, chord(NONE, VK_LWIN)));

        press(VK_LWIN, true, NONE);
        let shift = Modifiers::SHIFT;
        assert_eq!(press(VK_LSHIFT, true, NONE), (false, None));
        assert_eq!(press(V, true, shift), (true, None));
        assert_eq!(press(V, true, shift), (true, None));
        assert_eq!(press(VK_LWIN, false, shift), (true, None));
        assert_eq!(press(V, false, shift), (true, chord(WIN.with(shift), V)));

        assert_eq!(press(CAPS, true, NONE), (true, None));
        assert_eq!(press(C, true, NONE), (true, None));
        assert_eq!(press(C, false, NONE), (true, None));
        assert_eq!(press(CAPS, false, NONE), (true, chord(Modifiers::SUPER, C)));
        assert_eq!(press(C, true, NONE), (false, None));
    }

    #[test]
    fn a_missed_release_leaves_nothing_behind() {
        let mut chords = chords();
        press(&mut chords, CAPS, true, 0, NONE);
        press(&mut chords, X, true, 10, NONE);
        assert_eq!(chords.reset().len(), ALL.len());
        assert_eq!(press(&mut chords, C, true, 20, NONE), Verdict::default());
        assert_eq!(chords.reset(), []);
    }
}
