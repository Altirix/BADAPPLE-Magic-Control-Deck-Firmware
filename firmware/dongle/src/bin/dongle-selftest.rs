//! The dongle's initialisation tests. Afterwards it answers the core board's radio test, with a blink each time.
#![no_std]
#![no_main]

use deck_core::selftest::{Outcome, Reason, Tally};
use defmt::{error, info};
use defmt_rtt as _;
use embassy_executor::Spawner;
use embassy_nrf::{bind_interrupts, pac, peripherals, radio::ieee802154::Radio};
use fw_dongle::board::{Board, Irqs};
use fw_nrf::{Supply, checks, radio};
use panic_probe as _;

bind_interrupts!(
    struct RadioIrqs {
        RADIO => embassy_nrf::radio::InterruptHandler<peripherals::RADIO>;
    }
);

#[embassy_executor::main]
async fn main(spawner: Spawner) {
    // One test at a time: no other tasks.
    let _: Spawner = spawner;
    let mut board = Board::new(fw_nrf::start(Supply::Internal));
    let mut tally = Tally::default();
    board.led.set_high();
    info!("dongle self-test {}", env!("CARGO_PKG_VERSION"));

    let (outcome, ppm) = checks::clocks().await;
    report(&mut tally, "clocks", outcome);
    info!("  the RC oscillator is {} ppm fast", ppm);
    report(&mut tally, "DC/DC converters off", checks::converters_off());
    let (outcome, mv) = checks::supply(board.adc, Irqs).await;
    report(&mut tally, "3.3 V supply", outcome);
    info!("  {} mV", mv);
    let usb = pac::POWER.usbregstatus().read().vbusdetect();
    report(&mut tally, "USB power", if usb { Outcome::Pass } else { Outcome::Fail(Reason::NoAnswer) });
    info!("{} passed, {} failed", tally.passed, tally.failed);
    if tally.failed == 0 {
        board.led.set_low();
    }

    info!("waiting for the core's radio test");
    let mut transceiver = Radio::new(board.radio, RadioIrqs);
    loop {
        let quality = radio::answer(&mut transceiver).await;
        board.led.toggle();
        info!("answered a ping, link quality {}", quality);
    }
}

fn report(tally: &mut Tally, name: &str, outcome: Outcome) {
    tally.add(outcome);
    if outcome == Outcome::Pass {
        info!("PASS  {}", name);
    } else {
        error!("FAIL  {}: {}", name, outcome);
    }
}
