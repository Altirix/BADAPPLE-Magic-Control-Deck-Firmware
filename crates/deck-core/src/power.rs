//! The rules for the battery and the inputs, from the hardware notes (`power.md`, `design-notes.md`).

use embedded_hal_async::{delay::DelayNs, i2c::I2c};

use crate::{
    battery::Hold,
    bq25792::{Bq25792, Cells, ChargeState, ChargeTimer, Error, Measurements, Status, Watchdog},
    ch224q::Source,
    deck::{Battery, Charge},
    gauge::Readings,
};

/// The most the Apple pack may be charged to, whatever its gauge asks for.
pub const APPLE_PACK_MAX_MV: u16 = 13_050;
/// The least the charger can be set to for three cells. A gauge that asks for less wants no charge.
pub const APPLE_PACK_MIN_MV: u16 = 10_800;
/// Where an Apple pack, and any other, is over-charged, for each cell. A full Apple pack sits at 4.35 V, and neither
/// the charger nor its converter is exact.
const APPLE_CELL_LIMIT_MV: u16 = 4_450;
const OWN_CELL_LIMIT_MV: u16 = 4_350;
/// The board's clamp on the input current (`ILIM_HIZ`).
const INPUT_CLAMP_MA: u16 = 2_360;
/// What an unknown source is asked for: a plain USB port.
const UNKNOWN_SOURCE_MA: u16 = 500;
/// What a BC1.2 brick guarantees.
const BRICK_MA: u16 = 1_500;
/// The input voltage limit on a 5 V source. The nRF52840's USB supply needs the room.
const FIVE_VOLT_LIMIT_MV: u16 = 4_800;
/// Under load, about 5 % left: the Touch Bar controller's supply can't be held below this.
const CUTOFF_CELL_MV: u16 = 3_450;
/// Samples in a row before the cut-off counts.
const CUTOFF_SAMPLES: u8 = 4;

/// The battery fitted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum Pack {
    /// Apple's three-cell pack, with the charge voltage its gauge asks for.
    Apple {
        /// Charge voltage, held between [`APPLE_PACK_MIN_MV`] and [`APPLE_PACK_MAX_MV`].
        charge_mv: u16,
    },
    /// An own pack of one to three cells.
    Own(Cells),
}

/// Why the battery must not be charged.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum PackFault {
    /// The PROG resistor says four cells, or an Apple gauge answers on a board not set for three.
    WrongProgResistor,
    /// The battery's voltage is under 2.5 V a cell, or over 4.35 V, 4.45 V for Apple's: a flat, missing or
    /// different pack.
    VoltageOutOfRange,
}

impl Pack {
    /// Works out the pack from the cell count and the gauge, if one answered.
    ///
    /// # Errors
    /// [`PackFault::WrongProgResistor`] when the two don't go together.
    pub fn identify(cells: Cells, gauge: Option<&Readings>) -> Result<Self, PackFault> {
        match (cells, gauge) {
            (Cells::Three, Some(readings)) => Ok(Self::Apple {
                charge_mv: readings.wanted_voltage_mv.clamp(APPLE_PACK_MIN_MV, APPLE_PACK_MAX_MV),
            }),
            (Cells::Four, _) | (_, Some(_)) => Err(PackFault::WrongProgResistor),
            (cells, None) => Ok(Self::Own(cells)),
        }
    }

    /// Works out the pack again, knowing what it was the last time.
    ///
    /// An Apple pack stays one when its gauge stops answering: taken for an own pack, it would be charged without
    /// its temperature. [`crate::battery::ChargeGuard`] stops the charging meanwhile.
    ///
    /// # Errors
    /// As for [`Pack::identify`].
    pub fn identify_again(
        before: Option<Self>,
        cells: Cells,
        gauge: Option<&Readings>,
    ) -> Result<Self, PackFault> {
        match (before, gauge) {
            (Some(apple @ Self::Apple { .. }), None) if cells == Cells::Three => Ok(apple),
            _ => Self::identify(cells, gauge),
        }
    }

    /// The cell count.
    #[must_use]
    pub const fn cells(self) -> Cells {
        match self {
            Self::Apple { .. } => Cells::Three,
            Self::Own(cells) => cells,
        }
    }

    /// Whether the haptic rail comes from the 10 V boost, which `HAPTIC_EN` turns on.
    #[must_use]
    pub const fn needs_haptic_boost(self) -> bool {
        matches!(self, Self::Own(Cells::One | Cells::Two))
    }

    /// Checks the battery voltage against the cell count, before anything is charged.
    ///
    /// # Errors
    /// [`PackFault::VoltageOutOfRange`].
    pub fn check_voltage(self, vbat_mv: u16) -> Result<(), PackFault> {
        let count = self.cells().count();
        let limit = match self {
            Self::Apple { .. } => APPLE_CELL_LIMIT_MV,
            Self::Own(_) => OWN_CELL_LIMIT_MV,
        };
        let range = count.saturating_mul(2_500)..=count.saturating_mul(limit);
        if range.contains(&vbat_mv) { Ok(()) } else { Err(PackFault::VoltageOutOfRange) }
    }
}

