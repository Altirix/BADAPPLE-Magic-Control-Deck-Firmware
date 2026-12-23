//! Tries the keyboard and the power button: prints every key pressed. The caps-lock light is on while a key is down.
#![no_std]
#![no_main]

use deck_core::{
    applespi::{Command, Event},
    keyboard::matrix::Matrix,
    selftest::Model,
};
use defmt_rtt as _;
use embassy_executor::Spawner;
use embassy_futures::join::join;
use fw_core::{
    bench,
    board::Board,
    i2c::{Device, SharedBus},
    trackpad::Trackpad,
};
use fw_nrf::Supply;
use panic_probe as _;

#[embassy_executor::main]
async fn main(spawner: Spawner) {
    let _: Spawner = spawner;
    let mut board = Board::new(fw_nrf::start(Supply::External));
    let bus = bench::share(board.power_bus).await;
    match bench::power_up(bus, &mut board.rails).await {
        None => {}
        Some((Model::A2141, _)) => {
            join(expanders(bus), bench::print_button(&mut board.button)).await;
        }
        Some((Model::A1990, _)) => {
            let mut trackpad = Trackpad::open(board.trackpad).await;
            join(controller(&mut trackpad), bench::print_button(&mut board.button)).await;
        }
    }
}

async fn expanders(bus: &'static SharedBus) {
    let mut matrix = Matrix::new(Device::new(bus), Device::new(bus));
    if let Err(problem) = matrix.init().await {
        defmt::error!("the keyboard's expanders don't answer: {}", problem);
        return;
    }
    defmt::info!("press every key in turn and note its place");
    bench::print_matrix(&mut matrix).await;
}

async fn controller(trackpad: &mut Trackpad) {
    defmt::info!("press every key in turn: each prints its HID code");
    loop {
        match bench::next_event(trackpad).await {
            Some(Event::Keys(held)) => {
                for key in held.iter() {
                    defmt::info!("key: {=u8:#04x}", key.0);
                }
                defmt::info!("key: fn {}", held.fn_held);
                if let Err(problem) = trackpad.send(Command::CapsLed(!held.is_empty())).await {
                    defmt::warn!("caps-lock light: {}", problem);
                }
            }
            Some(Event::RollOver) => defmt::info!("key: too many at once to tell apart"),
            Some(
                Event::Touches(_)
                | Event::Identity { .. }
                | Event::Actuator(_)
                | Event::NotPlayed
                | Event::Done
                | Event::Partial
                | Event::Other { .. },
            )
            | None => {}
        }
    }
}
