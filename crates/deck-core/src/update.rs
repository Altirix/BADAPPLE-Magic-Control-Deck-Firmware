//! New firmware for the deck's two controllers and for the dongle.
//!
//! `cargo update-deck` sends an image over USB. The nRF52840 keeps its own in a second place in flash; the Touch Bar's
//! goes on over the serial link, and is kept there in the same way. After a restart the bootloader swaps the old
//! and the new one. When the new one doesn't get as far as saying that it works, the next restart swaps them back.
//!
//! The images are not signed. What stands for it is someone at the deck, who has to allow each update, so what is
//! checked here is only that nothing got lost on the way.

use core::future::Future;

use embassy_boot::{FirmwareState, State};
use embedded_storage_async::nor_flash::NorFlash;
use heapless::Vec;
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};

/// Raise this when the meaning of these messages changes.
///
/// The core and the bar must still understand each other when
/// only one of them was updated, or the other could never be: add to the ends of [`Request`] and [`Answer`], and
/// change nothing that is there.
pub const PROTOCOL: u8 = 1;
/// Bytes in one [`Request::Data`].
pub const CHUNK: usize = 40;
/// After this many bytes the sender waits for [`Answer::Ready`]: the flash is written then, and the chip hears nothing.
pub const PAGE: usize = 4_096;

/// Longest message in a USB packet. It is less than the endpoints' 64 bytes, so each packet is a whole message.
pub const MAX_PACKET: usize = 48;
/// The interface the tool looks for: vendor-specific, and with this protocol number.
pub const USB_CLASS: u8 = 0xFF;
/// The other half of it.
pub const USB_PROTOCOL: u8 = 0xDA;
/// How long the bootloader and the nRF52840's programs may go without feeding the watchdog, in ticks of the 32.768 kHz
/// clock: 10 s. They must agree, or the program can't take the watchdog over.
pub const NRF_WATCHDOG_TICKS: u32 = 327_680;
/// How long a new program must run before it counts as working, in ms.
pub const TRIAL_MS: u64 = 10_000;

/// A program that can be replaced.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum Part {
    /// The core board's nRF52840.
    Core,
    /// The Touch Bar's RP2354A.
    TouchBar,
    /// The dongle's nRF52840.
    Dongle,
}

/// Where a chip's flash keeps what, in bytes from its start. The `memory.x` files say the same, and a test compares
/// them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Layout {
    /// What the processor calls the start of the flash.
    pub base: u32,
    /// The bootloader's notes on the swap, one page. The bootloader is in front.
    pub state: u32,
    /// The program that runs.
    pub active: u32,
    /// Room for it.
    pub active_size: u32,
    /// The program to come, with one page more: the swap needs it.
    pub next: u32,
}

/// The nRF52840, on the core board and in the dongle. Its last four pages are for settings and pairings.
pub const NRF52840: Layout =
    Layout { base: 0, state: 0x8000, active: 0x9000, active_size: 0x7_9000, next: 0x8_2000 };
/// The RP2354A.
pub const RP2354A: Layout =
    Layout { base: 0x1000_0000, state: 0x8000, active: 0x9000, active_size: 0x8_0000, next: 0x8_9000 };

impl Layout {
    /// Room for the program to come.
    #[must_use]
    pub const fn next_size(self) -> u32 {
        self.active_size.saturating_add(0x1000)
    }
}

/// A message that fits a USB packet.
fn packet<T: Serialize>(message: &T) -> Option<Vec<u8, MAX_PACKET>> {
    let mut bytes = [0; MAX_PACKET];
    let written = postcard::to_slice(message, &mut bytes).ok()?;
    Vec::from_slice(written).ok()
}

impl Request {
    /// The message as it goes over USB.
    #[must_use]
    pub fn to_packet(&self) -> Option<Vec<u8, MAX_PACKET>> {
        packet(self)
    }

    /// Reads what [`Self::to_packet`] made.
    #[must_use]
    pub fn from_packet(bytes: &[u8]) -> Option<Self> {
        postcard::from_bytes(bytes).ok()
    }
}

impl Answer {
    /// The message as it goes over USB.
    #[must_use]
    pub fn to_packet(self) -> Option<Vec<u8, MAX_PACKET>> {
        packet(&self)
    }

    /// Reads what [`Self::to_packet`] made.
    #[must_use]
    pub fn from_packet(bytes: &[u8]) -> Option<Self> {
        postcard::from_bytes(bytes).ok()
    }
}

impl Part {
    /// The flash of its chip.
    #[must_use]
    pub const fn layout(self) -> Layout {
        match self {
            Self::Core | Self::Dongle => NRF52840,
            Self::TouchBar => RP2354A,
        }
    }
}