/// The input current to allow with these sources attached, one entry for each port that answered.
///
/// The highest voltage supplies and firmware can't see which port that is, so the weakest source sets the limit:
/// a computer's port is never asked for more than it offers.
#[must_use]
pub fn input_current_limit(sources: impl IntoIterator<Item = Source>) -> u16 {
    sources
        .into_iter()
        .map(|source| match source {
            Source::PowerDelivery { max_ma } => max_ma,
            Source::Brick => BRICK_MA,
            Source::Unknown => UNKNOWN_SOURCE_MA,
        })
        .min()
        .unwrap_or(UNKNOWN_SOURCE_MA)
        .clamp(100, INPUT_CLAMP_MA)
}

/// The input voltage limit for the voltage now on the input.
///
/// The charger latches this at plug-in, and a 20 V value would lock out a 5 V source left on another port. With
/// several sources the 5 V limit is always safe. With one, 90 % of its voltage.
#[must_use]
pub fn input_voltage_limit(vbus_mv: u16, sources: usize) -> u16 {
    if sources > 1 {
        return FIVE_VOLT_LIMIT_MV;
    }
    let ninety_percent = (vbus_mv / 10).saturating_mul(9);
    ninety_percent.clamp(FIVE_VOLT_LIMIT_MV, 18_000)
}

/// Prepares the charger for the pack. The caller drives CE low afterwards, and not before.
///
/// The charge voltage goes first: until it is written, a full Apple pack sits at the default setting's
/// over-voltage threshold and the converter stops. Charging is off in the register while this runs.
///
/// # Errors
/// When the charger does not answer or refuses a value.
pub async fn configure_charger<I: I2c>(
    charger: &mut Bq25792<I>,
    pack: Pack,
    charge_ma: u16,
    watchdog: Watchdog,
) -> Result<(), Error<I::Error>> {
    if let Pack::Apple { charge_mv } = pack {
        charger.set_charge_voltage(Cells::Three, charge_mv).await?;
    }
    charger.set_charging(false).await?;
    // The charger's own default is 2 A for one and two cells, too much for a small pack.
    charger.set_charge_current(charge_ma).await?;
    charger
        .set_charge_timer(match pack {
            // A big pack on a weak source takes a day, and its gauge watches over it.
            Pack::Apple { .. } => ChargeTimer::Hours24,
            Pack::Own(_) => ChargeTimer::Hours12,
        })
        .await?;
    charger.set_watchdog(watchdog).await?;
    charger.disable_auto_detection().await?;
    charger.set_input_voltage_limit(FIVE_VOLT_LIMIT_MV).await?;
    charger.set_input_current_limit(UNKNOWN_SOURCE_MA).await
}

/// Reads the battery and allows charging if the voltage fits the pack.
///
/// # Errors
/// The outer error is the charger's, the inner one says what is wrong with the pack.
pub async fn check_pack<I: I2c>(
    charger: &mut Bq25792<I>,
    delay: &mut impl DelayNs,
    pack: Pack,
) -> Result<Result<Measurements, PackFault>, Error<I::Error>> {
    let measurements = charger.measure(delay).await?;
    let verdict = pack.check_voltage(measurements.vbat_mv);
    charger.set_charging(verdict.is_ok()).await?;
    Ok(verdict.map(|()| measurements))
}

/// Leaves the charger alone for as long as the deck is off, with charging off.
///
/// Its watchdog must not run: when it expires the charger pulls its interrupt low, and that starts the deck. The next
/// source may be a weaker one, so the input limits go back to the least. Goes on after an error, to get as much done
/// as it can.
///
/// # Errors
/// The first thing the charger did not take.
pub async fn park_charger<I: I2c>(charger: &mut Bq25792<I>) -> Result<(), Error<I::Error>> {
    let charging = charger.set_charging(false).await;
    let voltage = charger.set_input_voltage_limit(FIVE_VOLT_LIMIT_MV).await;
    let current = charger.set_input_current_limit(UNKNOWN_SOURCE_MA).await;
    let watchdog = charger.set_watchdog(Watchdog::Disabled).await;
    charging.and(voltage).and(current).and(watchdog)
}

/// Below this there is no battery, only what leaks onto the pin.
const NO_BATTERY_MV: u16 = 1_000;
/// Half a second after charging starts, a pack still below this is plugged in backwards.
const REVERSED_MV: u16 = 2_200;

/// How far the deck may go with what was found at start-up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum StartUp {
    /// Rails on, charging allowed.
    Battery(Pack),
    /// Rails on from USB, nothing to charge.
    NoBattery(Pack),
    /// Rails stay off.
    Halt(PackFault),
}

impl StartUp {
    /// Decides from the pack and the first battery reading.
    #[must_use]
    pub fn decide(pack: Result<Pack, PackFault>, vbat_mv: u16) -> Self {
        match pack {
            Err(fault) => Self::Halt(fault),
            Ok(pack @ Pack::Own(_)) if vbat_mv < NO_BATTERY_MV => Self::NoBattery(pack),
            Ok(pack) => match pack.check_voltage(vbat_mv) {
                Ok(()) => Self::Battery(pack),
                Err(fault) => Self::Halt(fault),
            },
        }
    }

