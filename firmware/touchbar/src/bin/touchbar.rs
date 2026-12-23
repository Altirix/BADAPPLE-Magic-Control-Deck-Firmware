//! The Touch Bar controller's program. It runs its initialisation tests at every start and gives the results to the
//! nRF52840 when asked.
#![no_std]
#![no_main]

use deck_core::{
    link::{FromTouchBar, Link, PROTOCOL, ToTouchBar},
    panel::Shape,
    selftest::Model,
    test_card::Card,
};
use defmt_rtt as _;
use embassy_executor::Spawner;
use embassy_rp::uart::{self, BufferedUart};
use embassy_time::Timer;
use fw_touchbar::{
    board,
    checks::{self, Results},
    display::Display,
};
use panic_probe as _;

type ToCore = Link<BufferedUart, FromTouchBar, ToTouchBar>;

#[embassy_executor::main]
async fn main(spawner: Spawner) {
    // One loop does it all until the bar has a layout. Then the touch panel gets a task of its own.
    let _: Spawner = spawner;
    let mut board = board::start();
    defmt::info!("touch bar {}", env!("CARGO_PKG_VERSION"));

    let mut display = Display::start(board.display, Shape::of(Model::A1990)).await;
    let results = checks::run(&mut board.panel_bus, &mut display, board.touch_detect).await;
    for (check, outcome) in results {
        defmt::info!("{}: {}", check, outcome);
    }
    display.show(Card::Thirds).await;

    let mut link = ToCore::new(board.link);
    let mut result = link.send(FromTouchBar::Hello { protocol: PROTOCOL }).await;
    loop {
        if let Err(error) = result {
            defmt::warn!("link: {}", error);
            Timer::after_millis(10).await;
        }
        result = answer(&mut link, &mut display, &results).await;
    }
}

/// Waits for one message and acts on it.
async fn answer(link: &mut ToCore, display: &mut Display, results: &Results) -> Result<(), uart::Error> {
    match link.receive().await? {
        ToTouchBar::Hello { protocol } => {
            if protocol != PROTOCOL {
                defmt::error!(
                    "the core speaks protocol {}, this firmware {}: update both",
                    protocol,
                    PROTOCOL
                );
            }
            link.send(FromTouchBar::Hello { protocol: PROTOCOL }).await
        }
        ToTouchBar::Brightness(level) => {
            display.brightness(level);
            Ok(())
        }
        // The rest is for the bar's layout, once there is one.
        ToTouchBar::State(state) => {
            let shape = Shape::of(state.model);
            if display.frame().length() != shape.length {
                display.reshape(shape);
                display.show(Card::Thirds).await;
            }
            Ok(())
        }
        ToTouchBar::InUse => Ok(()),
        ToTouchBar::SelfTest => {
            for &(check, outcome) in results {
                link.send(FromTouchBar::Check { check, outcome }).await?;
            }
            link.send(FromTouchBar::SelfTestDone).await
        }
    }
}
