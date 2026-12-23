//! How the dongle finds the deck.

/// The company id behind which the deck says so: the one set aside for tests.
pub const COMPANY: u16 = 0xFFFF;

/// What the deck adds to its advertisement, behind the company id.
#[must_use]
pub const fn beacon(waits_for_dongle: bool) -> [u8; 3] {
    [b'C', b'D', if waits_for_dongle { 1 } else { 0 }]
}

/// Why the dongle connects to a deck.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum Meeting {
    /// It is the deck it is paired with.
    Own,
    /// It is a deck that waits for a new dongle, to be paired with.
    New,
}

impl Meeting {
    /// What the dongle does about a deck it hears. `is_own` is whether it is paired with it, and `open` whether it may
    /// pair with another one now.
    #[must_use]
    pub fn decide(beacon: &[u8], is_own: bool, open: bool) -> Option<Self> {
        if beacon == self::beacon(true) {
            // Its own deck, too, has to be paired again: it waits for a new key.
            open.then_some(Self::New)
        } else {
            (is_own && beacon == self::beacon(false)).then_some(Self::Own)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Meeting, beacon};

    #[test]
    fn the_dongle_goes_back_to_its_own_deck() {
        for open in [false, true] {
            assert_eq!(Meeting::decide(&beacon(false), true, open), Some(Meeting::Own));
            assert_eq!(Meeting::decide(&beacon(false), false, open), None, "not to a neighbour's");
        }
    }

    #[test]
    fn a_new_deck_has_to_ask_and_the_dongle_has_to_be_open() {
        for is_own in [false, true] {
            assert_eq!(Meeting::decide(&beacon(true), is_own, true), Some(Meeting::New));
            assert_eq!(Meeting::decide(&beacon(true), is_own, false), None);
        }
        assert_eq!(Meeting::decide(&[], true, true), None);
        assert_eq!(Meeting::decide(b"something", true, true), None);
    }
}
