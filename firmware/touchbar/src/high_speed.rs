//! The display's high-speed mode, on the RP2350's HSTX serialiser.
//!
//! HSTX sends one bit each cycle of the 150 MHz system clock, with the lane's clock a quarter period behind the
//! data, as MIPI wants it: 150 Mbit/s, and about 22 ms for the whole bar. It never has to stop between lines,
//! because the frame in memory is the bit stream.
//!
//! The low-power and high-speed drivers share the lanes through resistors. While one of them works the other must
//! not load the line: the high-speed pins float in low-power mode, and the low-power pins are low in high-speed
//! mode, where their resistors belong to the divider that makes the small swing.

use core::{
    ops::Range,
    sync::atomic::{AtomicU32, Ordering, fence},
};

use cortex_m::asm::delay;
use deck_core::panel::{Burst, Checksum, HEAD_WORDS, Software};
use embassy_rp::{
    dma,
    pac::{
        self,
        clocks::vals::ClkHstxCtrlAuxsrc,
        dma::vals::{Calc, DataSize, TreqSel},
    },
};
use embassy_time::{Duration, Timer};

use crate::board::{CLOCK_HIGH, CLOCK_LOW, DATA_HIGH, DISPLAY_CHANNEL, NEGATIVE_LOW, POSITIVE_LOW};

/// The pin functions.
const FUNCTION_HSTX: u8 = 0;
const FUNCTION_GPIO: u8 = 5;
/// How long before the end of a burst the processor stops doing other things. The end needs exact timing.
const LEAD_US: u64 = 40;
/// How often the end of a burst looks for progress before it gives up: a few milliseconds.
const PATIENCE: u32 = 100_000;
/// Bytes to try the checksum hardware on, away from the start of a word like most lines.
const TRIAL: ([u32; 3], Range<usize>) = ([0x3231_00FF, 0x3635_3433, 0xFF39_3837], 2..11);

/// Where the bytes go that the DMA only reads for their checksum.
static NOWHERE: AtomicU32 = AtomicU32::new(0);

/// The high-speed transmitter.
#[expect(missing_debug_implementations, reason = "holds peripherals, which have no state to print")]
pub struct HighSpeed {
    channel: dma::Channel<'static>,
    /// The checksum hardware agrees with the software.
    fast: bool,
}

/// The serialiser stopped in the middle of a picture.
#[derive(Clone, Copy, Debug, PartialEq, Eq, defmt::Format)]
pub struct Stalled;

impl HighSpeed {
    /// Starts the serialiser's clock. The pins stay as they are until there is something to send.
    #[must_use]
    pub fn new(channel: dma::Channel<'static>) -> Self {
        let clocks = pac::CLOCKS;
        clocks.clk_hstx_ctrl().write(|clock| clock.set_auxsrc(ClkHstxCtrlAuxsrc::CLK_SYS));
        clocks.clk_hstx_div().write(|divider| divider.set_int(1));
        clocks.clk_hstx_ctrl().modify(|clock| clock.set_enable(true));
        let mut this = Self { channel, fast: true };
        let (words, bytes) = TRIAL;
        this.fast = this.sniff(&words, &bytes) == Some(Software.checksum(&words, bytes));
        if !this.fast {
            defmt::error!("display: the checksum hardware is wrong, using the slow way");
        }
        this
    }

