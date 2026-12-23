//! The serial link to the Touch Bar's controller.

use deck_core::{
    deck::Input,
    link::{self, FromTouchBar, PROTOCOL, ToTouchBar},
};
use embassy_futures::select::{Either, Either3, select, select3};
use embassy_nrf::{
    buffered_uarte::BufferedUarte,
    uarte::{self, Baudrate},
};
use embassy_time::{Duration, Instant, Ticker};
use static_cell::StaticCell;

use crate::{
    app::{self, TOUCH_BAR_BRIGHTNESS, TOUCH_BAR_IN_USE, TOUCH_BAR_STATE},
    board::{Irqs, LinkPort},
    update::{FROM_TOUCH_BAR, TO_TOUCH_BAR, TOUCH_BAR_PATIENCE},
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
    // While its controller writes to flash it hears nothing, and says so when it is done.
    let mut deaf_until: Option<Instant> = None;
    let mut ticker = Ticker::every(Duration::from_secs(1));
    loop {
        let is_deaf = deaf_until.is_some();
        let news = async {
            if is_deaf {
                return core::future::pending().await;
            }
            let shown = select3(TOUCH_BAR_BRIGHTNESS.wait(), TOUCH_BAR_STATE.wait(), TOUCH_BAR_IN_USE.wait());
            match select(TO_TOUCH_BAR.receive(), shown).await {
                Either::First((request, due)) => (ToTouchBar::Update(request), due),
                Either::Second(Either3::First(level)) => (ToTouchBar::Brightness(level), false),
                Either::Second(Either3::Second(state)) => (ToTouchBar::State(state), false),
                Either::Second(Either3::Third(())) => (ToTouchBar::InUse, false),
            }
        };
        let (message, due) = match select3(link.receive(), news, ticker.next()).await {
            Either3::First(Ok(message)) => {
                connected |= matches!(message, FromTouchBar::Hello { .. });
                if matches!(message, FromTouchBar::Hello { .. } | FromTouchBar::Update(_)) {
                    deaf_until = None;
                }
                receive(message);
                continue;
            }
            Either3::First(Err(error)) => {
                defmt::warn!("Touch Bar link, receiving: {}", error);
                continue;
            }
            Either3::Second(news) => news,
            Either3::Third(()) => {
                if deaf_until.is_some_and(|until| Instant::now() >= until) {
                    deaf_until = None;
                }
                if connected || deaf_until.is_some() {
                    continue;
                }
                (ToTouchBar::Hello { protocol: PROTOCOL }, false)
            }
        };
        if due {
            deaf_until = Some(Instant::now().saturating_add(TOUCH_BAR_PATIENCE));
        }
        if let Err(error) = link.send(message).await {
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
        FromTouchBar::Update(answer) => FROM_TOUCH_BAR.signal(answer),
        FromTouchBar::Held(press) => app::handle(Input::TouchBar(press)),
        FromTouchBar::Command(command) => app::handle(Input::Command(command)),
        FromTouchBar::Check { check, outcome } => defmt::info!("Touch Bar {}: {}", check, outcome),
        FromTouchBar::SelfTestDone => {}
    }
}
