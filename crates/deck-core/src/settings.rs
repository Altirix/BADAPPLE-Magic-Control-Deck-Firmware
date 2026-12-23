//! What the user can change, and keeps when the deck is off.

use serde::{Deserialize, Serialize};

use crate::{capacity::Capacity, deck::Host, keyboard::keymap::Options, trackpad::haptics::Haptics};

/// Raise this with every change to [`Settings`]. Settings of another version are dropped for the defaults.
pub const VERSION: u8 = 4;

/// The settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct Settings {
    /// How the keys are laid out.
    pub keyboard: Options,
    /// How the trackpad's clicks feel.
    pub haptics: Haptics,
    /// Keyboard light, 0 to 255.
    pub key_light: u8,
    /// Touch Bar brightness, 0 to 255.
    pub touch_bar_brightness: u8,
    /// The computer to use whenever it can be reached. `None` takes the best one.
    pub preferred_host: Option<Host>,
    /// What the last battery test found. Only for showing: the limits don't follow it.
    pub battery_test: Option<Capacity>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            keyboard: Options::default(),
            haptics: Haptics::default(),
            key_light: 96,
            touch_bar_brightness: 160,
            preferred_host: None,
            battery_test: None,
        }
    }
}
