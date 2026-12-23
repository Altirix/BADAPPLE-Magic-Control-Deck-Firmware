//! Tries the touch panel: a white line follows each finger along the bar, and the log prints every contact with the
//! controller's own numbers. The largest ones seen belong in `Glass::of`.
#![no_std]
#![no_main]

use deck_core::{
    panel::{Frame, Shape, WIDTH},
    selftest::Model,
    touch::{Finger, Glass, Phase, Tracker},
};
use defmt_rtt as _;
use embassy_executor::Spawner;
use embassy_rp::i2c::{Async, I2c, Instance};
use embassy_time::{Duration, Timer, with_timeout};
use embedded_hal_async::i2c::I2c as _;
use fw_touchbar::{board, display::Display, touch::Touch};
use panic_probe as _;

const MODEL: Model = Model::A1990;
const BLACK: [u8; 3] = [0; 3];
const WHITE: [u8; 3] = [255; 3];

#[embassy_executor::main]
async fn main(spawner: Spawner) {
    let _: Spawner = spawner;
    let mut board = board::start();
    let shape = Shape::of(MODEL);
    let mut display = Display::start(board.display, shape).await;
    display.update(0..shape.length).await;

    let mut touch = Touch::new(board.touch, MODEL);
    loop {
        match touch.start().await {
            Ok(_) => break,
            Err(error) => defmt::error!("the touch panel did not start: {}", error),
        }
        list_memories(&mut board.panel_bus).await;
        Timer::after_secs(3).await;
    }
    list_memories(&mut board.panel_bus).await;
    defmt::info!("the touch panel is running: slide a finger from end to end");

    let mut tracker = Tracker::new(Glass::of(MODEL), shape);
    // Where the line of each finger is.
    let mut lines = [None::<u16>; 256];
    let (mut least, mut most) = ((i16::MAX, i16::MAX), (i16::MIN, i16::MIN));
    loop {
        let fingers = match touch.wait().await {
            Ok(()) => touch.fingers().await,
            Err(error) => Err(error),
        };
        let fingers = match fingers {
            Ok(Some(fingers)) => fingers,
            Ok(None) => continue,
            Err(error) => {
                defmt::warn!("{}", error);
                continue;
            }
        };
        for &Finger { id, down, x, y } in &fingers {
            least = (least.0.min(x), least.1.min(y));
            most = (most.0.max(x), most.1.max(y));
            defmt::info!("finger {}: down {}, x {}, y {}; seen {} to {}", id, down, x, y, least, most);
        }
        for contact in tracker.report(&fingers) {
            defmt::info!("{}", contact);
            let Some(line) = lines.get_mut(usize::from(contact.id)) else { continue };
            if let Some(old) = line.take() {
                paint(display.frame(), old, BLACK);
                display.update(old..old.saturating_add(4)).await;
            }
            if matches!(contact.phase, Phase::Down | Phase::Move) {
                paint(display.frame(), contact.x, WHITE);
                display.update(contact.x..contact.x.saturating_add(4)).await;
                *line = Some(contact.x);
            }
        }
    }
}

/// Paints a line four pixels wide across the bar.
fn paint(frame: &mut Frame, x: u16, colour: [u8; 3]) {
    for x in x..x.saturating_add(4) {
        for y in 0..WIDTH {
            frame.set(x, y, colour);
        }
    }
}

/// Prints the first bytes of any memory chip on the panels' bus: the touch panel has one, and it may hold the
/// calibration. This only reads. An address would have to be written first, and a chip with shorter addresses than
/// expected would take a part of that for data.
async fn list_memories(bus: &mut I2c<'static, impl Instance, Async>) {
    for address in 0x50..0x58_u8 {
        let mut bytes = [0; 32];
        if with_timeout(Duration::from_millis(20), bus.read(address, &mut bytes)).await == Ok(Ok(())) {
            defmt::info!("memory at {=u8:#x}: {=[u8]:#x}", address, bytes);
        }
    }
}
