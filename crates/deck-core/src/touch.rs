//! The Touch Bar's touch controller, over SPI.
//!
//! This is Apple's "Z2" protocol. Its only public description is Linux's `apple_z2` driver, which runs the Touch
//! Bars of the laptops with Apple's own processors; this is a separate implementation of the same protocol. Apple's
//! system files for the A1990 and the A2141 name the same protocol and the same family of controllers, but nobody
//! has published a test on their bars.
//!
//! The controller keeps no program of its own. After each reset it wants Apple's firmware, which can't be part of
//! this repository: `tools/touch_firmware.py` makes the file, in the format Linux uses. Then it pulls its
//! interrupt line low whenever it has a report.

use embassy_futures::select::{Either, select};
use embedded_hal::digital::{InputPin, OutputPin};
use embedded_hal_async::{delay::DelayNs, digital::Wait, spi::SpiBus};
use heapless::Vec;

use crate::{
    panel::{self, Shape},
    selftest::Model,
};

/// Most fingers read from one report.
pub const MAX_FINGERS: usize = 16;
/// Most fingers followed at a time.
pub const MAX_CONTACTS: usize = 10;

/// How long the controller may take to ask for its firmware, and between its parts. From Linux.
const BOOT_TIMEOUT_MS: u32 = 20;
/// How long the reset line is held.
const RESET_MS: u32 = 10;

const FILE_MAGIC: [u8; 4] = *b"Z2FW";
const FILE_VERSION: u32 = 1;
/// Parts of the firmware file: bytes to send as they are, 16-bit words to send, and the place for the calibration.
const PART_START: u32 = 0;
const PART_WORDS: u32 = 1;
const PART_CALIBRATION: u32 = 2;

/// Writes a block to the controller's memory.
const WRITE_BLOCK: [u8; 2] = [0x01, 0x30];
/// Follows each part.
const ACKNOWLEDGE: [u8; 2] = [0x1A, 0xA1];
const READ_REPORT: u8 = 0xEB;
const REPORT: u8 = 0xE1;
const COMMAND: usize = 16;

/// A report's own header, then where the finger count and the fingers are.
const REPORT_HEADER: usize = 5;
const COUNT: usize = REPORT_HEADER + 16;
const FINGERS: usize = REPORT_HEADER + 24;
const FINGER: usize = 30;
/// The checksum and the rounding to whole words.
const REPORT_END: usize = 7;
const MAX_REPORT: usize = FINGERS + MAX_FINGERS * FINGER + REPORT_END;

/// Why the touch controller can't be used.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum Error<S> {
    /// The SPI bus failed.
    Bus(S),
    /// A pin failed.
    Pin,
    /// The controller did not ask for its firmware after the reset: it is not plugged in, or has no supply.
    NoAnswer,
    /// There is no firmware file in this build.
    NoFirmware,
    /// The firmware file or the calibration is damaged.
    BadFirmware,
    /// A report is damaged, or longer than any report should be.
    BadReport,
}

/// One part of the firmware file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Part<'a> {
    Start(&'a [u8]),
    Words(&'a [u8]),
    Calibration { address: [u8; 4] },
}

/// Takes the header off the firmware file.
fn open(file: &[u8]) -> Option<&[u8]> {
    let (magic, rest) = file.split_first_chunk()?;
    let (version, rest) = rest.split_first_chunk()?;
    (*magic == FILE_MAGIC && u32::from_le_bytes(*version) == FILE_VERSION).then_some(rest)
}

/// Takes the next part off the firmware file. `None` if it is damaged.
fn next_part(file: &[u8]) -> Option<(Part<'_>, &[u8])> {
    let (kind, rest) = file.split_first_chunk()?;
    let (field, rest) = rest.split_first_chunk()?;
    let kind = u32::from_le_bytes(*kind);
    if kind == PART_CALIBRATION {
        return Some((Part::Calibration { address: *field }, rest));
    }
    let length = usize::try_from(u32::from_le_bytes(*field)).ok()?;
    let (data, _) = rest.split_at_checked(length)?;
    // Parts start at whole words. The padding may be missing after the last one.
    let rest = rest.get(length.checked_next_multiple_of(4)?..).unwrap_or_default();
    match kind {
        PART_START => Some((Part::Start(data), rest)),
        PART_WORDS if length.is_multiple_of(2) => Some((Part::Words(data), rest)),
        _ => None,
    }
}

/// Whether a firmware file is whole.
#[must_use]
pub fn is_whole(file: &[u8]) -> bool {
    let Some(mut rest) = open(file) else { return false };
    if rest.is_empty() {
        return false;
    }
    while !rest.is_empty() {
        let Some((_, after)) = next_part(rest) else { return false };
        rest = after;
    }
    true
}

/// One finger as the controller reports it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct Finger {
    /// Stays the same for as long as the finger is down.
    pub id: u8,
    /// Whether the finger is on the glass.
    pub down: bool,
    /// Along the bar, in the controller's units: about a hundredth of a millimetre.
    pub x: i16,
    /// Across the bar, in the same units.
    pub y: i16,
}

