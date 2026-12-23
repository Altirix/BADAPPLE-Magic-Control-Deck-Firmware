//! Everything about the trackpad that is a matter of taste, but for how the clicks feel: that is set on the deck, and
//! in [`super::haptics`].
//!
//! Lengths are in the trackpad's own units, [`MM`] to a millimetre. All numbers are guesses until there is a
//! trackpad to try them on.

use super::{gesture::Gestures, motion::Curve};

/// Trackpad units in a millimetre, from the sizes Linux lists for the 15-inch trackpad.
pub const MM: i32 = 95;

/// How hard the pad must be pressed to click.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum Firmness {
    /// A light press.
    Light,
    /// Where the trackpad itself reports a click.
    #[default]
    Medium,
    /// A hard press.
    Firm,
}

impl Firmness {
    /// The force that clicks. `None` leaves it to the trackpad.
    pub(super) const fn force(self) -> Option<i32> {
        match self {
            Self::Light => Some(90),
            Self::Medium => None,
            Self::Firm => Some(200),
        }
    }
}

/// The trackpad's settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct Settings {
    /// Pointer speed in per cent.
    pub pointer_percent: u16,
    /// How the pointer speeds up with the finger.
    pub pointer_curve: Curve,
    /// Scroll speed in per cent.
    pub scroll_percent: u16,
    /// How scrolling speeds up with the fingers.
    pub scroll_curve: Curve,
    /// The page follows the fingers. False scrolls the other way, as a wheel does.
    pub natural_scroll: bool,
    /// Milliseconds in which a page thrown by the fingers loses half its speed. Zero stops it at once.
    pub glide_ms: u16,
    /// A tap clicks, without pressing the pad down.
    pub tap_to_click: bool,
    /// How hard a click is.
    pub firmness: Firmness,
    /// The force of the second, deeper click.
    pub deep_force: u16,
    /// What the gestures do.
    pub gestures: Gestures,
}

impl Settings {
    /// Settings to start from.
    pub const DEFAULT: Self = Self {
        pointer_percent: 100,
        pointer_curve: Curve::POINTER,
        scroll_percent: 100,
        scroll_curve: Curve::SCROLL,
        natural_scroll: true,
        glide_ms: 325,
        tap_to_click: true,
        firmness: Firmness::Medium,
        deep_force: 350,
        gestures: Gestures::DEFAULT,
    };
}

impl Default for Settings {
    fn default() -> Self {
        Self::DEFAULT
    }
}
