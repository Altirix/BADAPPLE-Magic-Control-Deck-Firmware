//! The radio test between the deck and the dongle, on the chip's 802.15.4 mode.
//!
//! The deck sends a numbered ping, the dongle sends it back. This is only for the first boards: the real link to
//! the dongle, with pairing and encryption, is still to be written.

use deck_core::selftest::{Outcome, Reason};
use embassy_nrf::radio::ieee802154::{Packet, Radio};
use embassy_time::{Duration, with_timeout};

/// The channel, 2.45 GHz.
const CHANNEL: u8 = 20;
const PING: [u8; 8] = *b"DECKPING";
const PONG: [u8; 8] = *b"DECKPONG";
const PINGS: u8 = 20;

/// What the radio test found.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, defmt::Format)]
pub struct Range {
    /// Pings answered, of [`Range::sent`].
    pub answered: u8,
    /// Pings sent.
    pub sent: u8,
    /// The best link quality seen, 0 to 255.
    pub quality: u8,
}

fn packet(kind: [u8; 8], number: u8) -> Packet {
    let mut body = [number; 9];
    for (byte, kind) in body.iter_mut().zip(kind) {
        *byte = kind;
    }
    let mut packet = Packet::new();
    packet.copy_from_slice(&body);
    packet
}

/// Sends pings and counts the answers.
///
/// Fails when the radio itself does not send. [`Outcome::Absent`] when no dongle answers.
pub async fn ping(radio: &mut Radio<'_>) -> (Outcome, Range) {
    radio.set_channel(CHANNEL);
    let mut range = Range::default();
    for number in 0..PINGS {
        let send = with_timeout(Duration::from_millis(50), radio.try_send(&mut packet(PING, number))).await;
        match send {
            Err(_) => return (Outcome::Fail(Reason::Timeout), range),
            // The channel was busy.
            Ok(Err(_)) => continue,
            Ok(Ok(())) => range.sent = range.sent.saturating_add(1),
        }
        let mut answer = Packet::new();
        let received = with_timeout(Duration::from_millis(20), radio.receive(&mut answer)).await;
        if matches!(received, Ok(Ok(()))) && answer.starts_with(&PONG) && answer.last() == Some(&number) {
            range.answered = range.answered.saturating_add(1);
            range.quality = range.quality.max(answer.lqi());
        }
    }
    let outcome = match range {
        Range { sent: 0, .. } => Outcome::Fail(Reason::NoAnswer),
        Range { answered: 0, .. } => Outcome::Absent,
        _ => Outcome::Pass,
    };
    (outcome, range)
}

/// Waits for one ping and answers it. Returns the ping's link quality.
pub async fn answer(radio: &mut Radio<'_>) -> u8 {
    radio.set_channel(CHANNEL);
    loop {
        let mut ping = Packet::new();
        if radio.receive(&mut ping).await.is_err() || !ping.starts_with(&PING) {
            continue;
        }
        let quality = ping.lqi();
        let number = ping.last().copied().unwrap_or_default();
        if radio.try_send(&mut packet(PONG, number)).await.is_ok() {
            return quality;
        }
    }
}
