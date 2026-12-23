//! The core board: pins, buses, rails and tasks. The rules they follow are in `deck-core`, where the host tests
//! can reach them.
//!
//! `src/bin/deck.rs` is the program, `src/bin/battery-test.rs` the same with a battery test, `src/bin/deck-selftest.rs` the initialisation tests, and
//! `src/bin/try-*.rs` try one part each by hand.
#![no_std]

pub mod app;
pub mod bench;
pub mod bluetooth;
pub mod board;
pub mod i2c;
pub mod keyboard;
pub mod led;
pub mod link;
pub mod power;
pub mod rails;
pub mod settings;
pub mod start;
pub mod storage;
pub mod trackpad;
pub mod update;
