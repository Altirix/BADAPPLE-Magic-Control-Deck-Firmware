//! The protocol of Apple's trackpad controller, as Linux's `applespi` driver documents it.
//!
//! Everything travels in 256-byte packets with a CRC. A message longer than one packet is split over two. The
//! controller pulls its interrupt line low when it has a packet to read.

use crc::{CRC_16_ARC, Crc, Table};
use embedded_hal::digital::OutputPin;
use embedded_hal_async::{delay::DelayNs, spi::SpiBus};
use heapless::Vec;

use crate::{
    keyboard::{Key, KeySet},
    trackpad::haptics::Pulse,
};

/// Every packet is this long.
pub const PACKET: usize = 256;
/// Most fingers in one report.
pub const MAX_FINGERS: usize = 11;

const HEADER: usize = 8;
const MESSAGE_HEADER: usize = 8;
const CRC_LEN: usize = 2;
const MAX_DATA: usize = PACKET - HEADER - CRC_LEN;
/// Linux allows two packets a message.
const MAX_MESSAGE: usize = 2 * PACKET;
const TOUCH_HEADER: usize = 48;
const FINGER: usize = 30;

const FLAG_READ: u8 = 0x20;
const FLAG_WRITE: u8 = 0x40;
const DEVICE_KEYBOARD: u8 = 0x01;
const DEVICE_TRACKPAD: u8 = 0x02;
/// The magnet that makes the clicks. That it is here, and how it is driven, was found out by the authors of
/// `applespi-haptic` on a 12-inch `MacBook`. Whether an A1990 and an A2141 do the same is still to be tried.
const DEVICE_ACTUATOR: u8 = 0x03;
const DEVICE_INFO: u8 = 0xD0;

/// Asks a device to describe itself.
const KIND_INFO: u16 = 0x1020;
/// Lets the computer make the clicks.
const KIND_ACTUATOR_MODE: u16 = 0x2152;
/// Plays a click.
const KIND_ACTUATOR_PLAY: u16 = 0x5351;
/// The start of the actuator's HID descriptor: its usage page and usage.
const ACTUATOR_USAGE: [u8; 5] = [0x06, 0x00, 0xFF, 0x09, 0x0D];
/// In the same descriptor, the report that plays a click.
const ACTUATOR_REPORT: [u8; 2] = [0x85, 0x53];
/// The shape of a full click, as recorded from macOS. Without it the actuator plays a short tick.
const CLICK_SHAPE: [u8; 15] =
    [0x03, 0x02, 0x22, 0x48, 0x49, 0x01, 0x04, 0x60, 0x17, 0x2D, 0x03, 0x02, 0x18, 0x32, 0x1E];

/// The four bytes the controller answers a good write with.
const WRITE_OK: [u8; 4] = [0xAC, 0x27, 0x68, 0xD5];
/// Pause between chip select and clock. The Mac takes it from its firmware tables, which are not published:
/// a guess to check on the first sample.
const SELECT_DELAY_US: u32 = 100;
/// Pause between writing a command and reading its status, from Linux.
const TURNAROUND_US: u32 = 100;

const CRC: Crc<u16, Table<1>> = Crc::<u16, Table<1>>::new(&CRC_16_ARC);

/// Why a packet was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum ParseError {
    /// Only zeros or only ones: nothing is driving the bus.
    NoDevice,
    /// The packet's CRC is wrong.
    PacketCrc,
    /// The message's CRC is wrong.
    MessageCrc,
    /// A length field does not fit what arrived.
    Length,
    /// The second half of a message without its first half.
    OutOfOrder,
}

/// One finger on the trackpad, in the trackpad's own units.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct Finger {
    /// Position to the right.
    pub x: i16,
    /// Position towards the keyboard.
    pub y: i16,
    /// Length of the contact. Zero when the finger is only near.
    pub size: i16,
    /// Force.
    pub pressure: i16,
}

/// A trackpad report.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct Touches {
    /// Whether the pad is pressed hard enough to click.
    pub clicked: bool,
    /// The fingers touching.
    pub fingers: Vec<Finger, MAX_FINGERS>,
}

