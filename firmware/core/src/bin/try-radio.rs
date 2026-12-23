//! Tries the radio's range: pings a dongle that runs `dongle-selftest`, once a second. The status LED is on while it
//! answers.
#![no_std]
#![no_main]

use deck_core::selftest::Outcome;
use defmt_rtt as _;
use embassy_executor::Spawner;
use embassy_nrf::{bind_interrupts, gpio::Level, peripherals, radio::ieee802154::Radio};
use embassy_time::Timer;
use fw_core::board::Board;
use fw_nrf::{Supply, radio};
use panic_probe as _;

bind_interrupts!(
    struct RadioIrqs {
        RADIO => embassy_nrf::radio::InterruptHandler<peripherals::RADIO>;
    }
);

#[embassy_executor::main]
async fn main(spawner: Spawner) {
    let _: Spawner = spawner;
    let mut board = Board::new(fw_nrf::start(Supply::External));
    let mut transceiver = Radio::new(board.radio, RadioIrqs);
    loop {
        let (outcome, range) = radio::ping(&mut transceiver).await;
        defmt::info!("{}: {}", outcome, range);
        board.led.set_level(Level::from(outcome == Outcome::Pass));
        Timer::after_secs(1).await;
    }
}
