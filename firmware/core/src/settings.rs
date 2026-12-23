//! What is likely to change once there is hardware to try it on. What the user can change is in
//! `deck_core::settings`.

use embassy_nrf::spim::Frequency;
use embassy_time::Duration;

/// The trackpad's SPI clock. Apple's is not published: this is slow on purpose.
pub const TRACKPAD_CLOCK: Frequency = Frequency::M4;
/// From switching the trackpad's supply on to talking to it. A guess.
pub const TRACKPAD_START: Duration = Duration::from_millis(200);

/// Pause between two scans of the A2141's keyboard.
pub const SCAN_PERIOD: Duration = Duration::from_millis(5);
/// Scans a key must hold its new state for.
pub const DEBOUNCE_SCANS: u8 = 2;

/// How often the battery and the ports are looked at.
pub const POWER_PERIOD: Duration = Duration::from_secs(2);
/// How long the power button is held to switch off.
pub const HOLD_TO_SWITCH_OFF: Duration = Duration::from_secs(3);
