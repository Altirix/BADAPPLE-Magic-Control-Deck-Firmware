//! What the bar has to know about the rest of the deck.

use crate::{
    deck::{Battery, Charge, Hosts},
    keyboard::keymap::Layer,
    link::DeckState,
    selftest::Model,
};

/// Everything the bar shows of the deck.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct State {
    /// What the core sends.
    pub deck: DeckState,
    /// The bar's own brightness, 0 to 255.
    pub brightness: u8,
    /// A computer wants to pair, and shows this six-digit code.
    pub pairing: Option<u32>,
    /// New firmware is going in: how far it is, in percent.
    pub updating: Option<u8>,
}

impl State {
    /// Before the core has said anything. With an Escape key: one too many does less harm than none.
    pub const START: Self = Self {
        deck: DeckState {
            model: Model::A1990,
            layer: Layer::Base,
            fn_held: false,
            media_row: false,
            caps_lock: false,
            modifiers: 0,
            key_light: 0,
            battery: None,
            host: None,
            connected: Hosts::NONE,
            pairing: None,
            updating: None,
        },
        brightness: 160,
        pairing: None,
        updating: None,
    };
}

/// Whether a charger is plugged in.
pub(super) fn plugged_in(battery: Option<Battery>) -> bool {
    battery.is_some_and(|battery| battery.charge != Charge::Discharging)
}

/// Whether the battery is nearly empty and nothing charges it.
pub(super) fn is_low(battery: Option<Battery>) -> bool {
    battery.is_some_and(|battery| {
        battery.charge == Charge::Discharging
            && battery.percent.is_some_and(|percent| percent <= super::LOW_PERCENT)
    })
}

/// Power into or out of the battery, in whole watts.
pub(super) fn watts(battery: &Battery) -> u32 {
    u32::from(battery.voltage_mv)
        .saturating_mul(u32::from(battery.current_ma.unsigned_abs()))
        .saturating_add(500_000)
        / 1_000_000
}
