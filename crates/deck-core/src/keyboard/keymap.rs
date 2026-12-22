//! What each key does. This is the file to edit to change the layout.

use super::{Key, KeySet, hid::MediaKey};

/// Choices that apply to the whole keyboard.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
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
}

/// What a key turns into.
enum Action {
    Key(Key),
    Media(MediaKey),
}

/// Applies the layout to the keys held.
#[must_use]
pub fn resolve(held: &KeySet, options: Options) -> Output {
    let mut output = Output::default();
    for key in held.iter() {
        match action(key, held.fn_held, options) {
            Action::Key(key) => output.keys.insert(key),
            Action::Media(media) => output.media = Some(media),
        }
    }
    output
}

fn action(key: Key, fn_held: bool, options: Options) -> Action {
    if (Key::F1..=Key::F12).contains(&key) && fn_held != options.media_first {
        return media(key).map_or(Action::Key(key), Action::Media);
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

/// The pictures Apple prints on the function row. F3 to F6 have no plain media key and stay as they are.
const fn media(Key(code): Key) -> Option<MediaKey> {
    match code {
        0x3A => Some(MediaKey::BrightnessDown),
        0x3B => Some(MediaKey::BrightnessUp),
        0x40 => Some(MediaKey::PreviousTrack),
        0x41 => Some(MediaKey::PlayPause),
        0x42 => Some(MediaKey::NextTrack),
        0x43 => Some(MediaKey::Mute),
        0x44 => Some(MediaKey::VolumeDown),
        0x45 => Some(MediaKey::VolumeUp),
        _ => None,
    }
}
