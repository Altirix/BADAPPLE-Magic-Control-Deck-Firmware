//! From keys held to reports for the computer.

use core::cell::Cell;

use deck_core::keyboard::{
    Key, KeySet,
    hid::KeyboardReport,
    keymap::{self, Output},
};
use embassy_sync::{
    blocking_mutex::{Mutex, raw::CriticalSectionRawMutex},
    signal::Signal,
};
use fw_nrf::usb;

use crate::settings;

/// Where the keys come from, and what the computer was last told about them.
#[derive(Clone, Copy)]
struct Keys {
    keyboard: KeySet,
    touch_bar: Option<Key>,
    told: Output,
}

static KEYS: Mutex<CriticalSectionRawMutex, Cell<Keys>> = Mutex::new(Cell::new(Keys {
    keyboard: KeySet::EMPTY,
    touch_bar: None,
    told: Output { keys: KeySet::EMPTY, media: None },
}));

/// Whether Fn is held, when it changes. The Touch Bar shows other keys then.
pub static FN: Signal<CriticalSectionRawMutex, bool> = Signal::new();

/// The keys held on the keyboard.
pub fn keyboard(held: KeySet) {
    change(|keys| keys.keyboard = held);
}

/// The key held on the Touch Bar.
pub fn touch_bar(held: Option<Key>) {
    change(|keys| keys.touch_bar = held);
}

fn change(f: impl FnOnce(&mut Keys)) {
    let (before, now) = KEYS.lock(|cell| {
        let before = cell.get();
        let mut now = before;
        f(&mut now);
        let mut held = now.keyboard;
        if let Some(key) = now.touch_bar {
            held.insert(key);
        }
        now.told = keymap::resolve(&held, settings::KEYBOARD);
        cell.set(now);
        (before, now)
    });
    if before.keyboard.fn_held != now.keyboard.fn_held {
        FN.signal(now.keyboard.fn_held);
    }
    if before.told.keys != now.told.keys {
        usb::post(|outbox| outbox.keyboard(KeyboardReport::new(&now.told.keys)));
    }
    if before.told.media != now.told.media {
        usb::post(|outbox| outbox.media(now.told.media));
    }
}