/// What the controller sent.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum Event {
    /// The keys held on an A1990's keyboard.
    Keys(KeySet),
    /// More keys held than the controller can tell apart: keep the last state.
    RollOver,
    /// Fingers on the trackpad.
    Touches(Touches),
    /// The answer to [`Command::Identify`].
    Identity {
        /// Trackpad model number.
        model: u8,
        /// Model flags, meaning unknown.
        flags: u8,
    },
    /// The answer to [`Command::FindActuator`]: whether there is one this driver knows.
    Actuator(bool),
    /// The actuator did not play: it needs [`Command::TakeActuator`] first.
    NotPlayed,
    /// The answer to any other command.
    Done,
    /// The first half of a longer message.
    Partial,
    /// A message this driver has no use for.
    Other {
        /// Its type field.
        kind: u16,
    },
}

/// What can be sent to the controller.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum Command {
    /// Ask for the trackpad's model.
    Identify,
    /// Report every finger instead of a plain mouse.
    EnableMultitouch,
    /// Ask whether there is an actuator for the clicks.
    FindActuator,
    /// Make the clicks from here. The actuator forgets this when it restarts.
    TakeActuator,
    /// Play a click.
    Play(Pulse),
    /// Caps-lock LED.
    CapsLed(bool),
    /// Keyboard backlight. The light comes on at 32.
    Backlight(u8),
}

/// Builds the packet for a command. `counter` goes up by one with every command.
#[must_use]
pub fn encode(command: Command, counter: u8) -> [u8; PACKET] {
    let (device, kind, zero, response, body) = match command {
        Command::Identify => (DEVICE_INFO, KIND_INFO, DEVICE_TRACKPAD, Some(0x0200_u16), Vec::new()),
        Command::EnableMultitouch => (DEVICE_TRACKPAD, 0x0252, 0, None, bytes(&[0x02, 0x01])),
        Command::FindActuator => (DEVICE_INFO, KIND_INFO, DEVICE_ACTUATOR, Some(0x0200), Vec::new()),
        Command::TakeActuator => (DEVICE_ACTUATOR, KIND_ACTUATOR_MODE, 0, None, bytes(&[0x21, 0x01])),
        Command::Play(Pulse { strength, softness, full }) => {
            let mut body = bytes(&[0x53, 0x01, strength, softness]);
            if full {
                push(&mut body, &CLICK_SHAPE);
            }
            (DEVICE_ACTUATOR, KIND_ACTUATOR_PLAY, 0, None, body)
        }
        Command::CapsLed(on) => (DEVICE_KEYBOARD, 0x0151, 0, None, bytes(&[0x01, if on { 2 } else { 0 }])),
        Command::Backlight(level) => {
            let [on_low, on_high] = if level > 0 { 0x01F4_u16 } else { 0x0001 }.to_le_bytes();
            (DEVICE_KEYBOARD, 0xB051, 0, None, bytes(&[0xB0, 0x01, level, 0, on_low, on_high]))
        }
    };
    let length = u16::try_from(body.len()).unwrap_or(0);
    let mut message = Vec::<u8, 32>::new();
    push(&mut message, &kind.to_le_bytes());
    push(&mut message, &[zero, counter]);
    push(&mut message, &response.unwrap_or(length).to_le_bytes());
    push(&mut message, &length.to_le_bytes());
    push(&mut message, &body);
    let crc = CRC.checksum(&message);
    push(&mut message, &crc.to_le_bytes());

    let [length_low, length_high] = u16::try_from(message.len()).unwrap_or(0).to_le_bytes();
    let header = [FLAG_WRITE, device, 0, 0, 0, 0, length_low, length_high];
    let mut packet = [0; PACKET];
    for (to, from) in packet.iter_mut().zip(header.iter().chain(&message)) {
        *to = *from;
    }
    let crc = CRC.checksum(packet.get(..PACKET - CRC_LEN).unwrap_or_default()).to_le_bytes();
    if let Some(tail) = packet.last_chunk_mut::<CRC_LEN>() {
        *tail = crc;
    }
    packet
}

/// Every caller's bytes are shorter than the vector: see the sizes in [`encode`].
fn push<const N: usize>(to: &mut Vec<u8, N>, from: &[u8]) {
    let fitted = to.extend_from_slice(from).is_ok();
    debug_assert!(fitted, "command longer than its buffer");
}

