//! What each key does. This is the file to edit to change the layout.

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
}

impl Default for Options {
    fn default() -> Self {
        Self { swap_command_and_option: true, media_first: false }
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
    /// Use this computer whenever it can be reached.
    Use(Host),
    /// Use the best computer that can be reached.
    UseBest,
}

/// What a key turns into.
enum Action {
    Key(Key),
    Media(MediaKey),
    Command(Command),
}

/// Applies the layout to the keys held.
#[must_use]
pub fn resolve(held: &KeySet, options: Options) -> Output {
    let mut output = Output::default();
    for key in held.iter() {
        match action(key, held.fn_held, options) {
            Action::Key(key) => output.keys.insert(key),
            Action::Media(media) => output.media = Some(media),
            Action::Command(command) => output.command = Some(command),
        }
    }
    output
}

fn action(key: Key, fn_held: bool, options: Options) -> Action {
    if (Key::F1..=Key::F12).contains(&key) && fn_held != options.media_first {
        return media(key).unwrap_or(Action::Key(key));
    }
    if fn_held && let Some(command) = command(key) {
        return Action::Command(command);
    }
    let key = if fn_held { with_fn(key) } else { key };
    Action::Key(if options.swap_command_and_option { swapped(key) } else { key })
}

const fn with_fn(key: Key) -> Key {
    match key {
        Key::BACKSPACE => Key::DELETE,
        Key::ENTER => Key::INSERT,
        Key::LEFT => Key::HOME,
        Key::RIGHT => Key::END,
        Key::UP => Key::PAGE_UP,
        Key::DOWN => Key::PAGE_DOWN,
        other => other,
    }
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
