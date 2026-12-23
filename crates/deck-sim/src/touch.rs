//! The Touch Bar's touch controller, modelled on Linux's `apple_z2` driver.

use std::{cell::RefCell, collections::VecDeque, convert::Infallible, future::pending, rc::Rc};

use embedded_hal::digital::{ErrorType as PinErrorType, InputPin, OutputPin};
use embedded_hal_async::{
    digital::Wait,
    spi::{ErrorType, SpiBus},
};

/// What the controller received in one selection.
pub type Received = Vec<u8>;

#[derive(Debug, Default)]
#[expect(clippy::struct_excessive_bools, reason = "each is a wire or a plug, set on its own")]
struct State {
    running: bool,
    selected: bool,
    unplugged: bool,
    /// The interrupt line is low.
    asking: bool,
    /// What came in since the last selection.
    now: Received,
    received: Vec<Received>,
    reports: VecDeque<Vec<u8>>,
    /// A report was read in this selection.
    reading: bool,
    /// Bytes of the report that the last command announced.
    sending: VecDeque<u8>,
    counters: Vec<u8>,
}

/// The controller. Clones are handles on the same chip.
#[derive(Clone, Debug, Default)]
pub struct TouchChip(Rc<RefCell<State>>);

/// The controller's chip-select pin.
#[derive(Clone, Debug)]
pub struct TouchSelectPin(TouchChip);

/// The controller's reset pin.
#[derive(Clone, Debug)]
pub struct ResetPin(TouchChip);

/// The controller's interrupt pin.
#[derive(Clone, Debug)]
pub struct InterruptPin(TouchChip);

impl TouchChip {
    /// A controller in reset.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Its chip-select pin.
    #[must_use]
    pub fn select_pin(&self) -> TouchSelectPin {
        TouchSelectPin(self.clone())
    }

    /// Its reset pin.
    #[must_use]
    pub fn reset_pin(&self) -> ResetPin {
        ResetPin(self.clone())
    }

    /// Its interrupt pin.
    #[must_use]
    pub fn interrupt_pin(&self) -> InterruptPin {
        InterruptPin(self.clone())
    }

    /// Unplugs the controller: it never asks for anything.
    pub fn unplug(&self) {
        self.0.borrow_mut().unplugged = true;
    }

    /// Whether it is out of reset.
    #[must_use]
    pub fn is_running(&self) -> bool {
        self.0.borrow().running
    }

    /// What it was sent in each selection, but for the commands that read a report.
    #[must_use]
    pub fn received(&self) -> Vec<Received> {
        self.0.borrow().received.clone()
    }

    /// The numbers of the commands that read a report.
    #[must_use]
    pub fn counters(&self) -> Vec<u8> {
        self.0.borrow().counters.clone()
    }

    /// Queues a report: what follows its five-byte header, without the checksum.
    pub fn queue(&self, body: &[u8]) {
        let length = u16::try_from(body.len()).unwrap_or(u16::MAX).to_le_bytes();
        let mut report = vec![0xE1, length[0], length[1], 0, 0];
        report.extend(body);
        let mut state = self.0.borrow_mut();
        state.reports.push_back(report);
        state.asking = true;
    }

    /// Queues a report of fingers: number, state, x and y.
    pub fn queue_fingers(&self, fingers: &[(u8, u8, i16, i16)]) {
        let mut body = vec![0; 24];
        if let Some(count) = body.get_mut(16) {
            *count = u8::try_from(fingers.len()).unwrap_or(u8::MAX);
        }
        for (id, state, x, y) in fingers {
            let mut finger = vec![*id, *state, 0xAA, 0xAA];
            finger.extend(x.to_le_bytes());
            finger.extend(y.to_le_bytes());
            finger.resize(30, 0xAA);
            body.extend(finger);
        }
        self.queue(&body);
    }
}

impl ErrorType for TouchChip {
    type Error = Infallible;
}