/// From the computer, and from the core to the Touch Bar.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum Request {
    /// Asks who is there. The answer is [`Answer::Hello`].
    Hello,
    /// An image comes. The answer is [`Answer::Ready`], or [`Answer::NotAllowed`].
    Start {
        /// What it is for.
        part: Part,
        /// Its length in bytes.
        length: u32,
        /// Its SHA-256.
        hash: [u8; 32],
    },
    /// The next bytes of it.
    Data(Vec<u8, CHUNK>),
    /// Restart into every image that is [`Answer::Stored`].
    Apply,
}

/// The answers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum Answer {
    /// Who is there.
    Hello {
        /// The sender's [`PROTOCOL`].
        protocol: u8,
        /// The program that answers.
        part: Part,
        /// It is back because its successor didn't work.
        went_back: bool,
    },
    /// Someone has to allow it first: at the deck with a short press of the power button, at the dongle by plugging it
    /// in. The sender asks again until then.
    NotAllowed,
    /// Send the next [`PAGE`], or what is left.
    Ready,
    /// The image is whole and in flash.
    Stored,
    /// It restarts now.
    Restarting,
    /// It did not work. Start again.
    Failed(Problem),
}

/// Why an update stopped.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum Problem {
    /// This device has no such part.
    WrongPart,
    /// The image is empty, or longer than its place.
    BadLength,
    /// More bytes came than were announced, or some without a start.
    Unexpected,
    /// What is in flash is not what was sent.
    Damaged,
    /// The flash failed.
    Flash,
    /// The Touch Bar's controller does not answer.
    NoTouchBar,
    /// The program that runs has not proven itself yet. Try again in a few seconds.
    TooEarly,
    /// Nothing was stored.
    NothingStored,
}

/// An image on its way into flash.
#[derive(Clone, Debug)]
pub struct Intake {
    length: u32,
    hash: [u8; 32],
    /// Bytes in flash.
    stored: u32,
    page: Page,
    filled: usize,
}

/// Placed as flash controllers want it.
#[derive(Clone, Debug)]
#[repr(align(4))]
struct Page([u8; PAGE]);

impl Intake {
    /// Starts with an image of this length, for a place of `room` bytes.
    ///
    /// # Errors
    /// [`Problem::BadLength`].
    pub const fn new(length: u32, hash: [u8; 32], room: u32) -> Result<Self, Problem> {
        if length == 0 || length > room {
            return Err(Problem::BadLength);
        }
        Ok(Self { length, hash, stored: 0, page: Page([0xFF; PAGE]), filled: 0 })
    }

    /// How much of it is in flash, in percent.
    #[must_use]
    pub fn percent(&self) -> u8 {
        percent(self.stored, self.length)
    }

    /// Takes the next bytes, and writes them to `flash` when a page is full. Returns the answer to give, if any.
    ///
    /// # Errors
    /// What went wrong. The image is lost then.
    pub async fn take<F: NorFlash>(
        &mut self,
        bytes: &[u8],
        flash: &mut F,
    ) -> Result<Option<Answer>, Problem> {
        let end = self.filled.checked_add(bytes.len()).ok_or(Problem::Unexpected)?;
        self.page.0.get_mut(self.filled..end).ok_or(Problem::Unexpected)?.copy_from_slice(bytes);
        self.filled = end;
        let received = u32::try_from(end).ok().and_then(|filled| self.stored.checked_add(filled));
        let received = received.filter(|received| *received <= self.length).ok_or(Problem::Unexpected)?;
        if end < PAGE && received < self.length {
            return Ok(None);
        }

        let page = u32::try_from(PAGE).map_err(|_| Problem::Flash)?;
        let next = self.stored.checked_add(page).ok_or(Problem::BadLength)?;
        flash.erase(self.stored, next).await.map_err(|_| Problem::Flash)?;
        flash.write(self.stored, &self.page.0).await.map_err(|_| Problem::Flash)?;
        self.stored = received;
        self.filled = 0;
        self.page.0.fill(0xFF);
        if received < self.length {
            return Ok(Some(Answer::Ready));
        }
        self.check(flash).await?;
        Ok(Some(Answer::Stored))
    }

    /// Reads the image back and compares it with what was announced.
    async fn check<F: NorFlash>(&mut self, flash: &mut F) -> Result<(), Problem> {
        let mut hash = Sha256::new();
        let mut left = usize::try_from(self.length).map_err(|_| Problem::BadLength)?;
        for at in (0..self.length).step_by(PAGE) {
            flash.read(at, &mut self.page.0).await.map_err(|_| Problem::Flash)?;
            hash.update(self.page.0.get(..left.min(PAGE)).unwrap_or_default());
            left = left.saturating_sub(PAGE);
        }
        if hash.finalize()[..] == self.hash { Ok(()) } else { Err(Problem::Damaged) }
    }
}

