//! How hard the battery may be worked: charge and discharge current, temperature, and what to do beyond them.
//!
//! The board can't disconnect the battery, and the charger does not limit the current out of it. Firmware looks every
//! two seconds and can only switch loads off. Short circuits are for the haptic fuse and the pack's own protection.

use crate::{
    bq25792::{Cells, Measurements, Status},
    gauge::Readings,
    power::{APPLE_PACK_MIN_MV, Pack},
};

/// The battery's copper on the core board, and the own-pack connector's three contacts.
const BOARD_MA: u16 = 3_000;
/// The most for charging an own pack, which leaves that connector some room (`power.md`: 0.5C of 5 Ah).
const OWN_CHARGE_MA: u16 = 2_500;
/// The least the charger can be set to.
const LEAST_CHARGE_MA: u16 = 50;
/// The capacity to count on when nobody said what the own pack is.
const UNKNOWN_OWN_MAH: u16 = 1_000;
/// The same for an Apple pack whose gauge doesn't give its capacity: far less than any holds.
const UNKNOWN_APPLE_MAH: u16 = 2_000;

/// Charging stops below freezing, where it plates lithium, and above 45 °C. Tenths of a degree.
const CHARGE_COLD_DC: i16 = 0;
const CHARGE_HOT_DC: i16 = 450;
/// Below this it is slow.
const CHARGE_COOL_DC: i16 = 100;
/// How far a pack may be over the voltage it asks for. Setting the charger that far under a pack stops its converter,
/// and the deck would run from the battery.
const OVER_WANTED_MV: u16 = 100;
/// How far the temperature must come back before charging goes on.
const CHARGE_BACK_DC: i16 = 30;
/// Rounds without a fault before charging goes on.
const CLEAN_ROUNDS: u8 = 5;

/// Where the load is reduced, cut to the least, and switched off.
const LOAD_WARM_DC: i16 = 500;
const LOAD_HOT_DC: i16 = 550;
const LOAD_OFF_DC: i16 = 600;
/// Under load: on one cell haptic clicks pull the 3.3 V rail down from the first.
const LOW_ONE_CELL_MV: u16 = 3_700;
const LOW_CELL_MV: u16 = 3_550;
/// With power on the input, the battery gives less than this unless the source is too weak.
const HELPING_MA: u16 = 100;
/// Rounds over the limit before the load is cut one step.
const OVER_ROUNDS: u8 = 2;
/// Rounds far over the limit, with the least load, before switching off.
const SEVERE_ROUNDS: u8 = 3;
/// Rounds well inside the limits before the load goes up a step: a minute, so that lights don't flicker.
const CALM_ROUNDS: u8 = 30;

/// What is known about an own pack. Fill it in from the pack's data sheet.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct OwnPack {
    /// Capacity. Without it the pack counts as 1000 mAh.
    pub capacity_mah: Option<u16>,
    /// The most it may be charged with, if less than half its capacity an hour.
    pub max_charge_ma: Option<u16>,
    /// The most it gives for long, if not its capacity in an hour.
    pub max_discharge_ma: Option<u16>,
}

/// The currents a pack may be worked with, in milliamperes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct Limits {
    /// Into the pack: half its capacity an hour, within what the board carries.
    pub charge: u16,
    /// Into the pack when it is cool, or its temperature unknown: a fifth of its capacity an hour.
    pub cool_charge: u16,
    /// Out of the pack, for long: its capacity in an hour, within what the board carries.
    pub discharge: u16,
}

impl Limits {
    /// Works out the limits. An Apple pack's gauge knows its capacity, an own pack's must be told.
    #[must_use]
    pub fn new(pack: Pack, gauge: Option<&Readings>, own: &OwnPack) -> Self {
        let (mah, charge, discharge) = match pack {
            Pack::Apple { .. } => {
                (gauge.and_then(|now| now.full_mah).unwrap_or(UNKNOWN_APPLE_MAH), BOARD_MA, None)
            }
            Pack::Own(_) => (
                own.capacity_mah.unwrap_or(UNKNOWN_OWN_MAH),
                own.max_charge_ma.unwrap_or(OWN_CHARGE_MA).min(OWN_CHARGE_MA),
                own.max_discharge_ma,
            ),
        };
        let charge_ma = (mah / 2).min(charge).max(LEAST_CHARGE_MA);
        Self {
            charge: charge_ma,
            cool_charge: (mah / 5).clamp(LEAST_CHARGE_MA, charge_ma),
            discharge: discharge.unwrap_or(mah).min(BOARD_MA),
        }
    }
}

