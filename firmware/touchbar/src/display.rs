//! The display, in low-power mode: slow, but plain GPIO can do it.

use deck_core::panel::{self, LENGTH, Lane, START_UP, Step, brightness, packet, send_low_power, solid_line};
use embassy_rp::gpio::{Level, Output};
use embassy_time::{Duration, Timer, with_timeout};

use crate::board::DisplayPort;

/// Cycles of the 150 MHz clock each level is held for, a little more than the 50 ns needed.
const HOLD: u32 = 10;

/// The display.
#[expect(missing_debug_implementations, reason = "holds pins, which have no state to print")]
pub struct Display {
    port: DisplayPort,
}

/// The two wires of the data lane.
struct DataLane<'a> {
    positive: &'a mut Output<'static>,
    negative: &'a mut Output<'static>,
}

impl Lane for DataLane<'_> {
    fn set(&mut self, positive: bool, negative: bool) {
        self.positive.set_level(Level::from(positive));
        self.negative.set_level(Level::from(negative));
        cortex_m::asm::delay(HOLD);
    }
}

impl Display {
    /// Resets the display and runs its start-up commands.
    pub async fn start(port: DisplayPort) -> Self {
        let mut display = Self { port };
        Timer::after_millis(10).await;
        display.port.reset_l.set_high();
        Timer::after_millis(120).await;
        for step in START_UP {
            match step {
                Step::Send(command) => display.send(command),
                Step::Wait(ms) => Timer::after_millis(u64::from(*ms)).await,
            }
        }
        display
    }

    /// Sets the brightness.
    pub fn brightness(&mut self, level: u8) {
        self.send(&brightness(level));
    }

    /// Fills the bar with red, green and blue thirds. Takes about a second.
    pub async fn test_picture(&mut self) {
        const THIRD: u16 = LENGTH.div_ceil(3);
        self.send(&[0x2C, 0xFF]);
        for line in 0..LENGTH {
            let colour = match line / THIRD {
                0 => [0xFF, 0, 0],
                1 => [0, 0xFF, 0],
                _ => [0, 0, 0xFF],
            };
            self.send(&solid_line(colour));
            embassy_futures::yield_now().await;
        }
    }

    /// Counts the refreshes in a time. They are the display's own: none come if it did not take the commands.
    pub async fn refreshes(&mut self, time: Duration) -> u16 {
        let mut count = 0_u16;
        let counting = async {
            loop {
                self.port.tearing.wait_for_rising_edge().await;
                count = count.saturating_add(1);
            }
        };
        match with_timeout(time, counting).await {
            Ok(()) | Err(_) => count,
        }
    }

    fn send(&mut self, command: &[u8]) {
        let mut lane = DataLane { positive: &mut self.port.positive, negative: &mut self.port.negative };
        // Every command here fits a packet: a line of pixels is the longest.
        if let Some(packet) = packet(command) {
            send_low_power(&mut lane, &packet);
        }
    }
}

const _: () = assert!(panel::MAX_PACKET > panel::LINE_BYTES, "a line of pixels fits a packet");
