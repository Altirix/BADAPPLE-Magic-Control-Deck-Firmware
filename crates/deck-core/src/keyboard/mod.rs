//! From key switches to what the computer sees.
//!
//! Both models end up as a [`KeySet`]: the A1990's trackpad controller reports HID key codes itself, the A2141's
//! [`matrix`] is scanned, debounced and translated. [`layers`] then turns the
//! set into what the computer sees, as [`keymap`] says.

pub mod debounce;
pub mod hid;
pub mod keymap;
pub mod layers;
pub mod matrix;

use serde::{Deserialize, Serialize};

/// A key, named by its code on the HID keyboard page (`0x04` is A).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct Key(pub u8);

/// The key codes the firmware itself needs by name.
impl Key {
    /// The value HID uses for "no key".
    pub const NONE: Self = Self(0x00);
    /// Enter.
    pub const ENTER: Self = Self(0x28);
    /// Escape.
    pub const ESCAPE: Self = Self(0x29);
    /// Backspace.
    pub const BACKSPACE: Self = Self(0x2A);
    /// Tab.
    pub const TAB: Self = Self(0x2B);
    /// Caps lock.
    pub const CAPS_LOCK: Self = Self(0x39);
    /// F1. F2 to F12 follow it.
    pub const F1: Self = Self(0x3A);
    /// F12.
    pub const F12: Self = Self(0x45);
    /// Insert.
    pub const INSERT: Self = Self(0x49);
    /// Home.
    pub const HOME: Self = Self(0x4A);
    /// Page up.
    pub const PAGE_UP: Self = Self(0x4B);
    /// Forward delete.
    pub const DELETE: Self = Self(0x4C);
    /// End.
    pub const END: Self = Self(0x4D);
    /// Page down.
    pub const PAGE_DOWN: Self = Self(0x4E);
    /// Right arrow.
    pub const RIGHT: Self = Self(0x4F);
    /// Left arrow.
    pub const LEFT: Self = Self(0x50);
    /// Down arrow.
    pub const DOWN: Self = Self(0x51);
    /// Up arrow.
    pub const UP: Self = Self(0x52);
    /// Left control. The other seven modifiers follow it.
    pub const LEFT_CTRL: Self = Self(0xE0);
    /// Left shift.
    pub const LEFT_SHIFT: Self = Self(0xE1);
    /// Left alt (option).
    pub const LEFT_ALT: Self = Self(0xE2);
    /// Left GUI (command).
    pub const LEFT_GUI: Self = Self(0xE3);
    /// Right shift.
    pub const RIGHT_SHIFT: Self = Self(0xE5);
    /// Right alt (option).
    pub const RIGHT_ALT: Self = Self(0xE6);
    /// Right GUI (command).
    pub const RIGHT_GUI: Self = Self(0xE7);

    /// The digit on the key, in the row above the letters.
    #[must_use]
    pub const fn digit(self) -> Option<u8> {
        match self.0 {
            code @ 0x1E..=0x26 => Some(code.saturating_sub(0x1D)),
            0x27 => Some(0),
            _ => None,
        }
    }

    /// The key's bit in a HID modifier byte, if it is a modifier.
    #[must_use]
    pub const fn modifier_bit(self) -> Option<u8> {
        if self.0 & 0xF8 == 0xE0 { Some(1 << (self.0 & 0x07)) } else { None }
    }
}

/// The keys held down at one moment, and the Fn key, which HID has no code for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct KeySet {
    low: u128,
    high: u128,
    /// Whether Fn is held.
    pub fn_held: bool,
}

impl KeySet {
    /// Nothing pressed.
    pub const EMPTY: Self = Self { low: 0, high: 0, fn_held: false };

    /// Adds a key. [`Key::NONE`] is ignored.
    pub const fn insert(&mut self, key: Key) {
        if key.0 == Key::NONE.0 {
            return;
        }
        let bit = 1_u128 << (key.0 & 0x7F);
        if key.0 < 0x80 {
            self.low |= bit;
        } else {
            self.high |= bit;
        }
    }

    /// Whether a key is held.
    #[must_use]
    pub const fn contains(&self, key: Key) -> bool {
        let half = if key.0 < 0x80 { self.low } else { self.high };
        half & (1_u128 << (key.0 & 0x7F)) != 0
    }

    /// Whether nothing is held, Fn included.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.low == 0 && self.high == 0 && !self.fn_held
    }

    /// The keys held, in code order.
    pub fn iter(&self) -> impl Iterator<Item = Key> + use<> {
        let set = *self;
        (1..=u8::MAX).map(Key).filter(move |key| set.contains(*key))
    }
}

impl FromIterator<Key> for KeySet {
    fn from_iter<T: IntoIterator<Item = Key>>(keys: T) -> Self {
        let mut set = Self::EMPTY;
        for key in keys {
            set.insert(key);
        }
        set
    }
}