/// Why charging waits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum Hold {
    /// The pack is too cold.
    Cold,
    /// The pack is too hot.
    Hot,
    /// The pack asks for no current: full, or for a reason of its own.
    PackAsks,
    /// The Apple pack's gauge stopped answering.
    GaugeSilent,
    /// The charger reports a fault, or did a moment ago.
    ChargerFault,
    /// Charging took too long. Unplugging the source clears it.
    TookTooLong,
}

impl Hold {
    /// Whether something is wrong, rather than the pack being full or the room cold.
    #[must_use]
    pub const fn is_trouble(self) -> bool {
        match self {
            Self::Cold | Self::PackAsks => false,
            Self::Hot | Self::GaugeSilent | Self::ChargerFault | Self::TookTooLong => true,
        }
    }
}

/// Decides, round by round, whether to charge and how fast.
#[derive(Clone, Copy, Debug, Default)]
pub struct ChargeGuard {
    temperature: Option<Hold>,
    fault_rounds: u8,
    took_too_long: bool,
}

impl ChargeGuard {
    /// Takes one round's readings, and gives the charge current.
    ///
    /// # Errors
    /// The reason not to charge now.
    pub fn update(
        &mut self,
        pack: Pack,
        limits: Limits,
        gauge: Option<&Readings>,
        status: Status,
    ) -> Result<u16, Hold> {
        self.took_too_long = status.vbus_present && (self.took_too_long || status.timer_expired);
        self.fault_rounds =
            if status.stops_charging() { CLEAN_ROUNDS } else { self.fault_rounds.saturating_sub(1) };
        if self.took_too_long {
            return Err(Hold::TookTooLong);
        }
        if self.fault_rounds > 0 {
            return Err(Hold::ChargerFault);
        }
        let Pack::Apple { .. } = pack else {
            // Nothing on the board measures an own pack's temperature.
            return Ok(limits.charge);
        };
        let gauge = gauge.ok_or(Hold::GaugeSilent)?;
        self.temperature = gauge.temperature_dc.and_then(|now| hold_for_temperature(self.temperature, now));
        if let Some(hold) = self.temperature {
            return Err(hold);
        }
        if gauge.alarms.stop_charging()
            || gauge.wanted_current_ma < LEAST_CHARGE_MA
            || gauge.wanted_voltage_mv < APPLE_PACK_MIN_MV
            || gauge.voltage_mv > gauge.wanted_voltage_mv.saturating_add(OVER_WANTED_MV)
        {
            return Err(Hold::PackAsks);
        }
        let limit = match gauge.temperature_dc {
            Some(now) if now >= CHARGE_COOL_DC => limits.charge,
            Some(_) | None => limits.cool_charge,
        };
        Ok(limit.min(gauge.wanted_current_ma))
    }
}

fn hold_for_temperature(before: Option<Hold>, now_dc: i16) -> Option<Hold> {
    let cold = if before == Some(Hold::Cold) { CHARGE_COLD_DC + CHARGE_BACK_DC } else { CHARGE_COLD_DC };
    let hot = if before == Some(Hold::Hot) { CHARGE_HOT_DC - CHARGE_BACK_DC } else { CHARGE_HOT_DC };
    if now_dc < cold {
        Some(Hold::Cold)
    } else if now_dc > hot {
        Some(Hold::Hot)
    } else {
        None
    }
}

