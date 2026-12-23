//! What the computer still has to be told.
//!
//! Only the latest state is kept, so a slow, sleeping or missing computer never gets a queue of old keystrokes,
//! and the release of a key always arrives in the end.

use crate::keyboard::hid::{KeyboardReport, MediaKey, PointerReport};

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

/// The media key held.
#[derive(Clone, Copy, Debug)]
struct Held(Option<MediaKey>);

/// The latest state of each report that has not been sent.
#[derive(Clone, Copy, Debug, Default)]
pub struct Outbox {
    keyboard: Option<KeyboardReport>,
    media: Option<Held>,
    pointer: Option<PointerReport>,
}

impl Outbox {
    /// Nothing to tell.
    #[must_use]
    pub const fn new() -> Self {
        Self { keyboard: None, media: None, pointer: None }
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
            .or_else(|| self.pointer.take().map(Report::Pointer))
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
