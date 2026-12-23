//! The control deck's program.
#![no_std]
#![no_main]

use defmt_rtt as _;
use embassy_executor::Spawner;
use fw_core::{board::Board, start::start};
use fw_nrf::Supply;
use panic_probe as _;

fw_nrf::bind_radio_and_usb!(Irqs);

#[embassy_executor::main]
async fn main(spawner: Spawner) {
    let board = Board::new(fw_nrf::start(Supply::External));
    if start(spawner, board, Irqs, None).await.is_err() {
        defmt::error!("a task was started twice");
    }
}
