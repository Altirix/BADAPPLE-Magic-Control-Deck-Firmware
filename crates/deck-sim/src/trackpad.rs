//! Apple's trackpad controller on its SPI bus.

use std::{cell::RefCell, collections::VecDeque, convert::Infallible, rc::Rc};

use crc::{CRC_16_ARC, Crc};
use embedded_hal::digital::{ErrorType as PinErrorType, OutputPin};
use embedded_hal_async::spi::{ErrorType, SpiBus};

const CRC: Crc<u16> = Crc::<u16>::new(&CRC_16_ARC);

#[derive(Debug, Default)]
struct State {
    selected: bool,
    received: Vec<Vec<u8>>,
    to_send: VecDeque<Vec<u8>>,
    /// Bytes still to clock out in this selection.
    sending: VecDeque<u8>,
    unplugged: bool,
}

/// The controller. Clones are handles on the same chip.
#[derive(Clone, Debug, Default)]
pub struct TrackpadChip(Rc<RefCell<State>>);

/// The controller's chip-select pin.
#[derive(Clone, Debug)]
pub struct SelectPin(TrackpadChip);

impl TrackpadChip {
    /// A controller with nothing to say.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Its chip-select pin.
    #[must_use]
    pub fn select_pin(&self) -> SelectPin {
        SelectPin(self.clone())
    }

    /// Takes the controller off the bus, which then reads zeros.
    pub fn unplug(&self) {
        self.0.borrow_mut().unplugged = true;
    }

    /// The commands received, each a whole packet.
    #[must_use]
    pub fn received(&self) -> Vec<Vec<u8>> {
        self.0.borrow().received.clone()
    }

    /// Queues raw bytes as the next packet.
    pub fn queue_raw(&self, packet: Vec<u8>) {
        self.0.borrow_mut().to_send.push_back(packet);
    }

    /// Queues a message, split over as many packets as it needs.
    pub fn queue(&self, flags: u8, device: u8, kind: u16, body: &[u8]) {
        for packet in Self::packets(flags, device, kind, body) {
            self.queue_raw(packet);
        }
    }

    /// Builds a message's packets, CRCs and all.
    #[must_use]
    pub fn packets(flags: u8, device: u8, kind: u16, body: &[u8]) -> Vec<Vec<u8>> {
        let mut message = kind.to_le_bytes().to_vec();
        message.extend([0, 0, 0, 0]);
        message.extend(length(body.len()));
        message.extend(body);
        message.extend(CRC.checksum(&message).to_le_bytes());
        let mut packets = Vec::new();
        let mut offset = 0_usize;
        for part in message.chunks(246) {
            let sent = offset.saturating_add(part.len());
            let mut packet = vec![flags, device];
            packet.extend(length(offset));
            packet.extend(length(message.len().saturating_sub(sent)));
            packet.extend(length(part.len()));
            packet.extend(part);
            packet.resize(254, 0);
            packet.extend(CRC.checksum(&packet).to_le_bytes());
            packets.push(packet);
            offset = sent;
        }
        packets
    }
}

fn length(value: usize) -> [u8; 2] {
    u16::try_from(value).unwrap_or(u16::MAX).to_le_bytes()
}

impl ErrorType for TrackpadChip {
    type Error = Infallible;
}

impl SpiBus for TrackpadChip {
    async fn read(&mut self, words: &mut [u8]) -> Result<(), Infallible> {
        let mut state = self.0.borrow_mut();
        assert!(state.selected, "clocked the bus without chip select");
        if state.sending.is_empty()
            && let Some(packet) = state.to_send.pop_front()
        {
            state.sending.extend(packet);
        }
        for word in words {
            *word = state.sending.pop_front().unwrap_or(0);
        }
        Ok(())
    }

    async fn write(&mut self, words: &[u8]) -> Result<(), Infallible> {
        let mut state = self.0.borrow_mut();
        assert!(state.selected, "clocked the bus without chip select");
        if state.unplugged {
            return Ok(());
        }
        let good = words.len() == 256 && CRC.checksum(words) == 0;
        state.received.push(words.to_vec());
        state.sending.extend(if good { [0xAC, 0x27, 0x68, 0xD5] } else { [0xDE, 0xAD, 0, 0] });
        Ok(())
    }

    async fn transfer(&mut self, read: &mut [u8], _write: &[u8]) -> Result<(), Infallible> {
        self.read(read).await
    }

    async fn transfer_in_place(&mut self, words: &mut [u8]) -> Result<(), Infallible> {
        self.read(words).await
    }

    async fn flush(&mut self) -> Result<(), Infallible> {
        Ok(())
    }
}

impl PinErrorType for SelectPin {
    type Error = Infallible;
}

impl OutputPin for SelectPin {
    fn set_low(&mut self) -> Result<(), Infallible> {
        self.0.0.borrow_mut().selected = true;
        Ok(())
    }

    fn set_high(&mut self) -> Result<(), Infallible> {
        let mut state = self.0.0.borrow_mut();
        state.selected = false;
        state.sending.clear();
        Ok(())
    }
}
