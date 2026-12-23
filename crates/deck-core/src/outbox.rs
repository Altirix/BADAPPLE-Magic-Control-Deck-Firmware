//! What the computer still has to be told.
//!
//! Only the latest state is kept, so a slow, sleeping or missing computer never gets a queue of old keystrokes,
//! and the release of a key always arrives in the end.

use crate::{
    keyboard::hid::{KEYBOARD_ID, KeyboardReport, MEDIA_ID, MediaKey, POINTER_ID, PointerReport},
    trackpad::motion::{NOTCH, take},
};

/// One thing to tell the computer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum Report {
    /// The keyboard keys held.
    Keyboard(KeyboardReport),
    /// The buttons held, and movement since the last report.
    Pointer(PointerReport),
    /// The media key held, or none.
    Media(Option<MediaKey>),
}

impl Report {
    /// Reads what the deck sent over the radio, where the id comes apart from the bytes.
    #[must_use]
    pub fn from_radio(id: u8, bytes: &[u8]) -> Option<Self> {
        match id {
            KEYBOARD_ID => Some(Self::Keyboard(KeyboardReport::from_bytes(bytes.try_into().ok()?))),
            POINTER_ID => Some(Self::Pointer(PointerReport::from_bytes(bytes.try_into().ok()?))),
            MEDIA_ID => Some(Self::Media(MediaKey::from_bytes(bytes.try_into().ok()?))),
            _ => None,
        }
    }
}

/// The media key held.
#[derive(Clone, Copy, Debug)]
struct Held(Option<MediaKey>);

/// The latest state of each report that has not been sent.
#[derive(Clone, Copy, Debug, Default)]
pub struct Outbox {
    keyboard: Option<KeyboardReport>,
    media: Option<Held>,
    pointer: Option<PointerReport>,
    /// Whether the computer takes the wheel in parts of a notch.
    fine_wheel: bool,
    /// Wheel and pan movement short of a notch, for a computer that does not.
    rest: (i32, i32),
}

impl Outbox {
    /// Nothing to tell.
    #[must_use]
    pub const fn new() -> Self {
        Self { keyboard: None, media: None, pointer: None, fine_wheel: false, rest: (0, 0) }
    }

    /// Takes any report.
    pub fn post(&mut self, report: Report) {
        match report {
            Report::Keyboard(report) => self.keyboard(report),
            Report::Media(key) => self.media(key),
            Report::Pointer(report) => self.pointer(report),
        }
    }

    /// The keyboard keys changed.
    pub const fn keyboard(&mut self, report: KeyboardReport) {
        self.keyboard = Some(report);
    }

    /// The media key changed.
    pub const fn media(&mut self, key: Option<MediaKey>) {
        self.media = Some(Held(key));
    }

    /// Whether the computer takes the wheel in parts of a notch. It says so each time it finds the deck.
    pub const fn set_fine_wheel(&mut self, fine: bool) {
        self.fine_wheel = fine;
        self.rest = (0, 0);
    }

    /// Whether the computer takes the wheel in parts of a notch.
    #[must_use]
    pub const fn has_fine_wheel(&self) -> bool {
        self.fine_wheel
    }

    /// The pointer moved. Movement not sent yet adds up.
    pub fn pointer(&mut self, report: PointerReport) {
        let waiting = self.pointer.unwrap_or_default();
        self.pointer = Some(PointerReport {
            buttons: report.buttons,
            x: waiting.x.saturating_add(report.x),
            y: waiting.y.saturating_add(report.y),
            wheel: waiting.wheel.saturating_add(report.wheel),
            pan: waiting.pan.saturating_add(report.pan),
        });
    }

    /// Takes out the next report to send, keys first.
    pub fn take(&mut self) -> Option<Report> {
        self.keyboard
            .take()
            .map(Report::Keyboard)
            .or_else(|| self.media.take().map(|Held(key)| Report::Media(key)))
            .or_else(|| {
                let report = self.pointer.take()?;
                Some(Report::Pointer(if self.fine_wheel { report } else { self.whole_notches(report) }))
            })
    }

    fn whole_notches(&mut self, report: PointerReport) -> PointerReport {
        let notches = |rest: &mut i32, moved| i16::try_from(take(rest, i32::from(moved), NOTCH)).unwrap_or(0);
        PointerReport {
            wheel: notches(&mut self.rest.0, report.wheel),
            pan: notches(&mut self.rest.1, report.pan),
            ..report
        }
    }

    /// Puts a report back that could not be sent, unless there is a newer one. Movement is dropped: the pointer
    /// must not jump when the computer comes back.
    pub fn put_back(&mut self, report: Report) {
        match report {
            Report::Keyboard(report) => self.keyboard = self.keyboard.or(Some(report)),
            Report::Media(key) => self.media = self.media.or(Some(Held(key))),
            Report::Pointer(PointerReport { buttons, .. }) => {
                let still = PointerReport { buttons, ..PointerReport::default() };
                self.pointer = self.pointer.or(Some(still));
            }
        }
    }
}
