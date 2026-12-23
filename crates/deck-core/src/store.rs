//! Keeps one small value in flash.
//!
//! Two pages hold a log of records. A new value goes into the next blank record, and the last good one counts, so
//! losing power at any moment leaves either the old value or the new one. When a page is full the other is erased:
//! with 64-byte records in 4 KB pages, each is erased once in 128 changes.

use core::marker::PhantomData;

use crc::{CRC_16_IBM_SDLC, Crc, Table};
use embedded_storage::nor_flash::NorFlash;
use serde::{Serialize, de::DeserializeOwned};

/// Bytes in one record.
pub const RECORD: usize = 64;
/// Sequence number, version, length and checksum.
const HEADER: usize = 8;
const CRC: Crc<u16, Table<1>> = Crc::<u16, Table<1>>::new(&CRC_16_IBM_SDLC);

/// Why a value was not kept.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum Error<E> {
    /// The flash failed.
    Flash(E),
    /// The value is longer than a record.
    TooLong,
}

/// Two pages of flash that keep a `T`.
#[derive(Debug)]
pub struct Store<F, T> {
    flash: F,
    start: u32,
    version: u8,
    value: PhantomData<T>,
}

/// Where the log stands.
struct Log<T> {
    latest: Option<(u32, T)>,
    next: Next,
}

/// Where the next record goes.
#[derive(Clone, Copy)]
enum Next {
    Blank(u32),
    /// Erase this page first.
    Page(u32),
}

impl<F: NorFlash, T: Serialize + DeserializeOwned> Store<F, T> {
    /// Uses two pages from the offset `start`. Values written under another `version` are ignored.
    pub const fn new(flash: F, start: u32, version: u8) -> Self {
        Self { flash, start, version, value: PhantomData }
    }

    /// Bytes in a page.
    const PAGE: u32 = {
        assert!(F::ERASE_SIZE.is_multiple_of(RECORD), "records fill a page");
        assert!(RECORD.is_multiple_of(F::WRITE_SIZE), "records can be written");
        assert!(F::ERASE_SIZE <= 65_536, "the cast below is exact");
        #[expect(
            clippy::as_conversions,
            clippy::cast_possible_truncation,
            reason = "const, and checked above"
        )]
        let page = F::ERASE_SIZE as u32;
        page
    };

    /// Reads the last value kept. `None` when there is none of this version.
    ///
    /// # Errors
    /// When the flash can't be read.
    pub fn load(&mut self) -> Result<Option<T>, Error<F::Error>> {
        Ok(self.scan()?.latest.map(|(_, value)| value))
    }

    /// Keeps a value.
    ///
    /// # Errors
    /// When the flash fails or the value is too long. The old value is still there then.
    pub fn save(&mut self, value: &T) -> Result<(), Error<F::Error>> {
        let log = self.scan()?;
        let sequence = log.latest.map_or(0, |(sequence, _)| sequence.wrapping_add(1));
        let record = self.encode(sequence, value).ok_or(Error::TooLong)?;
        let at = match log.next {
            Next::Blank(at) => at,
            Next::Page(page) => {
                self.flash.erase(page, page.saturating_add(Self::PAGE)).map_err(Error::Flash)?;
                page
            }
        };
        self.flash.write(at, &record).map_err(Error::Flash)
    }

    fn scan(&mut self) -> Result<Log<T>, Error<F::Error>> {
        let second = self.start.saturating_add(Self::PAGE);
        let mut latest: Option<(u32, T)> = None;
        let mut latest_page = second;
        let mut blanks = [None; 2];
        for (page, blank) in [self.start, second].into_iter().zip(&mut blanks) {
            for at in (page..page.saturating_add(Self::PAGE)).step_by(RECORD) {
                let mut record = [0; RECORD];
                self.flash.read(at, &mut record).map_err(Error::Flash)?;
                if record == [0xFF; RECORD] {
                    blank.get_or_insert(at);
                } else {
                    // A record behind a blank one is what an erase cut short leaves: only the space after the
                    // last written record is safe.
                    *blank = None;
                    if let Some((sequence, value)) = self.decode(&record)
                        && latest.as_ref().is_none_or(|(last, _)| is_newer(sequence, *last))
                    {
                        latest = Some((sequence, value));
                        latest_page = page;
                    }
                }
            }
        }
        let [first_blank, second_blank] = blanks;
        let (own, other) =
            if latest_page == self.start { (first_blank, second) } else { (second_blank, self.start) };
        // Without a value both pages may hold leftovers: start with a clean one.
        let next = match own {
            Some(at) if latest.is_some() => Next::Blank(at),
            _ => Next::Page(other),
        };
        Ok(Log { latest, next })
    }

    fn encode(&self, sequence: u32, value: &T) -> Option<[u8; RECORD]> {
        let mut record = [0; RECORD];
        let (header, payload) = record.split_first_chunk_mut::<HEADER>()?;
        let length = u8::try_from(postcard::to_slice(value, payload).ok()?.len()).ok()?;
        let [a, b, c, d] = sequence.to_le_bytes();
        *header = [a, b, c, d, self.version, length, 0, 0];
        let [low, high] = CRC.checksum(&record).to_le_bytes();
        *record.first_chunk_mut::<HEADER>()? = [a, b, c, d, self.version, length, low, high];
        Some(record)
    }

    fn decode(&self, record: &[u8; RECORD]) -> Option<(u32, T)> {
        let (&[a, b, c, d, version, length, low, high], payload) = record.split_first_chunk::<HEADER>()?;
        let mut blank = *record;
        *blank.first_chunk_mut::<HEADER>()? = [a, b, c, d, version, length, 0, 0];
        if version != self.version || CRC.checksum(&blank) != u16::from_le_bytes([low, high]) {
            return None;
        }
        let value = postcard::from_bytes(payload.get(..usize::from(length))?).ok()?;
        Some((u32::from_le_bytes([a, b, c, d]), value))
    }
}

/// Whether a sequence number comes after another, across the wrap.
const fn is_newer(sequence: u32, than: u32) -> bool {
    let ahead = sequence.wrapping_sub(than);
    ahead != 0 && ahead < u32::MAX / 2
}