/// The fingers of one report.
pub type Fingers = Vec<Finger, MAX_FINGERS>;

fn parse(report: &[u8]) -> Option<Fingers> {
    // A report too short to have a count has no fingers in it.
    let Some(count) = report.get(COUNT).copied() else { return Some(Vec::new()) };
    let mut fingers = Vec::new();
    let mut rest = report.get(FINGERS..).unwrap_or_default();
    for _ in 0..count {
        let (finger, after) = rest.split_first_chunk::<FINGER>()?;
        let [id, state, _, _, x_low, x_high, y_low, y_high, ..] = *finger;
        let finger = Finger {
            id,
            // Started and moved. All other states are ways of leaving.
            down: matches!(state, 3 | 4),
            x: i16::from_le_bytes([x_low, x_high]),
            y: i16::from_le_bytes([y_low, y_high]),
        };
        fingers.push(finger).ok()?;
        rest = after;
    }
    Some(fingers)
}

/// The touch controller: SPI bus in mode 0, chip select, reset, interrupt and a delay.
#[derive(Debug)]
pub struct Controller<S, C, R, I, D> {
    spi: S,
    select_l: C,
    reset_l: R,
    int_l: I,
    delay: D,
    /// Commands are numbered 1, 2, 1, 2.
    second: bool,
    /// The last read found nothing: the line being low then means nothing new.
    idle: bool,
}

