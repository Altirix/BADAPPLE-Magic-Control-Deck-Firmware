//! Loads new firmware into the deck and the dongle over USB.
//!
//! [`image`] makes a flash image of a built program, [`sender`] sends it. The program around them builds the firmware
//! and opens the USB device.

pub mod image;
pub mod sender;