    /// Lets the DMA read the bytes and its sniffer add them up: a byte a cycle or so, where the processor takes
    /// about 30. `None` if the bytes are not all there, or the DMA did not finish.
    fn sniff(&self, words: &[u32], bytes: &Range<usize>) -> Option<u16> {
        if bytes.end > size_of_val(words) {
            return None;
        }
        let count = u32::try_from(bytes.len()).ok()?;
        let from = words.as_ptr().wrapping_byte_add(bytes.start).expose_provenance();
        let (dma, channel) = (pac::DMA, self.channel.regs());
        dma.sniff_data().write_value(0xFFFF);
        dma.sniff_ctrl().write(|sniffer| {
            sniffer.set_dmach(DISPLAY_CHANNEL);
            sniffer.set_calc(Calc::CRC16R);
            sniffer.set_en(true);
        });
        channel.read_addr().write_value(u32::try_from(from).ok()?);
        channel.write_addr().write_value(u32::try_from(NOWHERE.as_ptr().expose_provenance()).ok()?);
        channel.trans_count().write(|transfers| transfers.set_count(count));
        // The pixels must be in memory before the DMA reads them.
        fence(Ordering::SeqCst);
        channel.ctrl_trig().write(|control| {
            control.set_data_size(DataSize::SIZE_BYTE);
            control.set_incr_read(true);
            control.set_treq_sel(TreqSel::PERMANENT);
            control.set_chain_to(DISPLAY_CHANNEL); // To itself: to none
            control.set_irq_quiet(true);
            control.set_sniff_en(true);
            control.set_en(true);
        });
        let mut patience = PATIENCE;
        while channel.ctrl_trig().read().busy() {
            patience = patience.checked_sub(1)?;
        }
        // The data goes in low bit first, but the sum is kept high bit first.
        let [low, high, ..] = dma.sniff_data().read().to_le_bytes();
        Some(u16::from_le_bytes([low, high]).reverse_bits())
    }

    /// Sends a burst. The lanes must be at rest, and are again afterwards, also when this fails. Must not be
    /// cancelled.
    ///
    /// # Errors
    /// [`Stalled`], when the burst did not end.
    pub async fn send(&mut self, burst: &Burst<'_>) -> Result<(), Stalled> {
        configure();
        let fifo = pac::HSTX_FIFO.fifo();
        for word in burst.head {
            fifo.write_value(word);
        }
        let registers = self.channel.regs();
        #[expect(unsafe_code, reason = "the DMA driver leaves it to its user that the addresses are good")]
        // SAFETY: the body is borrowed until after the transfer has ended or was stopped by its drop. The FIFO
        // is a register that takes whole words and paces the transfer with this request signal.
        let body = unsafe { self.channel.write(burst.body, fifo.as_ptr(), TreqSel::HSTX, false) };

        critical_section::with(|_| begin());
        // A word is 32 bits at 150 Mbit/s: 16/75 of a microsecond.
        let words = u64::try_from(burst.body.len().saturating_add(HEAD_WORDS)).unwrap_or(0);
        Timer::after(Duration::from_micros((words.saturating_mul(16) / 75).saturating_sub(LEAD_US))).await;
        let ended = critical_section::with(|_| end(registers, &burst.tail));
        drop(body);
        if ended { Ok(()) } else { Err(Stalled) }
    }
}

impl Checksum for HighSpeed {
    fn checksum(&mut self, words: &[u32], bytes: Range<usize>) -> u16 {
        let sum = if self.fast { self.sniff(words, &bytes) } else { None };
        sum.unwrap_or_else(|| Software.checksum(words, bytes))
    }
}

/// Puts the serialiser into its first state, with nothing in its FIFO.
fn configure() {
    critical_section::with(|_| {
        pac::RESETS.reset().modify(|reset| reset.set_hstx(true));
        pac::RESETS.reset().modify(|reset| reset.set_hstx(false));
    });
    while !pac::RESETS.reset_done().read().hstx() {}
    let hstx = pac::HSTX_CTRL;
    // The first two outputs are the clock's wires and the next two the data's. Bit 0 of the shift register goes
    // out, which is what `sel_p` and `sel_n` say when they are left at zero.
    for (output, clock, inverted) in [(0, true, false), (1, true, true), (2, false, false), (3, false, true)]
    {
        hstx.bit(output).write(|bit| {
            bit.set_clk(clock);
            bit.set_inv(inverted);
        });
    }
    hstx.csr().write(|csr| {
        csr.set_shift(1);
        csr.set_n_shifts(0); // 32
        csr.set_clkdiv(2); // An edge of the clock for every bit,
        csr.set_clkphase(1); // in the middle of it.
    });
}