impl<S, C, R, I, D> Controller<S, C, R, I, D>
where
    S: SpiBus,
    C: OutputPin,
    R: OutputPin,
    I: InputPin + Wait,
    D: DelayNs,
{
    /// Takes the controller's connections. [`Self::start`] must come next.
    pub const fn new(spi: S, select_l: C, reset_l: R, int_l: I, delay: D) -> Self {
        Self { spi, select_l, reset_l, int_l, delay, second: false, idle: false }
    }

    /// Resets the controller and gives it its firmware. `calibration` may be empty: the controller then runs
    /// without, as it does under Linux when the Mac has none.
    ///
    /// # Errors
    /// When there is no usable firmware, or nobody asks for it. The controller is then left in reset.
    pub async fn start(&mut self, firmware: &[u8], calibration: &[u8]) -> Result<(), Error<S::Error>> {
        let result = self.boot(firmware, calibration).await;
        if result.is_err() {
            self.reset_l.set_low().map_err(|_| Error::Pin)?;
        }
        result
    }

    async fn boot(&mut self, firmware: &[u8], calibration: &[u8]) -> Result<(), Error<S::Error>> {
        self.select_l.set_high().map_err(|_| Error::Pin)?;
        self.reset_l.set_low().map_err(|_| Error::Pin)?;
        self.delay.delay_ms(RESET_MS).await;
        self.reset_l.set_high().map_err(|_| Error::Pin)?;
        if !self.asks().await? {
            return Err(Error::NoAnswer);
        }
        // After the reset, so that a missing file does not hide a missing controller.
        if firmware.is_empty() {
            return Err(Error::NoFirmware);
        }
        if !is_whole(firmware) || !calibration.len().is_multiple_of(4) {
            return Err(Error::BadFirmware);
        }
        let mut rest = open(firmware).ok_or(Error::BadFirmware)?;
        while !rest.is_empty() {
            let (part, after) = next_part(rest).ok_or(Error::BadFirmware)?;
            self.send(part, calibration).await?;
            rest = after;
        }
        self.second = false;
        self.idle = false;
        // The first answer after the start is not a report of fingers.
        self.read().await.map(|_| ())
    }

    /// Waits for the interrupt, but not for long. True if it came.
    async fn asks(&mut self) -> Result<bool, Error<S::Error>> {
        match select(self.int_l.wait_for_low(), self.delay.delay_ms(BOOT_TIMEOUT_MS)).await {
            Either::First(result) => result.map(|()| true).map_err(|_| Error::Pin),
            Either::Second(()) => Ok(false),
        }
    }

    async fn send(&mut self, part: Part<'_>, calibration: &[u8]) -> Result<(), Error<S::Error>> {
        if matches!(part, Part::Calibration { .. }) && calibration.is_empty() {
            return Ok(());
        }
        self.select_l.set_low().map_err(|_| Error::Pin)?;
        let sent = self.send_selected(part, calibration).await;
        self.select_l.set_high().map_err(|_| Error::Pin)?;
        sent.map_err(Error::Bus)?;
        // Linux found that the interrupt comes only sometimes, and that the controller starts all the same: this
        // wait is a pause that may end early.
        match select(self.int_l.wait_for_falling_edge(), self.delay.delay_ms(BOOT_TIMEOUT_MS)).await {
            Either::First(result) => result.map_err(|_| Error::Pin),
            Either::Second(()) => Ok(()),
        }
    }

    async fn send_selected(&mut self, part: Part<'_>, calibration: &[u8]) -> Result<(), S::Error> {
        match part {
            Part::Start(bytes) => self.spi.write(bytes).await?,
            Part::Words(words) => self.write_words(words).await?,
            Part::Calibration { address: [a, b, c, d] } => {
                let words = u16::try_from(calibration.len() / 4).unwrap_or(u16::MAX);
                let [low, high] = words.to_le_bytes();
                let checked = [low, high, a, b, c, d];
                let sum = checked.iter().fold(0_u16, |sum, byte| sum.wrapping_add(u16::from(*byte)));
                self.write_words(&WRITE_BLOCK).await?;
                self.write_words(&checked).await?;
                self.write_words(&sum.to_le_bytes()).await?;
                self.write_words(calibration).await?;
                let sum = calibration.iter().fold(0_u32, |sum, byte| sum.wrapping_add(u32::from(*byte)));
                self.write_words(&sum.to_le_bytes()).await?;
            }
        }
        self.spi.write(&ACKNOWLEDGE).await?;
        self.spi.flush().await
    }

    /// Sends 16-bit words, low byte first in memory and high bit first on the wire: the bytes of each pair change
    /// places.
    async fn write_words(&mut self, words: &[u8]) -> Result<(), S::Error> {
        for part in words.chunks(64) {
            let mut swapped = [0; 64];
            for (to, from) in swapped.as_chunks_mut().0.iter_mut().zip(part.as_chunks().0) {
                let [low, high] = *from;
                *to = [high, low];
            }
            self.spi.write(swapped.get(..part.len()).unwrap_or_default()).await?;
        }
        Ok(())
    }

    /// Waits until the controller has a report. Nothing is lost when this is cancelled.
    ///
    /// # Errors
    /// When the pin fails.
    pub async fn wait(&mut self) -> Result<(), Error<S::Error>> {
        let result = if self.idle {
            self.int_l.wait_for_falling_edge().await
        } else {
            self.int_l.wait_for_low().await
        };
        result.map_err(|_| Error::Pin)
    }

    /// Reads a report. `None` if the controller had none. Must not be cancelled.
    ///
    /// # Errors
    /// When the bus fails or the report makes no sense. The next report can be read all the same.
    pub async fn read(&mut self) -> Result<Option<Fingers>, Error<S::Error>> {
        let counter = if self.second { 2 } else { 1 };
        self.second = !self.second;
        let mut answer = [0; COMMAND];
        let mut command = [0; COMMAND];
        command[0] = READ_REPORT;
        command[1] = counter;
        // The checksum is the sum of the bytes before it.
        [command[14], command[15]] = u16::from(READ_REPORT).wrapping_add(u16::from(counter)).to_le_bytes();
        self.transfer(&mut answer, &command).await?;
        let [kind, low, high, ..] = answer;
        self.idle = kind != REPORT;
        if self.idle {
            return Ok(None);
        }

        // The length counts neither the five bytes before it nor the rounding to whole words.
        let length = usize::from(u16::from_le_bytes([low, high])).saturating_add(8) & !3;
        let mut report = [0; MAX_REPORT];
        let Some(report) = report.get_mut(..length) else {
            // Read it all the same, so that the next answer is not the rest of this one.
            self.skip(length).await?;
            return Err(Error::BadReport);
        };
        self.transfer(report, &[]).await?;
        parse(report).map(Some).ok_or(Error::BadReport)
    }

    /// Reads this many bytes and drops them.
    async fn skip(&mut self, length: usize) -> Result<(), Error<S::Error>> {
        self.select_l.set_low().map_err(|_| Error::Pin)?;
        let mut left = length;
        let mut result = Ok(());
        while left > 0 && result.is_ok() {
            let mut dropped = [0; 64];
            let part = left.min(dropped.len());
            result = self.spi.read(dropped.get_mut(..part).unwrap_or_default()).await;
            left = left.saturating_sub(part);
        }
        let flushed = self.spi.flush().await;
        self.select_l.set_high().map_err(|_| Error::Pin)?;
        result.and(flushed).map_err(Error::Bus)
    }

    /// Sends `write`, then zeros, and reads as many bytes as `read` holds.
    async fn transfer(&mut self, read: &mut [u8], write: &[u8]) -> Result<(), Error<S::Error>> {
        self.select_l.set_low().map_err(|_| Error::Pin)?;
        let result =
            if write.is_empty() { self.spi.read(read).await } else { self.spi.transfer(read, write).await };
        let flushed = self.spi.flush().await;
        self.select_l.set_high().map_err(|_| Error::Pin)?;
        result.and(flushed).map_err(Error::Bus)
    }
}