fn percent(part: u32, whole: u32) -> u8 {
    let percent = u64::from(part).saturating_mul(100).checked_div(u64::from(whole));
    percent.and_then(|percent| u8::try_from(percent).ok()).unwrap_or(100)
}

/// Whether someone at the device agreed to an update. Times are in ms.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Permission {
    /// It is not this controller's business: the one that passes the update on has asked.
    Always,
    /// Nobody asked lately, or nobody answered.
    Asked(Option<u64>),
    /// It was given, or last used, at this time.
    Given(u64),
}

impl Permission {
    /// How long a question waits for its answer, and how long the answer lasts without being used.
    pub const LASTS_MS: u64 = 60_000;

    const fn is_recent(then: u64, now: u64) -> bool {
        now.saturating_sub(then) < Self::LASTS_MS
    }

    /// Asks for it. False when it has to be given first.
    pub const fn ask(&mut self, now: u64) -> bool {
        match *self {
            Self::Always => true,
            Self::Given(then) if Self::is_recent(then, now) => {
                *self = Self::Given(now);
                true
            }
            Self::Given(_) | Self::Asked(_) => {
                *self = Self::Asked(Some(now));
                false
            }
        }
    }

    /// Someone at the device agreed, which only counts as an answer.
    pub const fn give(&mut self, now: u64) {
        if let Self::Asked(Some(then)) = *self
            && then <= now
            && Self::is_recent(then, now)
        {
            *self = Self::Given(now);
        }
    }

    /// Keeps it while it is in use.
    const fn used(&mut self, now: u64) {
        if let Self::Given(then) = self {
            *then = now;
        }
    }
}

/// The way to the Touch Bar's controller.
pub trait Relay {
    /// Passes a request on. Waits for the answer when one is `due`, and returns `None` when it doesn't come.
    fn pass(&mut self, request: Request, due: bool) -> impl Future<Output = Option<Answer>>;
}

/// For a device without a Touch Bar.
#[derive(Clone, Copy, Debug)]
pub struct NoRelay;

impl Relay for NoRelay {
    async fn pass(&mut self, _request: Request, _due: bool) -> Option<Answer> {
        None
    }
}

/// An image that is coming.
#[derive(Debug)]
#[expect(clippy::large_enum_variant, reason = "there is one of them, and no heap")]
enum Coming {
    Own(Intake),
    TouchBar { length: u32, sent: u32 },
}

/// Takes updates for one controller. The core's also passes on the Touch Bar's.
#[derive(Debug)]
pub struct Updater<N, S, R> {
    part: Part,
    /// The place of the program to come.
    next: N,
    /// The bootloader's notes.
    state: S,
    relay: R,
    permission: Permission,
    coming: Option<Coming>,
    own_stored: bool,
    touch_bar_stored: bool,
    must_restart: bool,
}

impl<N: NorFlash, S: NorFlash, R: Relay> Updater<N, S, R> {
    /// Nothing is on its way yet.
    pub const fn new(part: Part, next: N, state: S, relay: R, permission: Permission) -> Self {
        Self {
            part,
            next,
            state,
            relay,
            permission,
            coming: None,
            own_stored: false,
            touch_bar_stored: false,
            must_restart: false,
        }
    }

    /// Someone at the device agreed.
    pub const fn allow(&mut self, now: u64) {
        self.permission.give(now);
    }

    /// How much of an image is there, in percent, or that none is on its way.
    #[must_use]
    pub fn percent(&self) -> Option<u8> {
        self.coming.as_ref().map(|coming| match coming {
            Coming::Own(intake) => intake.percent(),
            Coming::TouchBar { length, sent } => percent(*sent, *length),
        })
    }

    /// The new program waits for a restart, which has to follow the answer.
    #[must_use]
    pub const fn must_restart(&self) -> bool {
        self.must_restart
    }

    /// The sender is gone.
    pub const fn give_up(&mut self) {
        self.coming = None;
    }

    /// Notes that this program works. Without that, the next restart brings the last one back.
    ///
    /// # Errors
    /// [`Problem::Flash`].
    pub async fn passed_trial(&mut self) -> Result<(), Problem> {
        if self.is_on_trial().await? { self.mark(true).await } else { Ok(()) }
    }

