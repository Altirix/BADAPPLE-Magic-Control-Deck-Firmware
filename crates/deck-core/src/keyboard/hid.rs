//! HID reports and their descriptors, the same over USB and radio.

use serde::{Deserialize, Serialize};

use super::{Key, KeySet};

/// The boot-protocol keyboard: a modifier byte, a reserved byte, six keys, and five LEDs back from the host.
pub const KEYBOARD_DESCRIPTOR: &[u8] = &[
    0x05, 0x01, // Usage Page (Generic Desktop)
    0x09, 0x06, // Usage (Keyboard)
    0xA1, 0x01, // Collection (Application)
    0x05, 0x07, //   Usage Page (Keyboard)
    0x19, 0xE0, //   Usage Minimum (Left Control)
    0x29, 0xE7, //   Usage Maximum (Right GUI)
    0x15, 0x00, //   Logical Minimum (0)
    0x25, 0x01, //   Logical Maximum (1)
    0x75, 0x01, //   Report Size (1)
    0x95, 0x08, //   Report Count (8)
    0x81, 0x02, //   Input (Data, Variable, Absolute)
    0x75, 0x08, //   Report Size (8)
    0x95, 0x01, //   Report Count (1)
    0x81, 0x01, //   Input (Constant)
    0x05, 0x08, //   Usage Page (LEDs)
    0x19, 0x01, //   Usage Minimum (Num Lock)
    0x29, 0x05, //   Usage Maximum (Kana)
    0x75, 0x01, //   Report Size (1)
    0x95, 0x05, //   Report Count (5)
    0x91, 0x02, //   Output (Data, Variable, Absolute)
    0x75, 0x03, //   Report Size (3)
    0x95, 0x01, //   Report Count (1)
    0x91, 0x01, //   Output (Constant)
    0x05, 0x07, //   Usage Page (Keyboard)
    0x19, 0x00, //   Usage Minimum (0)
    0x29, 0xDD, //   Usage Maximum (0xDD)
    0x26, 0xDD, 0x00, // Logical Maximum (0xDD)
    0x75, 0x08, //   Report Size (8)
    0x95, 0x06, //   Report Count (6)
    0x81, 0x00, //   Input (Data, Array)
    0xC0, // End Collection
];

/// Report id of [`PointerReport`].
pub const POINTER_ID: u8 = 1;
/// Report id of [`MediaKey`].
pub const MEDIA_ID: u8 = 2;

