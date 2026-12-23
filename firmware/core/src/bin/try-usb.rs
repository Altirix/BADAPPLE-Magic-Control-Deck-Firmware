//! Tries USB on right port A. A press of the power button moves the computer's pointer around a square. Caps lock,
//! pressed on any keyboard of that computer, switches the status LED. It types nothing.
#![no_std]
#![no_main]

use deck_core::keyboard::hid::PointerReport;
use defmt_rtt as _;
use embassy_executor::Spawner;
use embassy_futures::select::{Either, select};
use embassy_nrf::{bind_interrupts, gpio::Level, peripherals};
use embassy_time::Timer;
use fw_core::board::Board;
use fw_nrf::{
    Supply,
    usb::{self, CAPS_LOCK},
};
use panic_probe as _;

bind_interrupts!(
    struct UsbIrqs {
        USBD => embassy_nrf::usb::InterruptHandler<peripherals::USBD>;
        CLOCK_POWER => embassy_nrf::usb::vbus_detect::InterruptHandler;
    }
);

#[embassy_executor::main]
async fn main(spawner: Spawner) {
    let mut board = Board::new(fw_nrf::start(Supply::External));
    if usb::start(spawner, board.usb, UsbIrqs, "Magic Control Deck test").is_err() {
        defmt::error!("USB was started twice");
        return;
    }
    defmt::info!("press the power button to move the pointer, caps lock to switch the LED");
    loop {
        match select(board.button.wait_for_low(), CAPS_LOCK.wait()).await {
            Either::First(()) => {
                defmt::info!("moving the pointer around a square");
                square().await;
                board.button.wait_for_high().await;
            }
            Either::Second(on) => {
                defmt::info!("caps lock {}", on);
                board.led.set_level(Level::from(on));
            }
        }
    }
}

async fn square() {
    for (x, y) in [(4, 0), (0, 4), (-4, 0), (0, -4)] {
        for _ in 0..50 {
            usb::post(|outbox| outbox.pointer(PointerReport { x, y, ..PointerReport::default() }));
            Timer::after_millis(5).await;
        }
    }
}
