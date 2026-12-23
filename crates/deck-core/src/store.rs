//! Keeps one small value in flash.
//!
//! Two pages hold a log of records. A new value goes into the next blank record, and the last good one counts, so
//! losing power at any moment leaves either the old value or the new one. When a page is full the other is erased:
//! with 64-byte records in 4 KB pages, each is erased once in 128 changes.

use core::marker::PhantomData;

use crc::{CRC_16_IBM_SDLC, Crc, Table};
use embedded_storage_async::nor_flash::NorFlash;
use serde::{Serialize, de::DeserializeOwned};

/// Bytes in one record of a small value.
pub const SMALL: usize = 64;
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

/// Two pages of flash that keep a `T`, in records of `RECORD` bytes.
#[derive(Debug)]
pub struct Store<T, const RECORD: usize = SMALL> {
    start: u32,
    version: u8,
    value: PhantomData<T>,
}

/// A record, placed as flash controllers want it.
#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(align(4))]
struct Record<const N: usize>([u8; N]);

/// What the flash must be like.
struct Geometry<F, const RECORD: usize>(PhantomData<F>);

impl<F: NorFlash, const RECORD: usize> Geometry<F, RECORD> {
    /// Bytes in a page.
    const PAGE: u32 = {
        assert!(RECORD > HEADER, "a record has room for a value");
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

impl<T: Serialize + DeserializeOwned, const RECORD: usize> Store<T, RECORD> {
    /// Uses two pages from the offset `start`. Values written under another `version` are ignored.
    #[must_use]
    pub const fn new(start: u32, version: u8) -> Self {
        Self { start, version, value: PhantomData }
    }

    /// Reads the last value kept. `None` when there is none of this version.
    ///
    /// # Errors
    /// When the flash can't be read.
    pub async fn load<F: NorFlash>(&self, flash: &mut F) -> Result<Option<T>, Error<F::Error>> {
        Ok(self.scan(flash).await?.latest.map(|(_, value)| value))
    }

    /// Keeps a value.
    ///
    /// # Errors
    /// When the flash fails or the value is too long. The old value is still there then.
    pub async fn save<F: NorFlash>(&self, flash: &mut F, value: &T) -> Result<(), Error<F::Error>> {
        let log = self.scan(flash).await?;
        let sequence = log.latest.map_or(0, |(sequence, _)| sequence.wrapping_add(1));
        let record = self.encode(sequence, value).ok_or(Error::TooLong)?;
        let at = match log.next {
            Next::Blank(at) => at,
            Next::Page(page) => {
                let end = page.saturating_add(Geometry::<F, RECORD>::PAGE);
                flash.erase(page, end).await.map_err(Error::Flash)?;
                page
            }
        };
        flash.write(at, &record.0).await.map_err(Error::Flash)
    }

    async fn scan<F: NorFlash>(&self, flash: &mut F) -> Result<Log<T>, Error<F::Error>> {
        let size = Geometry::<F, RECORD>::PAGE;
        let second = self.start.saturating_add(size);
        let mut latest: Option<(u32, T)> = None;
        let mut latest_page = second;
        let mut blanks = [None; 2];
        for (page, blank) in [self.start, second].into_iter().zip(&mut blanks) {
            for at in (page..page.saturating_add(size)).step_by(RECORD) {
                let mut record = Record([0; RECORD]);
                flash.read(at, &mut record.0).await.map_err(Error::Flash)?;
                if record.0 == [0xFF; RECORD] {
                    blank.get_or_insert(at);
                } else {
                    // A record behind a blank one is what an erase cut short leaves: only the space after the
                    // last written record is safe.
                    *blank = None;
                    if let Some((sequence, value)) = self.decode(&record.0)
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

    fn encode(&self, sequence: u32, value: &T) -> Option<Record<RECORD>> {
        let mut record = [0; RECORD];
        let (header, payload) = record.split_first_chunk_mut::<HEADER>()?;
        let length = u8::try_from(postcard::to_slice(value, payload).ok()?.len()).ok()?;
        let [a, b, c, d] = sequence.to_le_bytes();
        *header = [a, b, c, d, self.version, length, 0, 0];
        let [low, high] = CRC.checksum(&record).to_le_bytes();
        *record.first_chunk_mut::<HEADER>()? = [a, b, c, d, self.version, length, low, high];
        Some(Record(record))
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
