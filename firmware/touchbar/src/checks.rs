//! The Touch Bar board's initialisation tests.

use deck_core::{
    link::TouchBarCheck,
    selftest::{Outcome, Reason},
};
use embassy_rp::{
    Peri,
    gpio::{Input, Pin, Pull},
    i2c::{Async, I2c, Instance},
    pac::{self, clocks::vals::Fc0src, pads::vals::VoltageSelect},
};
use embassy_time::{Duration, Timer, with_timeout};
use embedded_hal_async::i2c::I2c as _;

use crate::display::Display;

/// What the tests found, in the order they ran.
pub type Results = [(TouchBarCheck, Outcome); 5];

/// Runs the tests.
pub async fn run(
    panel_bus: &mut I2c<'static, impl Instance, Async>,
    display: &mut Display,
    touch_detect: Peri<'static, impl Pin>,
) -> Results {
    [
        (TouchBarCheck::Clocks, clocks().await),
        (TouchBarCheck::IoVoltage, io_voltage()),
        (TouchBarCheck::PanelBus, scan(panel_bus).await),
        (TouchBarCheck::Display, refresh_rate(display).await),
        (TouchBarCheck::TouchPanel, is_connected(touch_detect).await),
    ]
}

/// The system clock is 150 MHz by the crystal, to within 1 %.
async fn clocks() -> Outcome {
    let clocks = pac::CLOCKS;
    if !pac::XOSC.status().read().stable() {
        return Outcome::Fail(Reason::NoAnswer);
    }
    clocks
        .fc0_ref_khz()
        .write(|reference| reference.set_fc0_ref_khz(embassy_rp::clocks::clk_ref_freq() / 1_000));
    clocks.fc0_interval().write(|interval| interval.set_fc0_interval(10));
    clocks.fc0_src().write(|source| source.set_fc0_src(Fc0src::CLK_SYS));
    Timer::after_millis(5).await;
    let done = clocks.fc0_status().read().done();
    let khz = clocks.fc0_result().read().khz();
    clocks.fc0_src().write(|source| source.set_fc0_src(Fc0src::NULL));
    defmt::info!("system clock {} kHz", khz);
    match khz {
        _ if !done => Outcome::Fail(Reason::Timeout),
        148_500..=151_500 => Outcome::Pass,
        _ => Outcome::Fail(Reason::OutOfRange),
    }
}

/// The I/O bank's thresholds are those for 1.8 V.
fn io_voltage() -> Outcome {
    if pac::PADS_BANK0.voltage_select().read().voltage_select() == VoltageSelect::_1V8 {
        Outcome::Pass
    } else {
        Outcome::Fail(Reason::WrongAnswer)
    }
}

/// Something answers on the I2C bus. What should is not known yet: the addresses go to the log.
async fn scan(bus: &mut I2c<'static, impl Instance, Async>) -> Outcome {
    let mut answered = false;
    for address in 0x08..0x78_u8 {
        match with_timeout(Duration::from_millis(5), bus.read(address, &mut [0])).await {
            Ok(Ok(())) => {
                defmt::info!("panel bus: {=u8:#x} answers", address);
                answered = true;
            }
            Ok(Err(_)) => {}
            Err(_) => return Outcome::Fail(Reason::LineLevel),
        }
    }
    if answered { Outcome::Pass } else { Outcome::Absent }
}

/// The display refreshes 30 to 120 times a second.
async fn refresh_rate(display: &mut Display) -> Outcome {
    let count = display.refreshes(Duration::from_millis(500)).await;
    defmt::info!("display: {} refreshes in half a second", count);
    match count {
        0 => Outcome::Fail(Reason::Timeout),
        15..=60 => Outcome::Pass,
        _ => Outcome::Fail(Reason::OutOfRange),
    }
}

/// Something holds the detect line: it does not follow this chip's own pull resistors. Which level means "plugged
/// in" is not known yet.
async fn is_connected(mut pin: Peri<'static, impl Pin>) -> Outcome {
    // Down first: on early RP2350s a pin that was high stays high against its pull-down (erratum E9).
    let mut levels = [false; 2];
    for (level, pull) in levels.iter_mut().zip([Pull::Down, Pull::Up]) {
        let input = Input::new(pin.reborrow(), pull);
        Timer::after_millis(1).await;
        *level = input.is_high();
    }
    defmt::info!("touch panel detect: {} pulled down, {} pulled up", levels[0], levels[1]);
    if levels == [false, true] { Outcome::Absent } else { Outcome::Pass }
}
