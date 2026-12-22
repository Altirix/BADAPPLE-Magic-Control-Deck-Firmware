//! Tries the Touch Bar display: every test picture for a few seconds, then the brightness from dark to full, over and
//! over. The log names what should be on the glass.
#![no_std]
#![no_main]

use deck_core::test_card::Card;
use defmt_rtt as _;
use embassy_executor::Spawner;
use embassy_time::{Duration, Timer};
use fw_touchbar::{board, display::Display};
use panic_probe as _;

#[embassy_executor::main]
async fn main(spawner: Spawner) {
    let _: Spawner = spawner;
    let board = board::start();
    let mut display = Display::start(board.display).await;
    let refreshes = display.refreshes(Duration::from_secs(1)).await;
    defmt::info!("the display refreshes {} times a second: 0 means it did not start", refreshes);
    loop {
        for card in Card::ALL {
            defmt::info!("showing {}", card);
            display.show(card).await;
            Timer::after_secs(4).await;
        }
        defmt::info!("showing the brightness from dark to full, on thirds");
        display.show(Card::Thirds).await;
        for level in 0..=u8::MAX {
            display.brightness(level);
            Timer::after_millis(20).await;
        }
    }
}
