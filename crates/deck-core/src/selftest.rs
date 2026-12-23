//! The initialisation tests that only need a bus, and how all of them report.
//!
//! Nothing here turns charging on, drives the haptic rail or changes a port's voltage.

use embedded_hal_async::{delay::DelayNs, i2c::I2c};
use serde::{Deserialize, Serialize};

use crate::{
    bq25792::{self, Bq25792, Cells, Measurements},
    gauge::{Gauge, Readings},
    keyboard::matrix::{self, Matrix},
    power::{Pack, PackFault},
};

/// How a test went.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum Outcome {
    /// As it should be.
    Pass,
    /// Wrong.
    Fail(Reason),
    /// The part did not answer, and may not be plugged in or fitted on this build.
    Absent,
    /// Not run, because something it needs is missing.
    Skipped,
}

/// What was wrong.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum Reason {
    /// The part did not answer, and every board has it.
    NoAnswer,
    /// The part answered with something unexpected.
    WrongAnswer,
    /// A value was outside its limits.
    OutOfRange,
    /// The part reports a fault.
    PartFault,
    /// A line was not at its resting level.
    LineLevel,
    /// Nothing happened in time.
    Timeout,
}

/// Counts the outcomes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct Tally {
    /// Tests passed.
    pub passed: u8,
    /// Tests failed.
    pub failed: u8,
    /// Parts absent and tests skipped.
    pub not_run: u8,
}

impl Tally {
    /// Counts one more.
    pub const fn add(&mut self, outcome: Outcome) {
        let count = match outcome {
            Outcome::Pass => &mut self.passed,
            Outcome::Fail(_) => &mut self.failed,
            Outcome::Absent | Outcome::Skipped => &mut self.not_run,
        };
        *count = count.saturating_add(1);
    }
}

/// Which palmrest the boards are in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum Model {
    /// 15-inch: the trackpad's controller scans the keyboard.
    A1990,
    /// 16-inch: two expanders on the input board scan it.
    A2141,
}

/// What answered on the power I2C bus.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
#[expect(clippy::struct_excessive_bools, reason = "one yes or no for each chip, not a state")]
pub struct PowerBus {
    /// The charger. Every board has it.
    pub charger: bool,
    /// The gauge of an Apple pack.
    pub gauge: bool,
    /// The first keyboard expander.
    pub expander_a: bool,
    /// The second keyboard expander.
    pub expander_b: bool,
}

impl PowerBus {
    /// Addresses every device the bus can have, with a read that changes nothing.
    pub async fn scan<I: I2c>(i2c: &mut I) -> Self {
        Self {
            charger: answers(i2c, bq25792::ADDRESS).await,
            gauge: answers(i2c, crate::gauge::ADDRESS).await,
            expander_a: answers(i2c, matrix::EXPANDER_A).await,
            expander_b: answers(i2c, matrix::EXPANDER_B).await,
        }
    }

    /// The model, from the expanders. Without an input board this reads as an A1990.
    ///
    /// # Errors
    /// When only one of the two expanders answers.
    pub const fn model(self) -> Result<Model, Reason> {
        match (self.expander_a, self.expander_b) {
            (true, true) => Ok(Model::A2141),
            (false, false) => Ok(Model::A1990),
            _ => Err(Reason::NoAnswer),
        }
    }
}

/// Whether a device acknowledges its address.
pub async fn answers<I: I2c>(i2c: &mut I, address: u8) -> bool {
    i2c.write_read(address, &[0], &mut [0]).await.is_ok()
}

/// What the charger test found, as far as it got.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct ChargerFindings {
    /// Cell count from the PROG resistor.
    pub cells: Option<Cells>,
    /// The voltages.
    pub measurements: Option<Measurements>,
}

/// Tests the charger: part number, PROG resistor, fault bits and a sane system voltage.
pub async fn check_charger<I: I2c>(i2c: I, delay: &mut impl DelayNs) -> (Outcome, ChargerFindings) {
    let mut findings = ChargerFindings::default();
    let outcome = match charger(&mut Bq25792::new(i2c), delay, &mut findings).await {
        Ok(()) => Outcome::Pass,
        Err(reason) => Outcome::Fail(reason),
    };
    (outcome, findings)
}

async fn charger<I: I2c>(
    charger: &mut Bq25792<I>,
    delay: &mut impl DelayNs,
    findings: &mut ChargerFindings,
) -> Result<(), Reason> {
    charger.part().await.map_err(|error| reason(&error))?;
    let cells = charger.cells().await.map_err(|error| reason(&error))?;
    findings.cells = Some(cells);
    let measurements = charger.measure(delay).await.map_err(|error| reason(&error))?;
    findings.measurements = Some(measurements);
    if charger.status().await.map_err(|error| reason(&error))?.has_fault() {
        return Err(Reason::PartFault);
    }
    let system = cells.count().saturating_mul(2_500)..=cells.count().saturating_mul(4_800);
    if cells == Cells::Four || !system.contains(&measurements.vsys_mv) {
        return Err(Reason::OutOfRange);
    }
    Ok(())
}

const fn reason<E>(error: &bq25792::Error<E>) -> Reason {
    match error {
        bq25792::Error::Bus(_) => Reason::NoAnswer,
        bq25792::Error::WrongPart(_) => Reason::WrongAnswer,
        bq25792::Error::OutOfRange => Reason::OutOfRange,
        bq25792::Error::AdcTimeout => Reason::Timeout,
    }
}

/// Tests the battery against the PROG resistor. No battery is not a failure: first power is without one.
pub async fn check_battery<I: I2c>(i2c: I, found: &ChargerFindings) -> (Outcome, Option<Readings>) {
    let (Some(cells), Some(measurements)) = (found.cells, found.measurements) else {
        return (Outcome::Skipped, None);
    };
    let gauge = Gauge::new(i2c).read().await.ok();
    if gauge.is_none() && measurements.vbat_mv < 1_000 {
        return (Outcome::Absent, None);
    }
    let verdict =
        Pack::identify(cells, gauge.as_ref()).and_then(|pack| pack.check_voltage(measurements.vbat_mv));
    let outcome = match verdict {
        Ok(()) => Outcome::Pass,
        Err(PackFault::WrongProgResistor) => Outcome::Fail(Reason::WrongAnswer),
        Err(PackFault::VoltageOutOfRange) => Outcome::Fail(Reason::OutOfRange),
    };
    (outcome, gauge)
}

/// Tests the keyboard expanders: settings hold, the 1k strap reads low, and no key is stuck.
pub async fn check_matrix<I: I2c>(matrix: &mut Matrix<I>) -> Outcome {
    match expanders(matrix).await {
        Ok(Ok(())) => Outcome::Pass,
        Ok(Err(reason)) => Outcome::Fail(reason),
        Err(_) => Outcome::Absent,
    }
}

async fn expanders<I: I2c>(matrix: &mut Matrix<I>) -> Result<Result<(), Reason>, I::Error> {
    matrix.init().await?;
    if !matrix.verify().await? {
        return Ok(Err(Reason::WrongAnswer));
    }
    if matrix.straps().await?.reference {
        return Ok(Err(Reason::LineLevel));
    }
    let contacts = matrix.scan().await?;
    let released = contacts == matrix::Contacts::OPEN;
    Ok(if released { Ok(()) } else { Err(Reason::LineLevel) })
}
