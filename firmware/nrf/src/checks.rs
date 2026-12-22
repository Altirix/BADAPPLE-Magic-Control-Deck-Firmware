//! Initialisation tests of the chip itself.

use deck_core::selftest::{Outcome, Reason};
use embassy_nrf::{
    Peri,
    interrupt::typelevel::{Binding, SAADC},
    pac, peripherals,
    saadc::{self, ChannelConfig, Saadc, VddInput},
};
use embassy_time::{Duration, Instant, Timer, with_timeout};

/// Counts of the 12-bit converter at its full scale, 3.6 V.
const FULL_SCALE: u32 = 4_096;

/// The 32 MHz crystal runs, and the calibrated RC oscillator agrees with it to within 1 %.
///
/// Returns the RC oscillator's error in parts per million, positive when it runs fast.
pub async fn clocks() -> (Outcome, i32) {
    let state = pac::CLOCK.hfclkstat().read();
    if !state.state() || state.src() != pac::clock::vals::HfclkstatSrc::Xtal {
        return (Outcome::Fail(Reason::NoAnswer), 0);
    }
    // The core clock comes from the crystal, the timer from the RC oscillator.
    let mut core = cortex_m::Peripherals::take();
    if let Some(core) = core.as_mut() {
        core.DCB.enable_trace();
        core.DWT.enable_cycle_counter();
    }
    let ticks = Duration::from_millis(250);
    Timer::after_ticks(1).await;
    let (start, cycles) = (Instant::now(), cortex_m::peripheral::DWT::cycle_count());
    // No sleeping here: the cycle counter stops with the core.
    while start.elapsed() < ticks {}
    let elapsed = cortex_m::peripheral::DWT::cycle_count().wrapping_sub(cycles);
    let expected = i64::from(64_000_000_u32 / 4);
    let ppm = expected
        .saturating_sub(i64::from(elapsed))
        .saturating_mul(1_000_000)
        .checked_div(expected)
        .and_then(|ppm| i32::try_from(ppm).ok())
        .unwrap_or(i32::MAX);
    let outcome = if ppm.abs() <= 10_000 { Outcome::Pass } else { Outcome::Fail(Reason::OutOfRange) };
    (outcome, ppm)
}

/// The chip's supply is 3.3 V, to within 5 %. Returns it in millivolts.
pub async fn supply(
    adc: Peri<'_, peripherals::SAADC>,
    irq: impl Binding<SAADC, saadc::InterruptHandler>,
) -> (Outcome, u32) {
    let channel = ChannelConfig::single_ended(VddInput);
    let mut adc = Saadc::new(adc, irq, saadc::Config::default(), [channel]);
    let mut sample = [0];
    let read = async {
        adc.calibrate().await;
        adc.sample(&mut sample).await;
    };
    if with_timeout(Duration::from_millis(100), read).await.is_err() {
        return (Outcome::Fail(Reason::Timeout), 0);
    }
    let [counts] = sample;
    let mv = u32::from(counts.max(0).unsigned_abs()).saturating_mul(3_600) / FULL_SCALE;
    let outcome =
        if (3_135..=3_465).contains(&mv) { Outcome::Pass } else { Outcome::Fail(Reason::OutOfRange) };
    (outcome, mv)
}

/// Both DC/DC converters are off. On these boards they brown the chip out.
#[must_use]
pub fn converters_off() -> Outcome {
    let on = pac::POWER.dcdcen().read().dcdcen() || pac::POWER.dcdcen0().read().dcdcen();
    if on { Outcome::Fail(Reason::WrongAnswer) } else { Outcome::Pass }
}
