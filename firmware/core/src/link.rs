//! The serial link to the Touch Bar's controller.

use deck_core::{
    keyboard::Key,
    link::{self, FromTouchBar, PROTOCOL, ToTouchBar},
};
use embassy_futures::select::{Either3, select3};
use embassy_nrf::{
    buffered_uarte::BufferedUarte,
    uarte::{self, Baudrate},
};
use embassy_time::{Duration, Ticker};
use static_cell::StaticCell;

use crate::{
    board::{Irqs, LinkPort},
    input, settings,
};

const _: () = assert!(link::BAUD == 460_800, "change the setting in `open` as well");

/// The link, open.
pub type Link = link::Link<BufferedUarte<'static>, ToTouchBar, FromTouchBar>;

/// Opens the link. The Touch Bar's supply must be on: an idle line is high.
///
/// # Panics
/// When called twice.
#[must_use]
pub fn open(port: LinkPort) -> Link {
    static RX: StaticCell<[u8; 256]> = StaticCell::new();
    static TX: StaticCell<[u8; 128]> = StaticCell::new();
    let mut config = uarte::Config::default();
    config.baudrate = Baudrate::Baud460800;
    link::Link::new(BufferedUarte::new(
        port.uart,
        port.timer,
        port.ppi.0,
        port.ppi.1,
        port.ppi_group,
        port.rx,
        port.tx,
        Irqs,
        config,
        RX.init([0; 256]),
        TX.init([0; 128]),
    ))
}

/// Keeps the Touch Bar informed and takes its keys.
#[embassy_executor::task]
pub async fn run(port: LinkPort) -> ! {
    let mut link = open(port);
    let mut connected = false;
    let mut ticker = Ticker::every(Duration::from_secs(1));
    loop {
        let answer = match select3(link.receive(), input::FN.wait(), ticker.next()).await {
            Either3::First(Ok(message)) => {
                connected |= matches!(message, FromTouchBar::Hello { .. });
                receive(message)
            }
            Either3::First(Err(error)) => {
                defmt::warn!("Touch Bar link, receiving: {}", error);
                None
            }
            Either3::Second(held) => Some(ToTouchBar::FnHeld(held)),
            Either3::Third(()) => (!connected).then_some(ToTouchBar::Hello { protocol: PROTOCOL }),
        };
        if let Some(message) = answer
            && let Err(error) = link.send(message).await
        {
            defmt::warn!("Touch Bar link, sending: {}", error);
        }
    }
}

/// Acts on a message, and returns the answer if it needs one.
fn receive(message: FromTouchBar) -> Option<ToTouchBar> {
    match message {
        FromTouchBar::Hello { protocol: PROTOCOL } => {
            // It may just have started, with nothing held.
            input::touch_bar(None);
            return Some(ToTouchBar::Brightness(settings::TOUCH_BAR_BRIGHTNESS));
        }
        FromTouchBar::Hello { protocol } => {
            defmt::error!(
                "the Touch Bar speaks protocol {}, this firmware {}: update both",
                protocol,
                PROTOCOL
            );
        }
        FromTouchBar::Key { code, pressed } => input::touch_bar(pressed.then_some(Key(code))),
        FromTouchBar::Check { check, outcome } => defmt::info!("Touch Bar {}: {}", check, outcome),
        FromTouchBar::SelfTestDone => {}
    }
    None
}
