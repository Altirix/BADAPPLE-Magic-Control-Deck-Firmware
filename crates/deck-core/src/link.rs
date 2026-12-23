//! The serial link between the nRF52840 and the RP2354A.
//!
//! A frame is a message in `postcard` form and its CRC, COBS-encoded and ended by a zero. After a damaged frame
//! the next zero puts the receiver back in step.

use core::marker::PhantomData;

use crc::{CRC_16_IBM_SDLC, Crc, Table};
use embedded_io_async::{Read, Write};
use heapless::Vec;
use serde::{Deserialize, Serialize, de::DeserializeOwned};

use crate::{
    deck::{Battery, Host, Hosts, Pairing},
    keyboard::{
        Key,
        hid::MediaKey,
        keymap::{Command, Layer, Secret},
    },
    selftest::{Model, Outcome},
    update,
};

/// Raise this with every change to the messages. Two sides that differ say so and don't go on.
pub const PROTOCOL: u8 = 6;
/// The link's speed.
pub const BAUD: u32 = 460_800;
/// Longest encoded frame, with its zero.
pub const MAX_FRAME: usize = 64;

const MAX_PAYLOAD: usize = 48;
const CRC: Crc<u16, Table<1>> = Crc::<u16, Table<1>>::new(&CRC_16_IBM_SDLC);

/// What the Touch Bar can show of the deck.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct DeckState {
    /// Which bar it is. An A1990's needs an Escape key: the keyboard has none.
    pub model: Model,
    /// The keyboard layer that is on.
    pub layer: Layer,
    /// Fn is held.
    pub fn_held: bool,
    /// The function row is media keys now, and not F1 to F12. Either way the bar sends the F-key.
    pub media_row: bool,
    /// The computer's caps lock is on.
    pub caps_lock: bool,
    /// The modifiers held, as in a HID report.
    pub modifiers: u8,
    /// Keyboard light, 0 to 255.
    pub key_light: u8,
    /// The battery, if there is one.
    pub battery: Option<Battery>,
    /// The computer in use.
    pub host: Option<Host>,
    /// The computers that can be reached.
    pub connected: Hosts,
    /// Pairing with a new one, if that is going on.
    pub pairing: Option<Pairing>,
    /// A new program is on its way into the deck: how much of it is there, in percent.
    pub updating: Option<u8>,
    /// The secret screen that is on.
    pub secret: Option<Secret>,
}

/// From the nRF52840 to the RP2354A.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum ToTouchBar {
    /// Asks who is there. The answer is [`FromTouchBar::Hello`].
    Hello {
        /// The sender's [`PROTOCOL`].
        protocol: u8,
    },
    /// Brings the bar a new program. This and [`ToTouchBar::Hello`] must stay where they are and as they are, whatever
    /// the [`PROTOCOL`], or two sides that differ could not be brought together again.
    Update(update::Request),
    /// Sets the display's brightness.
    Brightness(u8),
    /// What the deck is doing, sent with every change.
    State(DeckState),
    /// The keyboard or the trackpad is in use. Sent every 10 s at most, so that the bar knows when to dim.
    InUse,
    /// Asks for the results of the initialisation tests.
    SelfTest,
}

/// From the RP2354A to the nRF52840.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum FromTouchBar {
    /// Sent at start-up and in answer to [`ToTouchBar::Hello`].
    Hello {
        /// The sender's [`PROTOCOL`].
        protocol: u8,
    },
    /// The answer to [`ToTouchBar::Update`]. It must stay where it is, like that one.
    Update(update::Answer),
    /// What is held on the Touch Bar now. A slider sends a press and a release for each step, 20 ms or more apart:
    /// the computer is told of the latest state, and could miss a shorter press.
    Held(Option<Press>),
    /// Something the user asks of the deck itself.
    Command(Command),
    /// One result of the initialisation tests.
    Check {
        /// Which test.
        check: TouchBarCheck,
        /// How it went.
        outcome: Outcome,
    },
    /// No more results follow.
    SelfTestDone,
}

/// Something held on the Touch Bar.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum Press {
    /// A key, which works like one of the keyboard's: Fn and the layout apply.
    Key(Key),
    /// A media key.
    Media(MediaKey),
    /// A shortcut, sent as it is.
    Shortcut {
        /// The modifiers, as in a HID report.
        modifiers: u8,
        /// The key.
        key: Key,
    },
}