impl SpiBus for TouchChip {
    async fn read(&mut self, words: &mut [u8]) -> Result<(), Infallible> {
        let mut state = self.0.borrow_mut();
        assert!(state.selected && state.running, "clocked the bus without chip select, or in reset");
        for word in words {
            *word = state.sending.pop_front().unwrap_or(0);
        }
        state.reading = true;
        Ok(())
    }

    async fn write(&mut self, words: &[u8]) -> Result<(), Infallible> {
        let mut state = self.0.borrow_mut();
        assert!(state.selected && state.running, "clocked the bus without chip select, or in reset");
        state.now.extend(words);
        Ok(())
    }

    async fn transfer(&mut self, read: &mut [u8], write: &[u8]) -> Result<(), Infallible> {
        let mut state = self.0.borrow_mut();
        assert!(state.selected && state.running, "clocked the bus without chip select, or in reset");
        let [0xEB, counter, zeros @ .., low, high] = write else { panic!("not a read command: {write:?}") };
        assert!(zeros == [0; 12] && read.len() == 16, "a read command is 16 bytes");
        assert_eq!(u16::from_le_bytes([*low, *high]), 0xEB_u16.saturating_add(u16::from(*counter)));
        state.counters.push(*counter);
        read.fill(0);
        if let Some(report) = state.reports.pop_front() {
            for (to, from) in read.iter_mut().zip(report.iter().take(3)) {
                *to = *from;
            }
            state.sending.extend(report);
        } else {
            state.asking = false;
        }
        Ok(())
    }

    async fn transfer_in_place(&mut self, _words: &mut [u8]) -> Result<(), Infallible> {
        panic!("the driver has no use for this")
    }

    async fn flush(&mut self) -> Result<(), Infallible> {
        Ok(())
    }
}

impl PinErrorType for TouchSelectPin {
    type Error = Infallible;
}

impl OutputPin for TouchSelectPin {
    fn set_low(&mut self) -> Result<(), Infallible> {
        self.0.0.borrow_mut().selected = true;
        Ok(())
    }

    fn set_high(&mut self) -> Result<(), Infallible> {
        let mut state = self.0.0.borrow_mut();
        state.selected = false;
        if std::mem::take(&mut state.reading) {
            assert!(state.sending.len() < 4, "left a part of the report behind");
            state.sending.clear();
            state.asking = !state.reports.is_empty();
        }
        let now = std::mem::take(&mut state.now);
        if !now.is_empty() {
            state.received.push(now);
        }
        Ok(())
    }
}

impl PinErrorType for ResetPin {
    type Error = Infallible;
}

impl OutputPin for ResetPin {
    fn set_low(&mut self) -> Result<(), Infallible> {
        let mut state = self.0.0.borrow_mut();
        state.running = false;
        state.asking = false;
        Ok(())
    }

    fn set_high(&mut self) -> Result<(), Infallible> {
        let mut state = self.0.0.borrow_mut();
        state.running = true;
        state.asking = !state.unplugged;
        Ok(())
    }
}

impl PinErrorType for InterruptPin {
    type Error = Infallible;
}

impl InputPin for InterruptPin {
    fn is_high(&mut self) -> Result<bool, Infallible> {
        self.is_low().map(|low| !low)
    }

    fn is_low(&mut self) -> Result<bool, Infallible> {
        Ok(self.0.0.borrow().asking)
    }
}

impl Wait for InterruptPin {
    async fn wait_for_low(&mut self) -> Result<(), Infallible> {
        if self.is_low()? { Ok(()) } else { pending().await }
    }

    async fn wait_for_high(&mut self) -> Result<(), Infallible> {
        if self.is_high()? { Ok(()) } else { pending().await }
    }

    /// Nothing changes while a test waits, so no edge ever comes.
    async fn wait_for_falling_edge(&mut self) -> Result<(), Infallible> {
        pending().await
    }

    async fn wait_for_rising_edge(&mut self) -> Result<(), Infallible> {
        pending().await
    }

    async fn wait_for_any_edge(&mut self) -> Result<(), Infallible> {
        pending().await
    }
}
