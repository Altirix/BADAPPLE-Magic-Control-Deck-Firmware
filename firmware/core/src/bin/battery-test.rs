//! Measures what an own pack holds. It is the whole program, so the deck works meanwhile and every limit applies.
//!
//! Charge until the LED blinks slowly, unplug, and leave it until it switches off. The result is kept, and printed at
//! the next start.
#![no_std]
#![no_main]

use deck_core::capacity::CapacityTest;
use defmt_rtt as _;
use embassy_executor::Spawner;
use fw_core::{board::Board, start::start};
use fw_nrf::Supply;
use panic_probe as _;

fw_nrf::bind_radio_and_usb!(Irqs);

#[embassy_executor::main]
async fn main(spawner: Spawner) {
    let board = Board::new(fw_nrf::start(Supply::External));
    defmt::info!("battery test: charging. Plug a charger in if none is");
    if start(spawner, board, Irqs, Some(CapacityTest::new())).await.is_err() {
        defmt::error!("a task was started twice");
    }
}
