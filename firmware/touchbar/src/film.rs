//! The film in the flash, which `cargo make-film` packs and a debug probe loads.

use core::slice;

use deck_core::{
    film::{Film, NoFilm, PLACE, ROOM},
    update::RP2354A,
};

/// Looks for the film.
///
/// # Errors
/// When there is none, or a damaged one.
pub fn find() -> Result<Film<'static>, NoFilm> {
    let place = usize::try_from(RP2354A.base.saturating_add(PLACE)).map_err(|_| NoFilm)?;
    let room = usize::try_from(ROOM).map_err(|_| NoFilm)?;
    #[expect(unsafe_code, reason = "the film is no part of the program, so the linker has no name for it")]
    // SAFETY: this is the flash behind both places for programs, up to its end. It can always be read, and nothing
    // in the deck writes there.
    let bytes = unsafe { slice::from_raw_parts(core::ptr::with_exposed_provenance(place), room) };
    Film::open(bytes)
}
