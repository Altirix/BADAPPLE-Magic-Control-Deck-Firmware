//! What one computer has not been told yet, shared by the tasks that fill it and the one that sends.

use core::cell::RefCell;

use deck_core::outbox::{Outbox, Report};
use embassy_sync::{
    blocking_mutex::{Mutex, raw::CriticalSectionRawMutex},
    signal::Signal,
};

/// An [`Outbox`] to wait on.
#[expect(missing_debug_implementations, reason = "the mutex has no state to print")]
pub struct Mailbox {
    outbox: Mutex<CriticalSectionRawMutex, RefCell<Outbox>>,
    filled: Signal<CriticalSectionRawMutex, ()>,
}

impl Mailbox {
    /// Empty.
    #[must_use]
    pub const fn new() -> Self {
        Self { outbox: Mutex::new(RefCell::new(Outbox::new())), filled: Signal::new() }
    }

    /// Changes what the computer is to be told.
    pub fn post(&self, change: impl FnOnce(&mut Outbox)) {
        self.with(change);
        self.filled.signal(());
    }

    /// Forgets everything: another computer must not get it.
    pub fn clear(&self) {
        self.with(|outbox| *outbox = Outbox::new());
    }

    /// Waits until something was posted since the last call.
    pub async fn wait(&self) {
        self.filled.wait().await;
    }

    /// Takes out the next report.
    pub fn take(&self) -> Option<Report> {
        self.with(Outbox::take)
    }

    /// Puts a report back that could not be sent.
    pub fn put_back(&self, report: Report) {
        self.post(|outbox| outbox.put_back(report));
    }

    /// Whether the computer takes the wheel in parts of a notch.
    pub fn has_fine_wheel(&self) -> bool {
        self.with(|outbox| outbox.has_fine_wheel())
    }

    fn with<R>(&self, f: impl FnOnce(&mut Outbox) -> R) -> R {
        self.outbox.lock(|outbox| f(&mut outbox.borrow_mut()))
    }
}

impl Default for Mailbox {
    fn default() -> Self {
        Self::new()
    }
}
