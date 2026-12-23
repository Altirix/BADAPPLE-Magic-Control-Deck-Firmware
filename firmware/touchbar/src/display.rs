//! The display: commands in low-power mode, pictures in high-speed mode.

use core::ops::Range;

use deck_core::{
    panel::{Frame, Lane, START_UP, Shape, Step, WRITE, brightness, packet, send_low_power, window},
    test_card::Card,
};
use embassy_rp::gpio::{Flex, Input, Level, Output};
use embassy_time::{Duration, Timer, with_timeout};
use static_cell::ConstStaticCell;

use crate::{board::DisplayPort, high_speed::HighSpeed};

/// Cycles of the 150 MHz clock each level is held for, a little more than the 50 ns needed.
const HOLD: u32 = 10;
/// Longest wait for a refresh. It is not known how often they come: this is enough for 30 a second.
const REFRESH: Duration = Duration::from_millis(35);

/// The picture. It takes most of the chip's memory: there is no room for a second one.
static FRAME: ConstStaticCell<Frame> = ConstStaticCell::new(Frame::new());

/// The display.
#[expect(missing_debug_implementations, reason = "holds pins, which have no state to print")]
pub struct Display {
    _reset_l: Output<'static>,
    _clock: Output<'static>,
    _high_speed_pins: [Flex<'static>; 4],
    tearing: Input<'static>,
    /// Refreshes come, so an update can wait for one.
    refreshing: bool,
    lane: DataLane,
    high_speed: HighSpeed,
    frame: &'static mut Frame,
}

/// The two wires of the data lane, in low-power mode.
struct DataLane {
    positive: Output<'static>,
    negative: Output<'static>,
}

impl DataLane {
    fn send(&mut self, command: &[u8]) {
        // Every command here fits a packet: a line of pixels is the longest.
        if let Some(packet) = packet(command) {
            send_low_power(self, &packet);
        }
    }

    /// Tells the panel which lines come next.
    fn aim(&mut self, lines: &Range<u16>) {
        self.send(&window(lines.start, lines.end.saturating_sub(1)));
        self.send(&WRITE);
    }
}

impl Lane for DataLane {
    fn set(&mut self, positive: bool, negative: bool) {
        self.positive.set_level(Level::from(positive));
        self.negative.set_level(Level::from(negative));
        cortex_m::asm::delay(HOLD);
    }
}

impl Display {
    /// Resets the display and runs its start-up commands. The picture is black.
    ///
    /// # Panics
    /// When called twice.
    pub async fn start(port: DisplayPort, shape: Shape) -> Self {
        let mut reset_l = port.reset_l;
        Timer::after_millis(10).await;
        reset_l.set_high();
        Timer::after_millis(120).await;
        let frame = FRAME.take();
        frame.start(shape);
        let mut display = Self {
            _reset_l: reset_l,
            _clock: port.clock,
            _high_speed_pins: port.high_speed,
            tearing: port.tearing,
            refreshing: true,
            lane: DataLane { positive: port.positive, negative: port.negative },
            high_speed: HighSpeed::new(port.channel),
            frame,
        };
        for step in START_UP {
            match step {
                Step::Send(command) => display.lane.send(command),
                Step::Wait(ms) => Timer::after_millis(u64::from(*ms)).await,
            }
        }
        display
    }

    /// Changes the size of the picture, and makes it black. Nothing changes on the glass yet.
    pub fn reshape(&mut self, shape: Shape) {
        self.frame.start(shape);
    }

    /// Sets the brightness.
    pub fn brightness(&mut self, level: u8) {
        self.lane.send(&brightness(level));
    }

    /// Lights the display or turns it dark. It keeps its picture.
    pub fn light(&mut self, on: bool) {
        self.lane.send(&[if on { 0x29 } else { 0x28 }]);
        self.refreshing = on;
    }

    /// The picture, to draw on. [`Self::update`] shows what was drawn.
    pub const fn frame(&mut self) -> &mut Frame {
        self.frame
    }

    /// Shows a part of the picture, from one `x` up to another. Must not be cancelled.
    ///
    /// The whole bar takes about 22 ms on the wire, and about 5 ms before that for the checksums. A part takes
    /// its share. In between it waits for the display's next refresh, so that a refresh does not show half of the
    /// old picture and half of the new one.
    pub async fn update(&mut self, x: Range<u16>) {
        let Some(lines) = self.frame.lines(&x) else { return };
        let Some(burst) = self.frame.burst(&lines, &mut self.high_speed) else { return };
        if self.refreshing && with_timeout(REFRESH, self.tearing.wait_for_rising_edge()).await.is_err() {
            // Not again until the display is next turned on: waiting in vain would slow every update.
            defmt::warn!("display: no refresh to wait for");
            self.refreshing = false;
        }
        self.lane.aim(&lines);
        if self.high_speed.send(&burst).await.is_err() {
            defmt::error!("display: the serialiser stopped");
        }
    }

    /// Shows the whole picture in low-power mode. Takes about a second, but works without the serialiser: for
    /// finding out which of the two is at fault.
    pub async fn update_slowly(&mut self) {
        let lines = 0..self.frame.length();
        self.lane.aim(&lines);
        for line in lines {
            let line = self.frame.line(line);
            self.lane.send(&line);
            embassy_futures::yield_now().await;
        }
    }

    /// Shows a test picture.
    pub async fn show(&mut self, card: Card) {
        card.draw(self.frame);
        self.update(0..self.frame.length()).await;
    }

    /// Counts the refreshes in a time. They are the display's own: none come if it did not take the commands.
    pub async fn refreshes(&mut self, time: Duration) -> u16 {
        let mut count = 0_u16;
        let counting = async {
            loop {
                self.tearing.wait_for_rising_edge().await;
                count = count.saturating_add(1);
            }
        };
        match with_timeout(time, counting).await {
            Ok(()) | Err(_) => count,
        }
    }
}
