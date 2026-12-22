//! Tries the radio's range: pings a dongle that runs `dongle-selftest`, once a second. The status LED is on while it
//! answers.
#![no_std]
#![no_main]

use deck_core::selftest::Outcome;
use defmt_rtt as _;
use embassy_executor::Spawner;
use embassy_nrf::{gpio::Level, radio::ieee802154::Radio};
use embassy_time::Timer;
use fw_core::board::{Board, Irqs};
use fw_nrf::{Supply, radio};
use panic_probe as _;

#[embassy_executor::main]
async fn main(spawner: Spawner) {
    let _: Spawner = spawner;
    let mut board = Board::new(fw_nrf::start(Supply::External));
    let mut transceiver = Radio::new(board.radio, Irqs);
    loop {
        let (outcome, range) = radio::ping(&mut transceiver).await;
        defmt::info!("{}: {}", outcome, range);
        board.led.set_level(Level::from(outcome == Outcome::Pass));
        Timer::after_secs(1).await;
    }
}
