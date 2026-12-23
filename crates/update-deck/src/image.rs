//! From a built program to the bytes in flash.

use std::{error, fmt};

use deck_core::update::Layout;
use object::{
    Endianness,
    elf::{FileHeader32, PT_LOAD},
    read::elf::{FileHeader as _, ProgramHeader as _},
};

/// Why a file is no program for this place.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// It is no 32-bit ELF file, or a damaged one.
    NotElf(String),
    /// It is linked for another place in flash.
    WrongPlace,
    /// It has nothing for the flash.
    Empty,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotElf(why) => write!(f, "not a program: {why}"),
            Self::WrongPlace => write!(f, "the program is linked for another place in flash"),
            Self::Empty => write!(f, "the program is empty"),
        }
    }
}

impl error::Error for Error {}

impl From<object::Error> for Error {
    fn from(error: object::Error) -> Self {
        Self::NotElf(error.to_string())
    }
}

/// Reads an ELF file and returns what belongs into the flash, from the start of the program's place on.
///
/// # Errors
/// When the file is no program for this place.
pub fn from_elf(file: &[u8], layout: Layout) -> Result<Vec<u8>, Error> {
    let header = FileHeader32::<Endianness>::parse(file)?;
    let endian = header.endian()?;
    let start = layout.base.checked_add(layout.active).ok_or(Error::WrongPlace)?;
    let room = usize::try_from(layout.active_size).map_err(|_| Error::WrongPlace)?;
    let mut image = Vec::new();
    for segment in header.program_headers(endian, file)? {
        if segment.p_type(endian) != PT_LOAD {
            continue;
        }
        let data = segment.data(endian, file).map_err(|()| Error::NotElf("it ends too early".into()))?;
        if data.is_empty() {
            continue;
        }
        // Where it is loaded, which for variables is not where they are used.
        let offset = segment.p_paddr(endian).checked_sub(start).ok_or(Error::WrongPlace)?;
        let offset = usize::try_from(offset).map_err(|_| Error::WrongPlace)?;
        let end = offset.checked_add(data.len()).filter(|end| *end <= room).ok_or(Error::WrongPlace)?;
        if image.len() < end {
            image.resize(end, 0xFF);
        }
        image.get_mut(offset..end).ok_or(Error::WrongPlace)?.copy_from_slice(data);
    }
    if image.is_empty() { Err(Error::Empty) } else { Ok(image) }
}
