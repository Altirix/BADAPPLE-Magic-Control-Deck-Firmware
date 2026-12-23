//! Tries the lights: the status LED blinks, and the keyboard light fades up and down.
#![no_std]
#![no_main]

use deck_core::{applespi::Command, selftest::Model};
use defmt_rtt as _;
use embassy_executor::Spawner;
use embassy_time::Timer;
use fw_core::{bench, board::Board, keyboard::KeyLight, trackpad::Trackpad};
use fw_nrf::Supply;
use panic_probe as _;

#[embassy_executor::main]
async fn main(spawner: Spawner) {
    let _: Spawner = spawner;
    let mut board = Board::new(fw_nrf::start(Supply::External));
    let bus = bench::share(board.power_bus).await;
    let model = bench::power_up(bus, &mut board.rails).await.map(|(model, _)| model);
    // An A1990's trackpad controller has the light, an A2141 has a pin for it.
    let mut trackpad = None;
    let mut pin = None;
    match model {
        Some(Model::A1990) => trackpad = Some(Trackpad::open(board.trackpad).await),
        Some(Model::A2141) => pin = Some(KeyLight::new(board.key_light)),
        None => {}
    }
    loop {
        for level in [0, 32, 64, 128, 255, 128, 64, 32] {
            board.led.toggle();
            defmt::info!("status LED {}, keyboard light {}", board.led.is_set_high(), level);
            if let Some(trackpad) = &mut trackpad
                && let Err(problem) = trackpad.send(Command::Backlight(level)).await
            {
                defmt::warn!("keyboard light: {}", problem);
            }
            if let Some(light) = &mut pin {
                light.set(level);
            }
            Timer::after_millis(700).await;
        }
    }
}
