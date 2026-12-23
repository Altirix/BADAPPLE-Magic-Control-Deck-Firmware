//! What each key does on each layer. This is the file to edit to change the layout.
//!
//! A layer only names the keys it changes: every other key stays what it is on the base layer. [`super::layers`]
//! decides which layer is on.

use serde::{Deserialize, Serialize};

use super::{Key, KeySet, hid::MediaKey};
use crate::deck::Host;

/// Choices that apply to the whole keyboard.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct Options {
    /// Command works as Alt and Option as the Windows key, so that the keys beside the space bar are where a PC
    /// has them.
    pub swap_command_and_option: bool,
    /// F1 to F12 are media keys, and F-keys with Fn held.
    pub media_first: bool,
    /// Holding caps lock switches to [`Layer::Navigation`], and a short press is caps lock. Without this, caps lock
    /// is a plain key, and the navigation and numbers layers are out of reach.
    pub caps_lock_layer: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self { swap_command_and_option: true, media_first: false, caps_lock_layer: true }
    }
}

/// What the computer is told.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct Output {
    /// The keyboard keys held.
    pub keys: KeySet,
    /// The media key held.
    pub media: Option<MediaKey>,
    /// Something for the deck itself.
    pub command: Option<Command>,
}

/// Something the user asks of the deck itself, with a key or on the Touch Bar.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum Command {
    /// Keyboard light one step up.
    LightUp,
    /// Keyboard light one step down.
    LightDown,
    /// Keyboard light to this level, 0 to 255.
    Light(u8),
    /// Touch Bar brightness to this level, 0 to 255.
    BarBrightness(u8),
    /// Use this computer whenever it can be reached.
    Use(Host),
    /// Use the best computer that can be reached.
    UseBest,
    /// Pair with a new dongle or Bluetooth computer, which takes the place of the old one.
    Pair(Host),
    /// Show this secret screen on the Touch Bar, or leave it if it is on.
    Secret(Secret),
}

/// A screen of the Touch Bar that only a key combination leads to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum Secret {
    /// The film in the Touch Bar's flash.
    BadApple,
}

/// A set of meanings for the keys.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum Layer {
    /// The keys as printed.
    #[default]
    Base,
    /// While Fn is held.
    Fn,
    /// While caps lock is held: arrows under the right hand, F-keys on the number row.
    Navigation,
    /// A number pad under the right hand. Stays on until it is switched off.
    Numbers,
}

/// What a key does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum Action {
    /// Holds a keyboard key.
    Key(Key),
    /// Holds a media key.
    Media(MediaKey),
    /// Asks something of the deck itself.
    Command(Command),
    /// Switches [`Layer::Numbers`] on or off when pressed.
    ToggleNumbers,
}

/// What a key does on a layer.
#[must_use]
pub fn action(layer: Layer, key: Key, options: Options) -> Action {
    let media_row = (layer == Layer::Fn) != options.media_first;
    let here = if (Key::F1..=Key::F12).contains(&key) {
        if media_row { media(key) } else { None }
    } else {
        match layer {
            Layer::Base => None,
            Layer::Fn => command(key).map(Action::Command).or_else(|| with_fn(key).map(Action::Key)),
            Layer::Navigation => navigation(key),
            Layer::Numbers => numbers(key).map(Action::Key),
        }
    };
    here.unwrap_or_else(|| Action::Key(if options.swap_command_and_option { swapped(key) } else { key }))
}

/// Fn and Shift with a letter lead to the secret screens.
#[must_use]
pub const fn secret(key: Key) -> Option<Secret> {
    match key {
        // A.
        Key(0x04) => Some(Secret::BadApple),
        _ => None,
    }
}

const fn with_fn(key: Key) -> Option<Key> {
    Some(match key {
        Key::BACKSPACE => Key::DELETE,
        Key::ENTER => Key::INSERT,
        Key::LEFT => Key::HOME,
        Key::RIGHT => Key::END,
        Key::UP => Key::PAGE_UP,
        Key::DOWN => Key::PAGE_DOWN,
        _ => return None,
    })
}

/// Keys are named by what they type on a US keyboard.
const fn navigation(key: Key) -> Option<Action> {
    Some(Action::Key(match key {
        Key::TAB => return Some(Action::ToggleNumbers),
        // H J K L, and Y U I O above them.
        Key(0x0B) => Key::LEFT,
        Key(0x0D) => Key::DOWN,
        Key(0x0E) => Key::UP,
        Key(0x0F) => Key::RIGHT,
        Key(0x1C) => Key::HOME,
        Key(0x18) => Key::PAGE_DOWN,
        Key(0x0C) => Key::PAGE_UP,
        Key(0x12) => Key::END,
        // 1 to 9 and 0, then - and =, are F1 to F12.
        Key(code @ 0x1E..=0x27) => Key(code.saturating_add(0x3A - 0x1E)),
        Key(0x2D) => Key(0x44),
        Key(0x2E) => Key::F12,
        Key::BACKSPACE => Key::DELETE,
        Key::ENTER => Key::INSERT,
        _ => return None,
    }))
}

/// Digits are those of the number row, which work whatever num lock says. 7, 8 and 9 are already in place above
/// them. The operators are the number pad's.
const fn numbers(key: Key) -> Option<Key> {
    Some(match key {
        // U I O, J K L and M.
        Key(0x18) => Key(0x21),
        Key(0x0C) => Key(0x22),
        Key(0x12) => Key(0x23),
        Key(0x0D) => Key(0x1E),
        Key(0x0E) => Key(0x1F),
        Key(0x0F) => Key(0x20),
        Key(0x10) => Key(0x27),
        // 0 is /, P is *, ; is - and / is +.
        Key(0x27) => Key(0x54),
        Key(0x13) => Key(0x55),
        Key(0x33) => Key(0x56),
        Key(0x38) => Key(0x57),
        _ => return None,
    })
}

const fn swapped(key: Key) -> Key {
    match key {
        Key::LEFT_ALT => Key::LEFT_GUI,
        Key::LEFT_GUI => Key::LEFT_ALT,
        Key::RIGHT_ALT => Key::RIGHT_GUI,
        Key::RIGHT_GUI => Key::RIGHT_ALT,
        other => other,
    }
}

/// Fn with a number picks the computer.
const fn command(Key(code): Key) -> Option<Command> {
    match code {
        0x1E => Some(Command::Use(Host::Usb)),
        0x1F => Some(Command::Use(Host::Dongle)),
        0x20 => Some(Command::Use(Host::Bluetooth)),
        0x27 => Some(Command::UseBest),
        _ => None,
    }
}

/// The pictures Apple prints on the function row. F3 and F4 have no plain media key and stay as they are.
const fn media(Key(code): Key) -> Option<Action> {
    let media = match code {
        0x3A => MediaKey::BrightnessDown,
        0x3B => MediaKey::BrightnessUp,
        0x3E => return Some(Action::Command(Command::LightDown)),
        0x3F => return Some(Action::Command(Command::LightUp)),
        0x40 => MediaKey::PreviousTrack,
        0x41 => MediaKey::PlayPause,
        0x42 => MediaKey::NextTrack,
        0x43 => MediaKey::Mute,
        0x44 => MediaKey::VolumeDown,
        0x45 => MediaKey::VolumeUp,
        _ => return None,
    };
    Some(Action::Media(media))
}
