//! What is likely to change once there is hardware to try it on.

use deck_core::{keyboard::keymap::Options, pointer::Speed};
use embassy_nrf::spim::Frequency;
use embassy_time::Duration;

/// How the keys are laid out.
pub const KEYBOARD: Options =
    Options { swap_command_and_option: true, media_first: false, caps_lock_layer: true };
/// How fast the pointer moves and scrolls. The numbers are guesses.
pub const POINTER: Speed = Speed { units_per_count: 8, units_per_notch: 400, wheel_direction: false };
/// Keyboard light, 0 to 255.
pub const KEY_LIGHT: u8 = 96;
/// Touch Bar brightness, 0 to 255.
pub const TOUCH_BAR_BRIGHTNESS: u8 = 160;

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
