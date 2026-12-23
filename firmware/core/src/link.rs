//! The serial link to the Touch Bar's controller.

use deck_core::{
    deck::Input,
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
    app::{self, TOUCH_BAR_BRIGHTNESS, TOUCH_BAR_IN_USE, TOUCH_BAR_STATE},
    board::{Irqs, LinkPort},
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
        let news = select3(TOUCH_BAR_BRIGHTNESS.wait(), TOUCH_BAR_STATE.wait(), TOUCH_BAR_IN_USE.wait());
        let answer = match select3(link.receive(), news, ticker.next()).await {
            Either3::First(Ok(message)) => {
                connected |= matches!(message, FromTouchBar::Hello { .. });
                receive(message);
                None
            }
            Either3::First(Err(error)) => {
                defmt::warn!("Touch Bar link, receiving: {}", error);
                None
            }
            Either3::Second(Either3::First(level)) => Some(ToTouchBar::Brightness(level)),
            Either3::Second(Either3::Second(state)) => Some(ToTouchBar::State(state)),
            Either3::Second(Either3::Third(())) => Some(ToTouchBar::InUse),
            Either3::Third(()) => (!connected).then_some(ToTouchBar::Hello { protocol: PROTOCOL }),
        };
        if let Some(message) = answer
            && let Err(error) = link.send(message).await
        {
            defmt::warn!("Touch Bar link, sending: {}", error);
        }
    }
}

/// Acts on a message.
fn receive(message: FromTouchBar) {
    match message {
        FromTouchBar::Hello { protocol: PROTOCOL } => app::handle(Input::TouchBarStarted),
        FromTouchBar::Hello { protocol } => {
            defmt::error!(
                "the Touch Bar speaks protocol {}, this firmware {}: update both",
                protocol,
                PROTOCOL
            );
        }
        FromTouchBar::Held(press) => app::handle(Input::TouchBar(press)),
        FromTouchBar::Command(command) => app::handle(Input::Command(command)),
        FromTouchBar::Check { check, outcome } => defmt::info!("Touch Bar {}: {}", check, outcome),
        FromTouchBar::SelfTestDone => {}
    }
}