fn bytes(from: &[u8]) -> Vec<u8, 20> {
    let mut to = Vec::new();
    push(&mut to, from);
    to
}

/// Puts messages together from packets and decodes them.
#[derive(Clone, Debug, Default)]
pub struct Decoder {
    message: Vec<u8, MAX_MESSAGE>,
}

impl Decoder {
    /// Starts with no message under way.
    #[must_use]
    pub const fn new() -> Self {
        Self { message: Vec::new() }
    }

    /// Takes one packet.
    ///
    /// # Errors
    /// When the packet is damaged. Whatever was under way is dropped.
    pub fn packet(&mut self, packet: &[u8; PACKET]) -> Result<Event, ParseError> {
        let event = self.accept(packet);
        if event != Ok(Event::Partial) {
            self.message.clear();
        }
        event
    }

    fn accept(&mut self, packet: &[u8; PACKET]) -> Result<Event, ParseError> {
        if packet.iter().all(|byte| *byte == 0) || packet.iter().all(|byte| *byte == 0xFF) {
            return Err(ParseError::NoDevice);
        }
        if CRC.checksum(packet) != 0 {
            return Err(ParseError::PacketCrc);
        }
        let (header, data) = packet.split_first_chunk::<HEADER>().ok_or(ParseError::Length)?;
        let [flags, device, offset @ .., rem_low, rem_high, len_low, len_high] = *header;
        let offset = usize::from(u16::from_le_bytes(offset));
        let remaining = u16::from_le_bytes([rem_low, rem_high]);
        let length = usize::from(u16::from_le_bytes([len_low, len_high]));
        if length > MAX_DATA {
            return Err(ParseError::Length);
        }
        if offset == 0 {
            self.message.clear();
        } else if offset != self.message.len() {
            return Err(ParseError::OutOfOrder);
        }
        let data = data.get(..length).ok_or(ParseError::Length)?;
        self.message.extend_from_slice(data).map_err(|_| ParseError::Length)?;
        if remaining > 0 {
            return Ok(Event::Partial);
        }
        decode(flags, device, &self.message)
    }
}

fn decode(flags: u8, device: u8, message: &[u8]) -> Result<Event, ParseError> {
    let (header, rest) = message.split_first_chunk::<MESSAGE_HEADER>().ok_or(ParseError::Length)?;
    if CRC.checksum(message) != 0 {
        return Err(ParseError::MessageCrc);
    }
    let [kind_low, kind_high, status, .., len_low, len_high] = *header;
    let kind = u16::from_le_bytes([kind_low, kind_high]);
    let length = usize::from(u16::from_le_bytes([len_low, len_high]));
    if length.checked_add(CRC_LEN) != Some(rest.len()) {
        return Err(ParseError::Length);
    }
    match (flags, device, kind) {
        (FLAG_READ, DEVICE_KEYBOARD, 0x0110) => keys(rest),
        (FLAG_READ, DEVICE_TRACKPAD, 0x0210) => touches(rest),
        (FLAG_WRITE, DEVICE_INFO, KIND_INFO) if status == DEVICE_ACTUATOR => {
            Ok(Event::Actuator(contains(rest, &ACTUATOR_USAGE) && contains(rest, &ACTUATOR_REPORT)))
        }
        (FLAG_WRITE, DEVICE_ACTUATOR, KIND_ACTUATOR_PLAY) if status == 0x02 => Ok(Event::NotPlayed),
        (FLAG_WRITE, DEVICE_INFO, KIND_INFO) => match rest.get(105..107) {
            Some([flags, model]) => Ok(Event::Identity { model: *model, flags: *flags }),
            _ => Err(ParseError::Length),
        },
        (FLAG_WRITE, ..) => Ok(Event::Done),
        _ => Ok(Event::Other { kind }),
    }
}

fn contains(bytes: &[u8], wanted: &[u8]) -> bool {
    bytes.windows(wanted.len()).any(|window| window == wanted)
}

fn keys(body: &[u8]) -> Result<Event, ParseError> {
    let [_, modifiers, _, pressed @ .., fn_held, _, _] = body else { return Err(ParseError::Length) };
    if pressed.len() != 6 {
        return Err(ParseError::Length);
    }
    if pressed.iter().all(|code| *code == 1) {
        return Ok(Event::RollOver);
    }
    let modifiers = (0..8_u8).filter(|bit| modifiers & (1 << bit) != 0).map(|bit| Key(0xE0 | bit));
    let mut keys: KeySet = pressed.iter().copied().map(Key).chain(modifiers).collect();
    keys.fn_held = *fn_held != 0;
    Ok(Event::Keys(keys))
}