/// How the glass lies over the display.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct Glass {
    /// The controller's `x` at the far end of the bar.
    pub width: u16,
    /// The controller's `y` at the far edge.
    pub height: u16,
    /// The controller counts `x` from the right end.
    pub flip_x: bool,
    /// The controller counts `y` from the bottom.
    pub flip_y: bool,
}

impl Glass {
    /// The glass of a model.
    ///
    /// The A2141's size is what Linux has for the 13-inch bar of the same pixel count, and the A1990's is that,
    /// stretched to its pixels. `try-touch` prints the largest values seen, to put here.
    #[must_use]
    pub const fn of(model: Model) -> Self {
        let width = match model {
            Model::A1990 => 24_904,
            Model::A2141 => 23_045,
        };
        Self { width, height: 640, flip_x: false, flip_y: false }
    }

    /// The pixel under a finger, on a bar of this shape: `x` from the left end and `y` from the top.
    #[must_use]
    pub fn pixel(self, finger: Finger, shape: Shape) -> (u16, u16) {
        (
            scale(finger.x, self.width, shape.length, self.flip_x),
            scale(finger.y, self.height, panel::WIDTH, self.flip_y),
        )
    }
}

/// Turns a place on the glass into a pixel. Places beyond the edge count as the edge.
fn scale(value: i16, size: u16, pixels: u16, flip: bool) -> u16 {
    let value = u32::from(value.max(0).unsigned_abs());
    let last = pixels.saturating_sub(1);
    let pixel = value.saturating_mul(u32::from(pixels)).checked_div(u32::from(size)).unwrap_or(0);
    let pixel = u16::try_from(pixel).unwrap_or(u16::MAX).min(last);
    if flip { last.saturating_sub(pixel) } else { pixel }
}

/// What a contact did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum Phase {
    /// It came down.
    Down,
    /// It moved to another pixel.
    Move,
    /// It left.
    Up,
    /// It must be forgotten: the controller was restarted while it was down.
    Cancel,
}

/// A contact with the bar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct Contact {
    /// Stays the same from [`Phase::Down`] to [`Phase::Up`] or [`Phase::Cancel`].
    pub id: u8,
    /// What it did.
    pub phase: Phase,
    /// Pixels from the left end of the bar.
    pub x: u16,
    /// Pixels from the top.
    pub y: u16,
}

/// What the contacts of one report did.
pub type Contacts = Vec<Contact, MAX_FINGERS>;

/// Follows the fingers from report to report.
#[derive(Clone, Debug)]
pub struct Tracker {
    glass: Glass,
    shape: Shape,
    /// The contacts that are down, where they were last.
    down: Vec<Contact, MAX_CONTACTS>,
}

impl Tracker {
    /// Starts with no finger down.
    #[must_use]
    pub const fn new(glass: Glass, shape: Shape) -> Self {
        Self { glass, shape, down: Vec::new() }
    }

    /// Takes a report. Fingers beyond [`MAX_CONTACTS`] are ignored until another one leaves.
    pub fn report(&mut self, fingers: &Fingers) -> Contacts {
        // A finger leaves by saying so, as in Linux's driver. A report without any fingers clears them all.
        if fingers.is_empty() {
            return self.release(Phase::Up);
        }
        let mut contacts = Contacts::new();
        for finger in fingers {
            let (x, y) = self.glass.pixel(*finger, self.shape);
            let known = self.down.iter().position(|contact| contact.id == finger.id);
            let phase = match (known, finger.down) {
                (None, false) => continue,
                (None, true) => Phase::Down,
                (Some(_), true) => Phase::Move,
                (Some(_), false) => Phase::Up,
            };
            let contact = Contact { id: finger.id, phase, x, y };
            let new = match known {
                None => self.down.push(contact).is_ok(),
                Some(index) if finger.down => self.down.get_mut(index).is_some_and(|last| {
                    let moved = (last.x, last.y) != (x, y);
                    *last = contact;
                    moved
                }),
                Some(index) => {
                    self.down.swap_remove(index);
                    true
                }
            };
            if new {
                // There is room: a report has no more fingers than this holds.
                contacts.extend([contact]);
            }
        }
        contacts
    }

    /// Forgets every finger. Call it after a restart of the controller and pass the result on.
    pub fn cancel(&mut self) -> Contacts {
        self.release(Phase::Cancel)
    }

    fn release(&mut self, phase: Phase) -> Contacts {
        let released = self.down.iter().map(|contact| Contact { phase, ..*contact }).collect();
        self.down.clear();
        released
    }
}
