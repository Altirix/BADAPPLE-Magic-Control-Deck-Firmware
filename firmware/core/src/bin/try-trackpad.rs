//! Tries the trackpad: prints every finger's place, size and force, the clicks, and the pointer movement `deck` would
//! make of them.
#![no_std]
#![no_main]

use deck_core::{
    applespi::{Command, Event},
    pointer::Pointer,
};
use defmt_rtt as _;
use embassy_executor::Spawner;
use fw_core::{bench, board::Board, settings, trackpad::Trackpad};
use fw_nrf::Supply;
use panic_probe as _;

#[embassy_executor::main]
async fn main(spawner: Spawner) {
    let _: Spawner = spawner;
    let mut board = Board::new(fw_nrf::start(Supply::External));
    let bus = bench::share(board.power_bus).await;
    if bench::power_up(bus, &mut board.rails).await.is_none() {
        return;
    }
    let mut trackpad = Trackpad::open(board.trackpad).await;
    for command in [Command::Identify, Command::EnableMultitouch] {
        match trackpad.send(command).await {
            Ok(()) => defmt::info!("the trackpad took {}", command),
            Err(problem) => defmt::error!("the trackpad did not take {}: {}", command, problem),
        }
    }
    let mut pointer = Pointer::new(settings::POINTER);
    loop {
        match bench::next_event(&mut trackpad).await {
            Some(Event::Touches(touches)) => {
                defmt::info!("{}", touches);
                if let Some(report) = pointer.update(&touches) {
                    defmt::info!("  {}", report);
                }
            }
            Some(event) => defmt::info!("{}", event),
            None => {}
        }
    }
}
