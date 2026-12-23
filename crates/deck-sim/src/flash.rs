#![expect(
    clippy::arithmetic_side_effects,
    clippy::as_conversions,
    clippy::indexing_slicing,
    reason = "a wrong address must fail the test"
)]

use embedded_storage::nor_flash::{ErrorType, NorFlash, NorFlashError, NorFlashErrorKind, ReadNorFlash};
use embedded_storage_async::nor_flash as asynch;

const PAGE: usize = 4_096;

/// Pages of the nRF52840's flash, two unless told otherwise. It panics on a write to a word that is not blank, and can lose power.
#[derive(Clone, Debug)]
pub struct Flash {
    bytes: Vec<u8>,
    /// Words that can still be written or pages erased before the power goes.
    budget: Option<u32>,
    /// Pages erased so far.
    pub erased: u32,
}

/// The power went.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PowerLost;

impl NorFlashError for PowerLost {
    fn kind(&self) -> NorFlashErrorKind {
        NorFlashErrorKind::Other
    }
}

impl Default for Flash {
    fn default() -> Self {
        Self { bytes: vec![0xFF; PAGE * 2], budget: None, erased: 0 }
    }
}

impl Flash {
    /// Blank flash.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Blank flash of this many pages.
    #[must_use]
    pub fn with_pages(pages: usize) -> Self {
        Self { bytes: vec![0xFF; PAGE * pages], ..Self::default() }
    }

    /// Flash full of something else.
    #[must_use]
    pub fn used(byte: u8) -> Self {
        Self { bytes: vec![byte; PAGE * 2], ..Self::default() }
    }

    /// Loses power after this many words written or pages erased. An interrupted erase leaves half a page.
    pub const fn lose_power_after(&mut self, steps: Option<u32>) {
        self.budget = steps;
    }

    const fn step(&mut self) -> Result<(), PowerLost> {
        match &mut self.budget {
            Some(0) => Err(PowerLost),
            Some(left) => {
                *left -= 1;
                Ok(())
            }
            None => Ok(()),
        }
    }
}

impl ErrorType for Flash {
    type Error = PowerLost;
}

impl ReadNorFlash for Flash {
    const READ_SIZE: usize = 1;

    fn read(&mut self, offset: u32, bytes: &mut [u8]) -> Result<(), PowerLost> {
        let start = offset as usize;
        bytes.copy_from_slice(&self.bytes[start..start + bytes.len()]);
        Ok(())
    }

    fn capacity(&self) -> usize {
        self.bytes.len()
    }
}

impl NorFlash for Flash {
    const WRITE_SIZE: usize = 4;
    const ERASE_SIZE: usize = PAGE;

    fn erase(&mut self, from: u32, to: u32) -> Result<(), PowerLost> {
        assert!(
            (from as usize).is_multiple_of(PAGE) && (to as usize).is_multiple_of(PAGE),
            "whole pages only"
        );
        for page in (from as usize..to as usize).step_by(PAGE) {
            let lost = self.step();
            let end = if lost.is_ok() { page + PAGE } else { page + PAGE / 2 };
            self.bytes[page..end].fill(0xFF);
            lost?;
            self.erased += 1;
        }
        Ok(())
    }

    fn write(&mut self, offset: u32, bytes: &[u8]) -> Result<(), PowerLost> {
        for (index, word) in bytes.chunks_exact(4).enumerate() {
            let at = offset as usize + index * 4;
            self.step()?;
            assert_eq!(self.bytes[at..at + 4], [0xFF; 4], "written twice at {at:#x}");
            self.bytes[at..at + 4].copy_from_slice(word);
        }
        Ok(())
    }
}

impl asynch::ReadNorFlash for Flash {
    const READ_SIZE: usize = <Self as ReadNorFlash>::READ_SIZE;

    async fn read(&mut self, offset: u32, bytes: &mut [u8]) -> Result<(), PowerLost> {
        ReadNorFlash::read(self, offset, bytes)
    }

    fn capacity(&self) -> usize {
        ReadNorFlash::capacity(self)
    }
}

impl asynch::NorFlash for Flash {
    const WRITE_SIZE: usize = <Self as NorFlash>::WRITE_SIZE;
    const ERASE_SIZE: usize = <Self as NorFlash>::ERASE_SIZE;

    async fn erase(&mut self, from: u32, to: u32) -> Result<(), PowerLost> {
        NorFlash::erase(self, from, to)
    }

    async fn write(&mut self, offset: u32, bytes: &[u8]) -> Result<(), PowerLost> {
        NorFlash::write(self, offset, bytes)
    }
}
