//! The dongle's program: a keyboard and pointer on USB, fed by the deck over the radio.
//!
//! The LED is on while the deck is there, blinks slowly while the dongle looks for it, and fast while a new deck may
//! come as well.
#![no_std]
#![no_main]

use deck_core::update::{NoRelay, Part, Permission};
use defmt_rtt as _;
use embassy_executor::{SpawnError, Spawner};
use embassy_futures::select::{Either, select};
use embassy_nrf::{gpio::Output, wdt::WatchdogHandle};
use embassy_time::Timer;
use fw_dongle::{
    board::Board,
    deck::{self, STATUS, Status},
};
use fw_nrf::{
    Supply,
    bluetooth::{Role, SharedFlash},
    update::Updates,
    usb,
};
use panic_probe as _;

fw_nrf::bind_radio_and_usb!(Irqs);

#[embassy_executor::main]
async fn main(spawner: Spawner) {
    let board = Board::new(fw_nrf::start(Supply::Internal));
    if start(spawner, board).await.is_err() {
        defmt::error!("a task was started twice");
    }
}

async fn start(spawner: Spawner, board: Board) -> Result<(), SpawnError> {
    let reset = fw_nrf::take_reset_reasons();
    defmt::info!("dongle {}, reset reasons {=u32:b}", env!("CARGO_PKG_VERSION"), reset.0);
    if let Some(watchdog) = fw_nrf::watchdog(board.watchdog) {
        spawner.spawn(feed(watchdog)?);
    }
    spawner.spawn(led(board.led)?);
    match fw_nrf::bluetooth::start(spawner, board.bluetooth, Irqs, Role::Central).await {
        Ok(bluetooth) => {
            spawner.spawn(update(bluetooth.flash)?);
            spawner.spawn(deck::run(bluetooth)?);
        }
        Err(reason) => defmt::error!("no Bluetooth: {}", reason),
    }
    usb::start(spawner, board.usb, Irqs, "Magic Control Deck dongle")
}

/// Keeps the watchdog quiet for as long as the tasks get their turns.
#[embassy_executor::task]
async fn feed(mut watchdog: WatchdogHandle) -> ! {
    loop {
        watchdog.pet();
        Timer::after_secs(1).await;
    }
}

/// Takes updates. Plugging the dongle in is what allows them.
#[embassy_executor::task]
async fn update(flash: &'static SharedFlash) -> ! {
    Updates::new(Part::Dongle, flash, NoRelay, Permission::Given(0)).run(|| None, |_percent| {}).await
}

#[embassy_executor::task]
async fn led(mut led: Output<'static>) -> ! {
    let mut status = Status::Idle;
    loop {
        let blink = async {
            let half_period = match status {
                Status::Idle | Status::Linked => return core::future::pending().await,
                Status::Searching => 1_000,
                Status::Open => 200,
            };
            Timer::after_millis(half_period).await;
        };
        match select(STATUS.wait(), blink).await {
            Either::First(news) => {
                defmt::info!("{}", news);
                status = news;
                if status == Status::Idle { led.set_low() } else { led.set_high() }
            }
            Either::Second(()) => led.toggle(),
        }
    }
}
