//! What the gestures do. This is the file to edit to change a gesture.

use crate::keyboard::{Key, KeySet, hid::MediaKey};
use heapless::Deque;

/// How long a gesture's keys are held.
const HOLD_MS: u64 = 30;
/// Pause between the keys of two gestures.
const GAP_MS: u64 = 20;

/// Modifier bits of a [`Action::Keys`], as in a HID report.
pub mod modifier {
    /// Control.
    pub const CTRL: u8 = 1;
    /// Shift.
    pub const SHIFT: u8 = 2;
    /// Alt.
    pub const ALT: u8 = 4;
    /// The Windows key.
    pub const WIN: u8 = 8;
}
use modifier::{ALT, CTRL, WIN};

/// Something a gesture can do.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum Action {
    /// Nothing.
    #[default]
    None,
    /// Press a shortcut: [`modifier`] bits and a key, which can be [`Key::NONE`].
    Keys(u8, Key),
    /// Press a media key.
    Media(MediaKey),
    /// Click a mouse button: 1 left, 2 right, 4 middle, 8 back, 16 forward.
    Click(u8),
}

/// One swipe in each direction.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct Swipes {
    /// Towards the keyboard.
    pub up: Action,
    /// Towards the user.
    pub down: Action,
    /// To the left.
    pub left: Action,
    /// To the right.
    pub right: Action,
}

/// What every gesture does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct Gestures {
    /// Two fingers spread or pinched zoom, as Ctrl and the wheel.
    pub zoom: bool,
    /// Swipes with three fingers.
    pub three: Swipes,
    /// Swipes with four fingers or five.
    pub four: Swipes,
    /// Four fingers or five pinched together.
    pub pinch: Action,
    /// Four fingers or five spread.
    pub spread: Action,
    /// A tap with three fingers.
    pub three_tap: Action,
    /// A tap with four fingers.
    pub four_tap: Action,
    /// Pressing through a click to the second one, without moving.
    pub deep_click: Action,
    /// Each step up along the right edge.
    pub edge_up: Action,
    /// Each step down along the right edge. If both are [`Action::None`], the edge is like the rest of the pad.
    pub edge_down: Action,
}

impl Gestures {
    /// Apple's gestures where Windows has something like them.
    pub const DEFAULT: Self = Self {
        zoom: true,
        three: Swipes {
            // Task view, for Mission Control.
            up: Action::Keys(WIN, Key(0x2B)),
            // Show the desktop.
            down: Action::Keys(WIN, Key(0x07)),
            // The desktop on the right follows the fingers to the left.
            left: Action::Keys(CTRL | WIN, Key::RIGHT),
            right: Action::Keys(CTRL | WIN, Key::LEFT),
        },
        four: Swipes {
            // Bigger and smaller window.
            up: Action::Keys(WIN, Key::UP),
            down: Action::Keys(WIN, Key::DOWN),
            // Forward and back.
            left: Action::Keys(ALT, Key::RIGHT),
            right: Action::Keys(ALT, Key::LEFT),
        },
        // The start menu, for Launchpad.
        pinch: Action::Keys(WIN, Key::NONE),
        // Show the desktop.
        spread: Action::Keys(WIN, Key(0x07)),
        three_tap: Action::Click(4),
        // Quick settings.
        four_tap: Action::Keys(WIN, Key(0x04)),
        deep_click: Action::Media(MediaKey::PlayPause),
        edge_up: Action::Media(MediaKey::VolumeUp),
        edge_down: Action::Media(MediaKey::VolumeDown),
    };

    /// Whether the right edge is a dial.
    pub(super) fn has_dial(&self) -> bool {
        (self.edge_up, self.edge_down) != (Action::None, Action::None)
    }
}

/// Presses and releases the keys of the gestures, one after the other.
#[derive(Clone, Debug, Default)]
pub(super) struct Player {
    waiting: Deque<Action, 8>,
    now: Option<Action>,
    /// When the present state ends.
    until: u64,
}

impl Player {
    /// Queues an action. When the queue is full it is dropped: that is a dial turned too fast.
    pub(super) fn play(&mut self, action: Action) {
        if action != Action::None {
            self.waiting.push_back(action).unwrap_or(());
        }
    }

    /// Moves on to `now`. Returns when to call again.
    pub(super) fn step(&mut self, now: u64) -> Option<u64> {
        if now >= self.until {
            if self.now.take().is_some() {
                self.until = now.saturating_add(GAP_MS);
            } else if let Some(action) = self.waiting.pop_front() {
                self.now = Some(action);
                self.until = now.saturating_add(HOLD_MS);
            }
        }
        (self.now.is_some() || !self.waiting.is_empty()).then_some(self.until)
    }

    /// The keys held.
    pub(super) fn keys(&self) -> KeySet {
        let Some(Action::Keys(modifiers, key)) = self.now else { return KeySet::EMPTY };
        let modifiers = (0..8_u8).filter(|bit| modifiers & (1 << bit) != 0).map(|bit| Key(0xE0 | bit));
        modifiers.chain([key]).collect()
    }

    /// The media key held.
    pub(super) const fn media(&self) -> Option<MediaKey> {
        if let Some(Action::Media(key)) = self.now { Some(key) } else { None }
    }

    /// The mouse buttons held.
    pub(super) const fn buttons(&self) -> u8 {
        if let Some(Action::Click(buttons)) = self.now { buttons } else { 0 }
    }
}
