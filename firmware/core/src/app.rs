//! Carries what happens to the middle of the deck, and what it decides to the tasks that do it.

use core::cell::RefCell;

use deck_core::{
    deck::{Deck, Effect, Host, Input},
    link::{DeckState, ToTouchBar},
    settings::Settings,
    trackpad::haptics::Pulse,
};
use embassy_futures::select::{Either, select};
use embassy_sync::{
    blocking_mutex::{Mutex, raw::ThreadModeRawMutex},
    channel::Channel,
    signal::Signal,
};
use embassy_time::{Instant, Timer};
use fw_nrf::usb::{self, CAPS_LOCK, CONNECTED};

use crate::bluetooth;

static DECK: Mutex<ThreadModeRawMutex, RefCell<Option<Deck>>> = Mutex::new(RefCell::new(None));

/// Taps for the trackpad to play.
pub static TAPS: Channel<ThreadModeRawMutex, Pulse, 4> = Channel::new();
/// The caps-lock light, when it changes.
pub static CAPS_LIGHT: Signal<ThreadModeRawMutex, bool> = Signal::new();
/// The keyboard light, when it changes.
pub static KEY_LIGHT: Signal<ThreadModeRawMutex, u8> = Signal::new();
/// What the Touch Bar shows, when it changes.
pub static TOUCH_BAR_STATE: Signal<ThreadModeRawMutex, DeckState> = Signal::new();
/// The Touch Bar's brightness, when it changes or its controller starts.
pub static TOUCH_BAR_BRIGHTNESS: Signal<ThreadModeRawMutex, u8> = Signal::new();
/// The keyboard or the trackpad is in use, for the Touch Bar.
pub static TOUCH_BAR_IN_USE: Signal<ThreadModeRawMutex, ()> = Signal::new();
/// The settings, when they change.
pub static SAVE: Signal<ThreadModeRawMutex, Settings> = Signal::new();
/// When [`Input::Tick`] is due, when that changes.
static NEXT_TICK: Signal<ThreadModeRawMutex, Option<u64>> = Signal::new();

/// Starts with these settings. What happened before is not seen.
pub fn start(settings: Settings) {
    DECK.lock(|deck| deck.replace(Some(Deck::new(settings))));
}

/// Tells the deck that something happened. Only for tasks, not for interrupts.
pub fn handle(input: Input) {
    if let Input::Battery(battery) = input
        && let Some(percent) = battery.and_then(|battery| battery.percent)
    {
        bluetooth::show_battery(percent);
    }
    DECK.lock(|deck| {
        if let Some(deck) = deck.borrow_mut().as_mut() {
            let before = deck.next_tick();
            deck.handle(Instant::now().as_millis(), input, &mut act);
            if deck.next_tick() != before {
                NEXT_TICK.signal(deck.next_tick());
            }
        }
    });
}

#[expect(clippy::needless_pass_by_value, reason = "the deck gives them away")]
fn act(effect: Effect) {
    match effect {
        Effect::Tell(Host::Usb, report) => usb::post(|outbox| outbox.post(report)),
        Effect::Tell(Host::Dongle, report) => bluetooth::DONGLE.post(|outbox| outbox.post(report)),
        Effect::Tell(Host::Bluetooth, report) => bluetooth::COMPUTER.post(|outbox| outbox.post(report)),
        Effect::Pair(host) => bluetooth::PAIR.signal(host),
        Effect::Passkey(passkey) => bluetooth::PASSKEY.signal(passkey),
        Effect::Tap(pulse) => {
            if TAPS.try_send(pulse).is_err() {
                defmt::debug!("the trackpad is behind with its taps");
            }
        }
        Effect::CapsLight(on) => CAPS_LIGHT.signal(on),
        Effect::KeyLight(level) => KEY_LIGHT.signal(level),
        Effect::TouchBar(ToTouchBar::State(state)) => TOUCH_BAR_STATE.signal(state),
        Effect::TouchBar(ToTouchBar::Brightness(level)) => TOUCH_BAR_BRIGHTNESS.signal(level),
        Effect::TouchBar(ToTouchBar::InUse) => TOUCH_BAR_IN_USE.signal(()),
        // The link's own business.
        Effect::TouchBar(ToTouchBar::Hello { .. } | ToTouchBar::Update(_) | ToTouchBar::SelfTest) => {}
        Effect::Save(settings) => SAVE.signal(settings),
    }
}

/// Comes back when the deck asked for it.
#[embassy_executor::task]
pub async fn clock() -> ! {
    let mut next = None;
    loop {
        let due = async {
            match next {
                Some(at) => Timer::at(Instant::from_millis(at)).await,
                None => core::future::pending().await,
            }
        };
        match select(NEXT_TICK.wait(), due).await {
            Either::First(at) => next = at,
            Either::Second(()) => {
                next = None;
                handle(Input::Tick);
            }
        }
    }
}

/// Passes on what the USB cable has to say.
#[embassy_executor::task]
pub async fn cable() -> ! {
    loop {
        match select(CONNECTED.wait(), CAPS_LOCK.wait()).await {
            Either::First(connected) => handle(Input::Connected(Host::Usb, connected)),
            Either::Second(on) => handle(Input::CapsLock(Host::Usb, on)),
        }
    }
}