    /// Acts on a request, and returns the answer if one is due.
    pub async fn handle(&mut self, request: Request, now: u64) -> Option<Answer> {
        self.permission.used(now);
        match self.act(request, now).await {
            Ok(answer) => answer,
            Err(problem) => {
                self.coming = None;
                Some(Answer::Failed(problem))
            }
        }
    }

    async fn act(&mut self, request: Request, now: u64) -> Result<Option<Answer>, Problem> {
        match request {
            Request::Hello => {
                let went_back = self.bootloader_state().await? == State::Revert;
                Ok(Some(Answer::Hello { protocol: PROTOCOL, part: self.part, went_back }))
            }
            Request::Start { part, length, hash } => {
                self.coming = None;
                if part != self.part && (self.part, part) != (Part::Core, Part::TouchBar) {
                    return Err(Problem::WrongPart);
                }
                if !self.permission.ask(now) {
                    return Ok(Some(Answer::NotAllowed));
                }
                if part == self.part {
                    // The place still holds the last program then, to go back to.
                    if self.is_on_trial().await? {
                        return Err(Problem::TooEarly);
                    }
                    self.own_stored = false;
                    self.coming = Some(Coming::Own(Intake::new(length, hash, part.layout().active_size)?));
                    return Ok(Some(Answer::Ready));
                }
                self.touch_bar_stored = false;
                let answer = self.relay(Request::Start { part, length, hash }).await?;
                if answer == Answer::Ready {
                    self.coming = Some(Coming::TouchBar { length, sent: 0 });
                }
                Ok(Some(answer))
            }
            Request::Data(bytes) => self.data(bytes).await,
            Request::Apply => self.apply().await.map(Some),
        }
    }

    async fn data(&mut self, bytes: Vec<u8, CHUNK>) -> Result<Option<Answer>, Problem> {
        let answer = match self.coming.as_mut().ok_or(Problem::Unexpected)? {
            Coming::Own(intake) => {
                let answer = intake.take(&bytes, &mut self.next).await?;
                self.own_stored = answer == Some(Answer::Stored);
                answer
            }
            Coming::TouchBar { length, sent } => {
                let count = u32::try_from(bytes.len()).map_err(|_| Problem::Unexpected)?;
                let total = sent.checked_add(count).filter(|total| total <= length);
                *sent = total.ok_or(Problem::Unexpected)?;
                let page = u32::try_from(PAGE).map_err(|_| Problem::Unexpected)?;
                if *sent == *length || sent.is_multiple_of(page) {
                    let answer = self.relay(Request::Data(bytes)).await?;
                    self.touch_bar_stored = answer == Answer::Stored;
                    Some(answer)
                } else {
                    self.relay.pass(Request::Data(bytes), false).await;
                    None
                }
            }
        };
        if matches!(answer, Some(Answer::Stored | Answer::Failed(_))) {
            self.coming = None;
        }
        Ok(answer)
    }

    /// Restarts what has a new program. The Touch Bar goes first: afterwards nobody is there to tell it.
    async fn apply(&mut self) -> Result<Answer, Problem> {
        if !self.own_stored && !self.touch_bar_stored {
            return Err(Problem::NothingStored);
        }
        if self.touch_bar_stored {
            let answer = self.relay(Request::Apply).await?;
            if answer != Answer::Restarting {
                return Ok(answer);
            }
            self.touch_bar_stored = false;
        }
        if self.own_stored {
            self.mark(false).await?;
            self.own_stored = false;
            self.must_restart = true;
        }
        Ok(Answer::Restarting)
    }

    async fn relay(&mut self, request: Request) -> Result<Answer, Problem> {
        self.relay.pass(request, true).await.ok_or(Problem::NoTouchBar)
    }

    async fn is_on_trial(&mut self) -> Result<bool, Problem> {
        Ok(self.bootloader_state().await? == State::Swap)
    }

    async fn bootloader_state(&mut self) -> Result<State, Problem> {
        let mut word = [0; 4];
        let word = word.get_mut(..S::WRITE_SIZE.max(S::READ_SIZE)).ok_or(Problem::Flash)?;
        FirmwareState::new(&mut self.state, word).get_state().await.map_err(|_| Problem::Flash)
    }

    /// Tells the bootloader that this program works, or that there is another one to try.
    async fn mark(&mut self, works: bool) -> Result<(), Problem> {
        let mut word = [0; 4];
        let word = word.get_mut(..S::WRITE_SIZE.max(S::READ_SIZE)).ok_or(Problem::Flash)?;
        let mut state = FirmwareState::new(&mut self.state, word);
        let done = if works { state.mark_booted().await } else { state.mark_updated().await };
        done.map_err(|_| Problem::Flash)
    }
}