/// Gives two neighbouring pins to one of their functions. As GPIO they float.
#[expect(clippy::inline_always, reason = "it must be in RAM with its callers")]
#[inline(always)]
fn connect(pins: [usize; 2], function: u8) {
    let [positive, negative] = pins;
    pac::IO_BANK0.gpio(positive).ctrl().write(|control| control.set_funcsel(function));
    pac::IO_BANK0.gpio(negative).ctrl().write(|control| control.set_funcsel(function));
}

/// Takes both lanes from rest to high-speed mode and starts the serialiser. Its first 220 bits are zeros: 1.4 µs
/// for the data lane to change over.
///
/// The waits are the D-PHY's, at 150 cycles a microsecond. `delay(n)` counts to `n + 1`, and each count takes this
/// core two or three cycles; the two steps that also have a longest time are set for both. In the flash an instruction can take a microsecond to
/// arrive, so this runs from RAM.
#[expect(unsafe_code, reason = "the only way to place a function in RAM")]
// SAFETY: the start-up code copies `.data` to RAM before `main`, and that memory can be executed.
#[unsafe(link_section = ".data.begin")]
#[inline(never)]
fn begin() {
    let low_power = pac::SIO.gpio_out(0);
    // The clock lane. Both its low-power wires are on one pin, so it leaves out the step LP-01.
    low_power.value_clr().write_value(CLOCK_LOW);
    delay(2); // 38 to 95 ns, with the change below: 6 to 9 cycles and the write
    // Until it starts, the serialiser holds the clock low: that is HS-0.
    connect(CLOCK_HIGH, FUNCTION_HSTX);
    delay(50); // At least 300 ns, with the step before
    pac::HSTX_CTRL.csr().modify(|csr| csr.set_en(true));
    delay(8); // At least 8 bits of clock before the data lane moves
    low_power.value_clr().write_value(POSITIVE_LOW); // LP-01
    delay(8); // At least 50 ns
    low_power.value_clr().write_value(NEGATIVE_LOW); // LP-00
    delay(4); // 67 to 125 ns: 10 to 15 cycles and the write
    connect(DATA_HIGH, FUNCTION_HSTX); // HS-0, from the zeros
}

/// Waits for the end of the body, adds the tail and takes both lanes back to rest. False if the serialiser
/// stopped.
#[expect(unsafe_code, reason = "the only way to place a function in RAM")]
// SAFETY: as for `begin`.
#[unsafe(link_section = ".data.end")]
#[inline(never)]
fn end(body: pac::dma::Channel, tail: &[u32]) -> bool {
    let fifo = pac::HSTX_FIFO;
    let mut patience = PATIENCE;
    while body.ctrl_trig().read().busy() && patience > 0 {
        patience = patience.saturating_sub(1);
    }
    for word in tail {
        while fifo.stat().read().full() && patience > 0 {
            patience = patience.saturating_sub(1);
        }
        fifo.fifo().write_value(*word);
    }
    // The FIFO holds eight words, one is on its way out, and the tail ends with ten that only hold the lane:
    // the data is out, and the lane was held for one word, 213 ns.
    let low_power = pac::SIO.gpio_out(0);
    connect(DATA_HIGH, FUNCTION_GPIO);
    low_power.value_set().write_value(POSITIVE_LOW | NEGATIVE_LOW); // LP-11
    // The clock runs on for the words left, more than the 60 ns and 52 bits it must.
    while !fifo.stat().read().empty() && patience > 0 {
        patience = patience.saturating_sub(1);
    }
    // The last word, then the clock stands at HS-0 for at least 60 ns.
    delay(80);
    connect(CLOCK_HIGH, FUNCTION_GPIO);
    low_power.value_set().write_value(CLOCK_LOW);
    pac::HSTX_CTRL.csr().modify(|csr| csr.set_en(false));
    patience > 0
}