/// The Touch Bar controller's initialisation tests.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum TouchBarCheck {
    /// The crystal and the clocks made from it.
    Clocks,
    /// The I/O bank is set for 1.8 V.
    IoVoltage,
    /// The I2C bus shared by the display and the touch panel.
    PanelBus,
    /// The display takes commands: its tearing signal runs.
    Display,
    /// The touch panel is plugged in.
    TouchPanel,
}

/// A message did not fit a frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct TooLong;

/// Encodes a message into a frame, ending zero included.
///
/// # Errors
/// [`TooLong`]. No message of this protocol is: the tests check.
pub fn encode<M: Serialize>(message: &M) -> Result<Vec<u8, MAX_FRAME>, TooLong> {
    let mut payload = [0; MAX_PAYLOAD];
    let length = postcard::to_slice(message, &mut payload).map_err(|_| TooLong)?.len();
    let crc = CRC.checksum(payload.get(..length).ok_or(TooLong)?).to_le_bytes();
    let end = length.checked_add(crc.len()).ok_or(TooLong)?;
    payload.get_mut(length..end).ok_or(TooLong)?.copy_from_slice(&crc);

    let mut frame = Vec::new();
    frame.resize_default(MAX_FRAME).map_err(|_| TooLong)?;
    let encoded = cobs::try_encode(payload.get(..end).ok_or(TooLong)?, &mut frame).map_err(|_| TooLong)?;
    frame.truncate(encoded);
    frame.push(0).map_err(|_| TooLong)?;
    Ok(frame)
}

/// Collects bytes into frames and decodes them.
#[derive(Clone, Debug, Default)]
pub struct Receiver {
    frame: Vec<u8, MAX_FRAME>,
    overrun: bool,
    damaged: u32,
}

impl Receiver {
    /// Starts between two frames.
    #[must_use]
    pub const fn new() -> Self {
        Self { frame: Vec::new(), overrun: false, damaged: 0 }
    }

    /// Takes one byte. Returns the message when the byte ends a good frame.
    pub fn push<M: DeserializeOwned>(&mut self, byte: u8) -> Option<M> {
        if byte != 0 {
            self.overrun |= self.frame.push(byte).is_err();
            return None;
        }
        if self.frame.is_empty() && !self.overrun {
            return None;
        }
        let message = if self.overrun { None } else { decode(&mut self.frame) };
        self.frame.clear();
        self.overrun = false;
        if message.is_none() {
            self.damaged = self.damaged.saturating_add(1);
        }
        message
    }

    /// How many frames were dropped as damaged.
    #[must_use]
    pub const fn damaged(&self) -> u32 {
        self.damaged
    }
}

fn decode<M: DeserializeOwned>(frame: &mut [u8]) -> Option<M> {
    let length = cobs::decode_in_place(frame).ok()?;
    let (payload, crc) = frame.get(..length)?.split_last_chunk::<2>()?;
    if CRC.checksum(payload) != u16::from_le_bytes(*crc) {
        return None;
    }
    match postcard::take_from_bytes(payload) {
        Ok((message, [])) => Some(message),
        _ => None,
    }
}

/// One end of the link, on a buffered serial port: `Out` goes out and `In` comes in.
#[derive(Clone, Debug)]
pub struct Link<P, Out, In> {
    port: P,
    receiver: Receiver,
    messages: PhantomData<(Out, In)>,
}

impl<P: Read + Write, Out: Serialize, In: DeserializeOwned> Link<P, Out, In> {
    /// Takes the serial port, set to [`BAUD`].
    pub const fn new(port: P) -> Self {
        Self { port, receiver: Receiver::new(), messages: PhantomData }
    }

    /// Sends a message.
    ///
    /// # Errors
    /// When the port fails.
    pub async fn send(&mut self, message: Out) -> Result<(), P::Error> {
        match encode(&message) {
            Ok(frame) => self.port.write_all(&frame).await,
            // No message of this protocol is too long.
            Err(TooLong) => Ok(()),
        }
    }

    /// Waits for the next good message. Nothing is lost when this is cancelled, if that is true of the port's
    /// `read`.
    ///
    /// # Errors
    /// When the port fails. The next call goes on after it.
    pub async fn receive(&mut self) -> Result<In, P::Error> {
        loop {
            let mut byte = [0];
            let read = self.port.read(&mut byte).await?;
            for byte in byte.into_iter().take(read) {
                if let Some(message) = self.receiver.push(byte) {
                    return Ok(message);
                }
            }
        }
    }
}