fn touches(body: &[u8]) -> Result<Event, ParseError> {
    let (header, fingers) = body.split_first_chunk::<TOUCH_HEADER>().ok_or(ParseError::Length)?;
    let (Some(clicked), Some(count)) = (header.get(1), header.get(30)) else {
        return Err(ParseError::Length);
    };
    if usize::from(*count).checked_mul(FINGER) != Some(fingers.len()) {
        return Err(ParseError::Length);
    }
    let mut touches = Touches { clicked: *clicked != 0, fingers: Vec::new() };
    for raw in fingers.chunks_exact(FINGER) {
        let field = |index: usize| {
            raw.chunks_exact(2).nth(index).map_or(0, |pair| pair.try_into().map_or(0, i16::from_le_bytes))
        };
        let finger = Finger { x: field(1), y: field(2), size: field(8), pressure: field(12) };
        if finger.size != 0 {
            touches.fingers.push(finger).map_err(|_| ParseError::Length)?;
        }
    }
    Ok(Event::Touches(touches))
}

/// What can go wrong on the way to the controller.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum Error<S> {
    /// The SPI transfer failed.
    Spi(S),
    /// The chip-select pin failed.
    Select,
    /// The controller did not accept a command. These are the bytes it sent.
    Refused([u8; 4]),
    /// The packet read was damaged.
    Parse(ParseError),
}

/// The controller on an SPI bus of its own.
#[derive(Debug)]
pub struct Trackpad<S, C, D> {
    spi: S,
    select: C,
    delay: D,
    decoder: Decoder,
    counter: u8,
}

impl<S: SpiBus, C: OutputPin, D: DelayNs> Trackpad<S, C, D> {
    /// Takes the bus, the chip-select pin (active low) and a delay.
    pub const fn new(spi: S, select: C, delay: D) -> Self {
        Self { spi, select, delay, decoder: Decoder::new(), counter: 0 }
    }

    /// Sends a command. Its answer comes later, like any other packet.
    ///
    /// # Errors
    /// [`Error::Refused`] when the status bytes are not the good ones, which is also what an unplugged trackpad
    /// looks like.
    pub async fn send(&mut self, command: Command) -> Result<(), Error<S::Error>> {
        let packet = encode(command, self.counter);
        self.counter = self.counter.wrapping_add(1);
        let mut status = [0; 4];
        self.select().await?;
        let result = self.exchange(&packet, &mut status).await;
        self.deselect().await?;
        result?;
        if status == WRITE_OK { Ok(()) } else { Err(Error::Refused(status)) }
    }

    /// Reads one packet. Call it when the interrupt line is low.
    ///
    /// # Errors
    /// When the bus fails or the packet is damaged.
    pub async fn receive(&mut self) -> Result<Event, Error<S::Error>> {
        let mut packet = [0; PACKET];
        self.select().await?;
        let result = self.spi.read(&mut packet).await;
        self.deselect().await?;
        result.map_err(Error::Spi)?;
        self.decoder.packet(&packet).map_err(Error::Parse)
    }

    async fn exchange(&mut self, packet: &[u8], status: &mut [u8]) -> Result<(), Error<S::Error>> {
        self.spi.write(packet).await.map_err(Error::Spi)?;
        self.spi.flush().await.map_err(Error::Spi)?;
        self.delay.delay_us(TURNAROUND_US).await;
        self.spi.read(status).await.map_err(Error::Spi)
    }

    async fn select(&mut self) -> Result<(), Error<S::Error>> {
        self.select.set_low().map_err(|_| Error::Select)?;
        self.delay.delay_us(SELECT_DELAY_US).await;
        Ok(())
    }

    async fn deselect(&mut self) -> Result<(), Error<S::Error>> {
        self.spi.flush().await.map_err(Error::Spi)?;
        self.select.set_high().map_err(|_| Error::Select)?;
        self.delay.delay_us(TURNAROUND_US).await;
        Ok(())
    }
}
