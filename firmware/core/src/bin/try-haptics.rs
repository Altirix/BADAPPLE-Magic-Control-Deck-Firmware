//! Sets how the clicks feel. Press the pad to feel one, harder for the second one. Slide two fingers up or down for the
//! strength, right or left for the softness, and note the numbers printed.
//!
//! On one or two cells this turns on the 10 V haptic boost, so measure that first, as `docs/bring-up.md` in the
//! hardware repository says.
#![no_std]
#![no_main]

use deck_core::{
    applespi::{Command, Event},
    keyboard::KeySet,
    trackpad::{
        Engine,
        haptics::{Actuator, Haptics},
        settings::Settings,
    },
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
    let Some((_, pack)) = bench::power_up(bus, &mut board.rails).await else { return };
    if pack.needs_haptic_boost() {
        board.rails.haptic_boost_on();
    }
    let mut trackpad = Trackpad::open(board.trackpad).await;
    for command in [Command::EnableMultitouch, Command::FindActuator] {
        send(&mut trackpad, command).await;
    }

    let mut actuator = Actuator::default();
    let mut haptics = Haptics::DEFAULT;
    let mut engine = Engine::new();
    // The engine sets the haptics while Fn is held.
    let mut fn_key = KeySet::EMPTY;
    fn_key.fn_held = true;
    engine.keys(&fn_key, 0);
    defmt::info!("{}", haptics);
    loop {
        let Some(event) = bench::next_event(&mut trackpad).await else { continue };
        for command in actuator.event(&event) {
            send(&mut trackpad, command).await;
        }
        match event {
            Event::Actuator(true) => defmt::info!("found the actuator: press the pad"),
            Event::Actuator(false) => defmt::error!("there is no actuator this program knows"),
            Event::NotPlayed => defmt::warn!("the actuator refused a click"),
            Event::Touches(touches) => {
                let now = Instant::now().as_millis();
                let before = haptics;
                let response = engine.touched(&touches, now, &Settings::DEFAULT, &mut haptics);
                if haptics != before {
                    defmt::info!("{}", haptics);
                }
                let pulse = response.haptic.and_then(|effect| haptics.pulse(effect, false));
                if let Some(command) = pulse.and_then(|pulse| actuator.play(pulse)) {
                    send(&mut trackpad, command).await;
                }
            }
            Event::Keys(_)
            | Event::RollOver
            | Event::Identity { .. }
            | Event::Done
            | Event::Partial
            | Event::Other { .. } => {}
        }
    }
}

async fn send(trackpad: &mut Trackpad, command: Command) {
    if let Err(problem) = trackpad.send(command).await {
        defmt::error!("the trackpad did not take {}: {}", command, problem);
    }
}