/// The current out of the battery. The charger and the gauge both measure it: the higher one counts.
#[must_use]
pub fn discharge_ma(now: Measurements, gauge: Option<&Readings>) -> u16 {
    let out = |ma: i16| ma.min(0).unsigned_abs();
    out(now.ibat_ma).max(gauge.map_or(0, |gauge| out(gauge.current_ma)))
}

/// Whether the input carries the deck. With a weak source the battery helps out, and runs down with the cable in.
#[must_use]
pub fn runs_from_input(input_present: bool, now: Measurements, gauge: Option<&Readings>) -> bool {
    input_present && discharge_ma(now, gauge) < HELPING_MA
}

/// How much the deck may draw.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum Load {
    /// Everything.
    #[default]
    Normal,
    /// Dim the lights, soften the haptic clicks.
    Reduced,
    /// Lights and haptic clicks off.
    Minimal,
    /// Switch the deck off: the battery is in danger even so.
    Off,
}

/// Cuts the load when the battery gives too much, gets hot or runs low.
#[derive(Clone, Copy, Debug, Default)]
pub struct LoadGuard {
    level: Load,
    over: u8,
    severe: u8,
    calm: u8,
}

impl LoadGuard {
    /// Takes one round's readings. Don't take them during a haptic click.
    pub fn update(
        &mut self,
        cells: Cells,
        limits: Limits,
        now: Measurements,
        gauge: Option<&Readings>,
        input_present: bool,
    ) -> Load {
        let draw = discharge_ma(now, gauge);
        let powered = runs_from_input(input_present, now, gauge);
        let temperature = gauge.and_then(|gauge| gauge.temperature_dc);
        let severe = draw > limits.discharge.saturating_add(limits.discharge / 2)
            || temperature.is_some_and(|dc| dc >= LOAD_OFF_DC);
        self.over = if draw > limits.discharge { self.over.saturating_add(1) } else { 0 };
        self.severe = if severe && self.level >= Load::Minimal { self.severe.saturating_add(1) } else { 0 };

        let floor = for_temperature(temperature, 0).max(for_voltage(cells, now.vbat_mv, powered, 0));
        let mut level = self.level.max(floor);
        if self.over >= OVER_ROUNDS {
            self.over = 0;
            level = level.max(match self.level {
                Load::Normal => Load::Reduced,
                Load::Reduced | Load::Minimal => Load::Minimal,
                Load::Off => Load::Off,
            });
        }
        if self.severe >= SEVERE_ROUNDS {
            level = Load::Off;
        }

        // Back up only from well inside every limit, or the load would go up and down for ever.
        let floor = for_temperature(temperature, 50).max(for_voltage(cells, now.vbat_mv, powered, 50));
        let calm = level == self.level
            && floor < level
            && u32::from(draw).saturating_mul(5) <= u32::from(limits.discharge).saturating_mul(4);
        self.calm = if calm { self.calm.saturating_add(1) } else { 0 };
        if self.calm >= CALM_ROUNDS {
            self.calm = 0;
            level = match level {
                Load::Normal | Load::Reduced => Load::Normal,
                Load::Minimal => Load::Reduced,
                Load::Off => Load::Off,
            };
        }
        self.level = level;
        level
    }
}

/// The least cut for a temperature, `margin` tenths of a degree early.
fn for_temperature(now_dc: Option<i16>, margin: i16) -> Load {
    match now_dc.map(|dc| dc.saturating_add(margin)) {
        Some(LOAD_HOT_DC..) => Load::Minimal,
        Some(LOAD_WARM_DC..) => Load::Reduced,
        Some(_) | None => Load::Normal,
    }
}

/// The least cut for a battery voltage, `margin` millivolts a cell early.
fn for_voltage(cells: Cells, vbat_mv: u16, powered: bool, margin: u16) -> Load {
    let below = |cell_mv: u16| vbat_mv < cells.count().saturating_mul(cell_mv.saturating_add(margin));
    if powered {
        Load::Normal
    } else if below(LOW_CELL_MV) {
        Load::Minimal
    } else if cells == Cells::One && below(LOW_ONE_CELL_MV) {
        Load::Reduced
    } else {
        Load::Normal
    }
}