    /// The pack, unless something is wrong with it.
    #[must_use]
    pub const fn pack(self) -> Option<Pack> {
        match self {
            Self::Battery(pack) | Self::NoBattery(pack) => Some(pack),
            Self::Halt(_) => None,
        }
    }
}

/// Whether an own pack is plugged in backwards.
///
/// Read the battery half a second after CE went low, and raise CE again if this is true: the charger's 100 mA would
/// otherwise hold the reverse-polarity transistor half on.
#[must_use]
pub const fn is_reversed(pack: Pack, vbat_mv: u16) -> bool {
    matches!(pack, Pack::Own(_)) && vbat_mv < REVERSED_MV
}

/// Watches for an empty battery.
#[derive(Clone, Copy, Debug, Default)]
pub struct Cutoff {
    low_samples: u8,
    tripped: bool,
}

impl Cutoff {
    /// As it was when the deck shut down with an empty battery: only power on the input lets it start.
    #[must_use]
    pub const fn tripped() -> Self {
        Self { low_samples: 0, tripped: true }
    }

    /// Takes one battery reading. Don't take one during a haptic click.
    ///
    /// `powered` is [`crate::battery::runs_from_input`]: a source too weak for the deck doesn't count.
    ///
    /// Returns true once the deck must shut down. It stays true until the deck runs from the input: an unloaded
    /// cell recovers, and must not start the deck again.
    pub fn sample(&mut self, cells: Cells, vbat_mv: u16, powered: bool) -> bool {
        if powered {
            *self = Self::default();
            return false;
        }
        if vbat_mv < cells.count().saturating_mul(CUTOFF_CELL_MV) {
            self.low_samples = self.low_samples.saturating_add(1);
        } else {
            self.low_samples = 0;
        }
        self.tripped |= self.low_samples >= CUTOFF_SAMPLES;
        self.tripped
    }
}

/// Puts one round of readings into what the deck shows. An Apple pack's `gauge` knows its charge best.
///
/// `hold` is why charging was stopped, if it was: the charger only knows that it is off.
#[must_use]
pub fn battery(
    cells: Cells,
    now: Measurements,
    status: Status,
    gauge: Option<&Readings>,
    hold: Option<Hold>,
) -> Battery {
    let percent = gauge.map_or_else(|| estimate_percent(cells, now.vbat_mv), |gauge| gauge.percent);
    let charge = match (status.vbus_present, status.charge) {
        (false, _) => Charge::Discharging,
        (true, _) if hold.is_some_and(Hold::is_trouble) => Charge::Fault,
        (true, _) if hold == Some(Hold::PackAsks) && percent >= FULL_PERCENT => Charge::Full,
        (true, ChargeState::Charging) => Charge::Charging,
        (true, ChargeState::Finishing) => Charge::NearlyFull,
        (true, ChargeState::Done) => Charge::Full,
        (true, ChargeState::Idle | ChargeState::Reserved) => Charge::Paused,
    };
    let round_mv = |mv: u16| (mv.saturating_add(50) / 100).saturating_mul(100);
    Battery {
        percent: Some(percent),
        charge,
        voltage_mv: round_mv(now.vbat_mv),
        current_ma: (now.ibat_ma / 50).saturating_mul(50),
        input_mv: if status.vbus_present { round_mv(now.vbus_mv) } else { 0 },
        minutes: gauge.and_then(|gauge| match charge {
            Charge::Discharging => gauge.minutes_to_empty,
            Charge::Charging | Charge::NearlyFull => gauge.minutes_to_full,
            Charge::Full | Charge::Paused | Charge::Fault => None,
        }),
    }
}

/// From here on, a pack that asks for no more charge is full.
const FULL_PERCENT: u8 = 95;

/// Cell voltage and charge left, at a light load: generic lithium-polymer figures, empty at the cut-off.
const CHARGE: [(u16, u16); 9] = [
    (CUTOFF_CELL_MV, 0),
    (3_600, 10),
    (3_700, 25),
    (3_750, 40),
    (3_800, 52),
    (3_900, 68),
    (4_000, 80),
    (4_100, 92),
    (4_180, 100),
];

/// Estimates the charge left, in percent, of a pack without a gauge. It reads high while charging.
#[must_use]
pub fn estimate_percent(cells: Cells, vbat_mv: u16) -> u8 {
    let cell = vbat_mv.checked_div(cells.count()).unwrap_or(0);
    let mut below = (CUTOFF_CELL_MV, 0);
    for above in CHARGE {
        if cell < above.0 {
            let part = u32::from(cell.saturating_sub(below.0))
                .saturating_mul(u32::from(above.1.saturating_sub(below.1)))
                .checked_div(u32::from(above.0.saturating_sub(below.0)))
                .unwrap_or(0);
            return u8::try_from(part.saturating_add(u32::from(below.1))).unwrap_or(100);
        }
        below = above;
    }
    100
}
