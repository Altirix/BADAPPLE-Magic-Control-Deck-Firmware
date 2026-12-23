//! How the dongle finds the deck.

/// What the deck adds to its advertisement, behind the company id.
#[must_use]
pub const fn beacon(waits_for_dongle: bool) -> [u8; 3] {
    [b'C', b'D', if waits_for_dongle { 1 } else { 0 }]
}

/// Whether this is a deck that waits for a new dongle.
#[must_use]
pub fn waits_for_dongle(payload: &[u8]) -> bool {
    payload == beacon(true)
}

#[cfg(test)]
mod tests {
    use super::{beacon, waits_for_dongle};

    #[test]
    fn only_a_waiting_deck_is_taken() {
        assert!(waits_for_dongle(&beacon(true)));
        assert!(!waits_for_dongle(&beacon(false)));
        assert!(!waits_for_dongle(&[]));
    }
}
