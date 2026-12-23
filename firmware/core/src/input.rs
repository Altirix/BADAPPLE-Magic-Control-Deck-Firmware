//! From keys held to reports for the computer.

use core::cell::RefCell;

use deck_core::keyboard::{Key, KeySet, hid::KeyboardReport, keymap::Output, layers::Layers};
use embassy_sync::{
    blocking_mutex::{Mutex, raw::CriticalSectionRawMutex},
    signal::Signal,
};
use embassy_time::{Instant, Timer};
use fw_nrf::usb;

use crate::settings;

/// Where the keys come from, and what the computer was last told about them.
struct Keys {
    keyboard: KeySet,
    touch_bar: Option<Key>,
    layers: Layers,
    told: Output,
}

static KEYS: Mutex<CriticalSectionRawMutex, RefCell<Keys>> = Mutex::new(RefCell::new(Keys {
    keyboard: KeySet::EMPTY,
    touch_bar: None,
    layers: Layers::new(settings::KEYBOARD),
    told: Output { keys: KeySet::EMPTY, media: None },
}));

/// Whether Fn is held, when it changes. The Touch Bar shows other keys then.
pub static FN: Signal<CriticalSectionRawMutex, bool> = Signal::new();

/// When the keys must be looked at again although none moved, in milliseconds since the start.
static LOOK_AGAIN: Signal<CriticalSectionRawMutex, u64> = Signal::new();

/// Ends what the layers started and no key press ends, such as a tap of caps lock.
#[embassy_executor::task]
pub async fn run() -> ! {
    loop {
        Timer::at(Instant::from_millis(LOOK_AGAIN.wait().await)).await;
        change(|_| {});
    }
}

/// The keys held on the keyboard.
pub fn keyboard(held: KeySet) {
    change(|keys| keys.keyboard = held);
}

/// The key held on the Touch Bar.
pub fn touch_bar(held: Option<Key>) {
    change(|keys| keys.touch_bar = held);
}

fn change(f: impl FnOnce(&mut Keys)) {
    let (fn_before, fn_now, before, now, look_again) = KEYS.lock(|cell| {
        let mut keys = cell.borrow_mut();
        let (fn_before, before) = (keys.keyboard.fn_held, keys.told);
        f(&mut keys);
        let mut held = keys.keyboard;
        if let Some(key) = keys.touch_bar {
            held.insert(key);
        }
        keys.told = keys.layers.update(&held, Instant::now().as_millis());
        (fn_before, held.fn_held, before, keys.told, keys.layers.next_update())
    });
    if let Some(time) = look_again {
        LOOK_AGAIN.signal(time);
    }
    if fn_before != fn_now {
        FN.signal(fn_now);
    }
    if before.keys != now.keys {
        usb::post(|outbox| outbox.keyboard(KeyboardReport::new(&now.keys)));
    }
    if before.media != now.media {
        usb::post(|outbox| outbox.media(now.media));
    }
}
