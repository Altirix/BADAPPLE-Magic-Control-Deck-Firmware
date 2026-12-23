//! Measures what a battery without a gauge holds: charge it full, run it down with the deck's own load, and add up
//! the current on the way.
//!
//! It only watches. The limits, the cut-off and the charging stay with [`crate::battery`] and [`crate::power`], and
//! the result changes none of them: it is for a person to judge.

use serde::{Deserialize, Serialize};

use crate::{battery::OwnPack, bq25792::ChargeState};

/// Readings further apart than this leave too much to guess.
const LONGEST_GAP_MS: u64 = 30_000;
/// Rounds without any current before the measurement counts as broken: the deck always draws some.
const SILENT_ROUNDS: u8 = 10;
const MS_PER_HOUR: u64 = 3_600_000;

/// What a test found.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct Capacity {
    /// Charge given from full to the deck's cut-off, which leaves a few percent in the battery.
    pub mah: u16,
    /// How long that took.
    pub minutes: u16,
}

impl Capacity {
    /// Careful limits for a used pack without a data sheet: a tenth off the capacity for the error of the
    /// measurement, a quarter of it an hour in, half of it an hour out.
    #[must_use]
    pub const fn suggested_limits(self) -> OwnPack {
        OwnPack {
            capacity_mah: Some(self.mah.saturating_sub(self.mah / 10)),
            max_charge_ma: Some(self.mah / 4),
            max_discharge_ma: Some(self.mah / 2),
        }
    }
}

/// Why a test ended without a result.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum Stop {
    /// An Apple pack: its gauge knows better.
    HasGauge,
    /// A charger was plugged in before the battery was empty.
    PluggedIn,
    /// The charger did not answer for too long.
    Gap,
    /// The charger measures no current out of the battery.
    NoCurrent,
}

/// Where a test stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum Phase {
    /// Waiting for a full battery. The charger may be unplugged and plugged in again meanwhile.
    Charging,
    /// Full: waiting for the charger to be unplugged.
    Full,
    /// Running down, with what it gave so far.
    Emptying(Capacity),
    /// Ended without a result.
    Stopped(Stop),
}

/// One round's readings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Reading {
    /// The time in milliseconds, which never goes back.
    pub now_ms: u64,
    /// Current out of the battery.
    pub draw_ma: u16,
    /// A charger is plugged in.
    pub input_present: bool,
    /// Where the charger is.
    pub charge: ChargeState,
    /// An Apple gauge answers.
    pub has_gauge: bool,
}

#[derive(Clone, Copy, Debug)]
struct Run {
    started_ms: u64,
    last_ms: u64,
    last_ma: u16,
    /// Twice the charge, in milliampere-milliseconds: the sum of two readings times the time between them.
    doubled: u64,
    silent: u8,
}

impl Run {
    fn so_far(&self) -> Capacity {
        let mah = self.doubled / 2 / MS_PER_HOUR;
        let minutes = self.last_ms.saturating_sub(self.started_ms) / 60_000;
        Capacity {
            mah: u16::try_from(mah).unwrap_or(u16::MAX),
            minutes: u16::try_from(minutes).unwrap_or(u16::MAX),
        }
    }
}

#[derive(Clone, Copy, Debug)]
enum State {
    Charging,
    Full,
    Emptying(Run),
    Stopped(Stop),
}

/// A capacity test.
#[derive(Clone, Copy, Debug)]
pub struct CapacityTest {
    state: State,
}

impl Default for CapacityTest {
    fn default() -> Self {
        Self::new()
    }
}

impl CapacityTest {
    /// Starts with a battery at any level.
    #[must_use]
    pub const fn new() -> Self {
        Self { state: State::Charging }
    }

    /// Where the test stands.
    #[must_use]
    pub fn phase(&self) -> Phase {
        match self.state {
            State::Charging => Phase::Charging,
            State::Full => Phase::Full,
            State::Emptying(run) => Phase::Emptying(run.so_far()),
            State::Stopped(why) => Phase::Stopped(why),
        }
    }

    /// Takes one round's readings.
    pub fn update(&mut self, now: Reading) -> Phase {
        self.state = match self.state {
            State::Stopped(why) => State::Stopped(why),
            _ if now.has_gauge => State::Stopped(Stop::HasGauge),
            State::Full if !now.input_present => State::Emptying(Run {
                started_ms: now.now_ms,
                last_ms: now.now_ms,
                last_ma: now.draw_ma,
                doubled: 0,
                silent: 0,
            }),
            State::Charging | State::Full => {
                if now.input_present && now.charge == ChargeState::Done {
                    State::Full
                } else {
                    // Also when it charges again after standing full for long: it is not full then.
                    State::Charging
                }
            }
            State::Emptying(run) => step(run, now),
        };
        self.phase()
    }

    /// The battery reached the cut-off. Gives the result, if the test got that far.
    #[must_use]
    pub fn finish(&self) -> Option<Capacity> {
        match self.state {
            State::Emptying(run) => Some(run.so_far()),
            State::Charging | State::Full | State::Stopped(_) => None,
        }
    }
}

fn step(mut run: Run, now: Reading) -> State {
    if now.input_present {
        return State::Stopped(Stop::PluggedIn);
    }
    let passed = now.now_ms.saturating_sub(run.last_ms);
    if passed > LONGEST_GAP_MS {
        return State::Stopped(Stop::Gap);
    }
    run.silent = if now.draw_ma == 0 { run.silent.saturating_add(1) } else { 0 };
    if run.silent >= SILENT_ROUNDS {
        return State::Stopped(Stop::NoCurrent);
    }
    let sum = u64::from(run.last_ma).saturating_add(u64::from(now.draw_ma));
    run.doubled = run.doubled.saturating_add(sum.saturating_mul(passed));
    run.last_ms = now.now_ms;
    run.last_ma = now.draw_ma;
    State::Emptying(run)
}
