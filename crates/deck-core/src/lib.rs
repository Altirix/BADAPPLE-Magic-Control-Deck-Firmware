//! The control deck's logic, with no chip in it.
//!
//! Everything here is `no_std` and generic over `embedded-hal`, so the same code runs on the nRF52840, on the
//! RP2354A and in the host tests against the simulated chips of `deck-sim`. What depends on the board (pins,
//! peripherals, tasks) lives in `firmware/`.
#![cfg_attr(not(test), no_std)]

pub mod applespi;
pub mod bar;
pub mod battery;
pub mod bq25792;
pub mod capacity;
pub mod ch224q;
pub mod deck;
pub mod film;
pub mod gauge;
pub mod keyboard;
pub mod link;
pub mod outbox;
pub mod panel;
pub mod pcal6416a;
pub mod power;
pub mod radio;
pub mod selftest;
pub mod settings;
pub mod store;
pub mod test_card;
pub mod touch;
pub mod trackpad;
pub mod update;