/// The pointer (report 1) and the media keys (report 2), sharing one interface.
pub const POINTER_AND_MEDIA_DESCRIPTOR: &[u8] = &[
    0x05, 0x01, // Usage Page (Generic Desktop)
    0x09, 0x02, // Usage (Mouse)
    0xA1, 0x01, // Collection (Application)
    0x85, POINTER_ID, // Report ID
    0x09, 0x01, //   Usage (Pointer)
    0xA1, 0x00, //   Collection (Physical)
    0x05, 0x09, //     Usage Page (Button)
    0x19, 0x01, //     Usage Minimum (1)
    0x29, 0x05, //     Usage Maximum (5)
    0x15, 0x00, //     Logical Minimum (0)
    0x25, 0x01, //     Logical Maximum (1)
    0x75, 0x01, //     Report Size (1)
    0x95, 0x05, //     Report Count (5)
    0x81, 0x02, //     Input (Data, Variable, Absolute)
    0x75, 0x03, //     Report Size (3)
    0x95, 0x01, //     Report Count (1)
    0x81, 0x01, //     Input (Constant)
    0x05, 0x01, //     Usage Page (Generic Desktop)
    0x09, 0x30, //     Usage (X)
    0x09, 0x31, //     Usage (Y)
    0x16, 0x01, 0x80, // Logical Minimum (-32767)
    0x26, 0xFF, 0x7F, // Logical Maximum (32767)
    0x75, 0x10, //     Report Size (16)
    0x95, 0x02, //     Report Count (2)
    0x81, 0x06, //     Input (Data, Variable, Relative)
    // Each wheel comes with a switch the computer sets to get movement in parts of a notch.
    0xA1, 0x02, //     Collection (Logical)
    0x09, 0x48, //       Usage (Resolution Multiplier)
    0x15, 0x00, //       Logical Minimum (0)
    0x25, 0x01, //       Logical Maximum (1)
    0x35, 0x01, //       Physical Minimum (1)
    0x45, 0x78, //       Physical Maximum (120)
    0x75, 0x02, //       Report Size (2)
    0x95, 0x01, //       Report Count (1)
    0xB1, 0x02, //       Feature (Data, Variable, Absolute)
    0x09, 0x38, //       Usage (Wheel)
    0x16, 0x01, 0x80, // Logical Minimum (-32767)
    0x26, 0xFF, 0x7F, // Logical Maximum (32767)
    0x35, 0x00, //       Physical Minimum (0)
    0x45, 0x00, //       Physical Maximum (0)
    0x75, 0x10, //       Report Size (16)
    0x81, 0x06, //       Input (Data, Variable, Relative)
    0xC0, //           End Collection
    0xA1, 0x02, //     Collection (Logical)
    0x09, 0x48, //       Usage (Resolution Multiplier)
    0x15, 0x00, //       Logical Minimum (0)
    0x25, 0x01, //       Logical Maximum (1)
    0x35, 0x01, //       Physical Minimum (1)
    0x45, 0x78, //       Physical Maximum (120)
    0x75, 0x02, //       Report Size (2)
    0xB1, 0x02, //       Feature (Data, Variable, Absolute)
    0x75, 0x04, //       Report Size (4)
    0xB1, 0x01, //       Feature (Constant)
    0x05, 0x0C, //       Usage Page (Consumer)
    0x0A, 0x38, 0x02, // Usage (AC Pan)
    0x16, 0x01, 0x80, // Logical Minimum (-32767)
    0x26, 0xFF, 0x7F, // Logical Maximum (32767)
    0x35, 0x00, //       Physical Minimum (0)
    0x45, 0x00, //       Physical Maximum (0)
    0x75, 0x10, //       Report Size (16)
    0x81, 0x06, //       Input (Data, Variable, Relative)
    0xC0, //           End Collection
    0xC0, //   End Collection
    0xC0, // End Collection
    0x05, 0x0C, // Usage Page (Consumer)
    0x09, 0x01, // Usage (Consumer Control)
    0xA1, 0x01, // Collection (Application)
    0x85, MEDIA_ID, // Report ID
    0x15, 0x00, //   Logical Minimum (0)
    0x26, 0xFF, 0x03, // Logical Maximum (0x3FF)
    0x19, 0x00, //   Usage Minimum (0)
    0x2A, 0xFF, 0x03, // Usage Maximum (0x3FF)
    0x75, 0x10, //   Report Size (16)
    0x95, 0x01, //   Report Count (1)
    0x81, 0x00, //   Input (Data, Array)
    0xC0, // End Collection
];

/// Report id of [`KeyboardReport`] over Bluetooth. Over USB the keyboard has an interface of its own, without ids.
pub const KEYBOARD_ID: u8 = 3;

const REPORT_MAP_BYTES: usize = KEYBOARD_DESCRIPTOR.len() + 2 + POINTER_AND_MEDIA_DESCRIPTOR.len();

/// All of it in one descriptor, for Bluetooth: the keyboard as report 3, then the pointer and the media keys.
pub const REPORT_MAP: [u8; REPORT_MAP_BYTES] = report_map();

#[expect(
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    reason = "it only runs in the compiler, which stops at a mistake"
)]
const fn report_map() -> [u8; REPORT_MAP_BYTES] {
    /// The usage page, the usage and the start of the collection: the report id goes after them.
    const HEAD: usize = 6;
    let mut map = [0; REPORT_MAP_BYTES];
    let mut at = 0;
    while at < REPORT_MAP_BYTES {
        map[at] = if at < HEAD {
            KEYBOARD_DESCRIPTOR[at]
        } else if at == HEAD {
            0x85
        } else if at == HEAD + 1 {
            KEYBOARD_ID
        } else if at < KEYBOARD_DESCRIPTOR.len() + 2 {
            KEYBOARD_DESCRIPTOR[at - 2]
        } else {
            POINTER_AND_MEDIA_DESCRIPTOR[at - KEYBOARD_DESCRIPTOR.len() - 2]
        };
        at += 1;
    }
    map
}

/// The keyboard report.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct KeyboardReport {
    /// One bit for each modifier.
    pub modifiers: u8,
    /// Up to six keys.
    pub keys: [u8; 6],
}

impl KeyboardReport {
    /// What HID sends in every slot when more than six keys are held.
    const ROLL_OVER: [u8; 6] = [0x01; 6];

