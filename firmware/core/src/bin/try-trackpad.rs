//! Tries the trackpad: prints every finger's place, size and force, the clicks, and what `deck` would make of them.
#![no_std]
#![no_main]

use deck_core::{
    applespi::{Command, Event},
    trackpad::{Engine, Response, haptics::Haptics, settings::Settings},
};
use defmt_rtt as _;
use embassy_executor::Spawner;
use embassy_time::Instant;
use fw_core::{bench, board::Board, trackpad::Trackpad};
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
    let mut engine = Engine::new();
    let mut haptics = Haptics::DEFAULT;
    let mut before = Response::default();
    loop {
        match bench::next_event(&mut trackpad).await {
            Some(Event::Touches(touches)) => {
                defmt::info!("{}", touches);
                let now = Instant::now().as_millis();
                let response = engine.touched(&touches, now, &Settings::DEFAULT, &mut haptics);
                if response != before {
                    defmt::info!("  {}", response);
                    before = response;
                }
            }
            Some(event) => defmt::info!("{}", event),
            None => {}
        }
    }
}
