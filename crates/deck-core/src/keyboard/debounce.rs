//! Debouncing of the scanned matrix.

use super::matrix::{COLUMNS, Contacts, ROWS};

/// Accepts a key's new state once it has been the same for `SCANS` scans in a row.
#[derive(Clone, Debug)]
pub struct Debouncer<const SCANS: u8> {
    stable: Contacts,
    changed_for: [[u8; COLUMNS]; ROWS],
    modifiers_for: [u8; 3],
}

impl<const SCANS: u8> Default for Debouncer<SCANS> {
    fn default() -> Self {
        Self::new()
    }
}

impl<const SCANS: u8> Debouncer<SCANS> {
    /// Starts with every key up.
    #[must_use]
    pub const fn new() -> Self {
        Self { stable: Contacts::OPEN, changed_for: [[0; COLUMNS]; ROWS], modifiers_for: [0; 3] }
    }

    /// Takes one scan and returns the debounced state.
    pub fn update(&mut self, scan: &Contacts) -> Contacts {
        let rows = self.stable.rows.iter_mut().zip(&scan.rows).zip(&mut self.changed_for);
        for ((stable, raw), counters) in rows {
            for (column, counter) in counters.iter_mut().enumerate() {
                let bit = 1_u16 << column;
                if settled::<SCANS>(counter, (*stable ^ raw) & bit != 0) {
                    *stable ^= bit;
                }
            }
        }
        for (bit, counter) in self.modifiers_for.iter_mut().enumerate() {
            let bit = 1_u8 << bit;
            if settled::<SCANS>(counter, (self.stable.modifiers ^ scan.modifiers) & bit != 0) {
                self.stable.modifiers ^= bit;
            }
        }
        self.stable
    }
}

/// Counts scans that differ from the stable state. True when there were enough of them.
const fn settled<const SCANS: u8>(counter: &mut u8, differs: bool) -> bool {
    *counter = if differs { counter.saturating_add(1) } else { 0 };
    let settled = *counter >= SCANS && differs;
    if settled {
        *counter = 0;
    }
    settled
}