    /// Builds the report for the keys held.
    #[must_use]
    pub fn new(held: &KeySet) -> Self {
        let mut report = Self::default();
        let mut slots = report.keys.iter_mut();
        let mut overflow = false;
        for key in held.iter() {
            if let Some(bit) = key.modifier_bit() {
                report.modifiers |= bit;
            } else if let Some(slot) = slots.next() {
                let Key(code) = key;
                *slot = code;
            } else {
                overflow = true;
            }
        }
        if overflow {
            report.keys = Self::ROLL_OVER;
        }
        report
    }

    /// The bytes on the wire.
    #[must_use]
    pub const fn to_bytes(self) -> [u8; 8] {
        let mut bytes = [self.modifiers, 0, 0, 0, 0, 0, 0, 0];
        if let Some(keys) = bytes.last_chunk_mut() {
            *keys = self.keys;
        }
        bytes
    }

    /// Reads the bytes back.
    #[must_use]
    pub const fn from_bytes([modifiers, _, keys @ ..]: [u8; 8]) -> Self {
        Self { modifiers, keys }
    }
}

/// The pointer report.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct PointerReport {
    /// Bit 0 left, bit 1 right, bit 2 middle, bit 3 back, bit 4 forward.
    pub buttons: u8,
    /// Movement to the right.
    pub x: i16,
    /// Movement down.
    pub y: i16,
    /// Scroll up: 120 to a notch in the deck, whole notches for a computer that has not asked for more.
    pub wheel: i16,
    /// Scroll right, likewise.
    pub pan: i16,
}

impl PointerReport {
    /// Bytes on the wire, report id included.
    pub const LENGTH: usize = 10;

    /// The bytes on the wire, report id first.
    #[must_use]
    pub const fn to_bytes(self) -> [u8; Self::LENGTH] {
        let [x_low, x_high] = self.x.to_le_bytes();
        let [y_low, y_high] = self.y.to_le_bytes();
        let [wheel_low, wheel_high] = self.wheel.to_le_bytes();
        let [pan_low, pan_high] = self.pan.to_le_bytes();
        [POINTER_ID, self.buttons, x_low, x_high, y_low, y_high, wheel_low, wheel_high, pan_low, pan_high]
    }

    /// Reads the bytes back, without the report id.
    #[must_use]
    pub const fn from_bytes(bytes: [u8; Self::LENGTH - 1]) -> Self {
        let [buttons, x_low, x_high, y_low, y_high, wheel_low, wheel_high, pan_low, pan_high] = bytes;
        Self {
            buttons,
            x: i16::from_le_bytes([x_low, x_high]),
            y: i16::from_le_bytes([y_low, y_high]),
            wheel: i16::from_le_bytes([wheel_low, wheel_high]),
            pan: i16::from_le_bytes([pan_low, pan_high]),
        }
    }
}

/// A key of the HID consumer page.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum MediaKey {
    /// Screen brighter.
    BrightnessUp,
    /// Screen darker.
    BrightnessDown,
    /// Next track.
    NextTrack,
    /// Previous track.
    PreviousTrack,
    /// Play or pause.
    PlayPause,
    /// Mute.
    Mute,
    /// Louder.
    VolumeUp,
    /// Quieter.
    VolumeDown,
}

impl MediaKey {
    const ALL: [Self; 8] = [
        Self::BrightnessUp,
        Self::BrightnessDown,
        Self::NextTrack,
        Self::PreviousTrack,
        Self::PlayPause,
        Self::Mute,
        Self::VolumeUp,
        Self::VolumeDown,
    ];

    const fn usage(self) -> u16 {
        match self {
            Self::BrightnessUp => 0x6F,
            Self::BrightnessDown => 0x70,
            Self::NextTrack => 0xB5,
            Self::PreviousTrack => 0xB6,
            Self::PlayPause => 0xCD,
            Self::Mute => 0xE2,
            Self::VolumeUp => 0xE9,
            Self::VolumeDown => 0xEA,
        }
    }

    /// The report for the media key held, or for none.
    #[must_use]
    pub const fn report(held: Option<Self>) -> [u8; 3] {
        let usage = match held {
            Some(key) => key.usage(),
            None => 0,
        };
        let [low, high] = usage.to_le_bytes();
        [MEDIA_ID, low, high]
    }

    /// Reads the key held back, without the report id.
    #[must_use]
    pub fn from_bytes(bytes: [u8; 2]) -> Option<Self> {
        Self::ALL.into_iter().find(|key| key.usage() == u16::from_le_bytes(bytes))
    }
}
