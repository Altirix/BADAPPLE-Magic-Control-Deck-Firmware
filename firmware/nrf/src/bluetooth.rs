//! Nordic's Bluetooth controller: the lower half of Bluetooth, which owns the radio.
//!
//! While it runs, the flash and the crystal are only used through it, and no other interrupt may have its priority.

use deck_core::selftest::Reason;
use embassy_embedded_hal::flash::partition::Partition;
use embassy_executor::Spawner;
use embassy_futures::select::{Either, select};
use embassy_nrf::{Peri, interrupt, pac, peripherals, rng::Rng};
use embassy_sync::{blocking_mutex::raw::NoopRawMutex, mutex::Mutex};
use nrf_mpsl::{
    ClockInterruptHandler, Flash, HighPrioInterruptHandler, LowPrioInterruptHandler,
    MultiprotocolServiceLayer, SessionMem, raw,
};
use nrf_sdc::{Builder, Mem, SoftdeviceController};
use static_cell::StaticCell;

/// Memory for the controller. Two links as a peripheral, or one as a central with a scanner, take less than 4 KB; the
/// controller logs the exact number when it starts.
const MEMORY: usize = 4_096;

/// Everything the controller uses.
#[expect(missing_debug_implementations, reason = "holds peripherals, which have no state to print")]
#[expect(missing_docs, reason = "each field is the peripheral of its name")]
pub struct Parts {
    pub rtc0: Peri<'static, peripherals::RTC0>,
    pub timer0: Peri<'static, peripherals::TIMER0>,
    pub temp: Peri<'static, peripherals::TEMP>,
    pub rng: Peri<'static, peripherals::RNG>,
    pub flash: Peri<'static, peripherals::NVMC>,
    pub ppi_17: Peri<'static, peripherals::PPI_CH17>,
    pub ppi_18: Peri<'static, peripherals::PPI_CH18>,
    pub ppi_19: Peri<'static, peripherals::PPI_CH19>,
    pub ppi_20: Peri<'static, peripherals::PPI_CH20>,
    pub ppi_21: Peri<'static, peripherals::PPI_CH21>,
    pub ppi_22: Peri<'static, peripherals::PPI_CH22>,
    pub ppi_23: Peri<'static, peripherals::PPI_CH23>,
    pub ppi_24: Peri<'static, peripherals::PPI_CH24>,
    pub ppi_25: Peri<'static, peripherals::PPI_CH25>,
    pub ppi_26: Peri<'static, peripherals::PPI_CH26>,
    pub ppi_27: Peri<'static, peripherals::PPI_CH27>,
    pub ppi_28: Peri<'static, peripherals::PPI_CH28>,
    pub ppi_29: Peri<'static, peripherals::PPI_CH29>,
    pub ppi_30: Peri<'static, peripherals::PPI_CH30>,
    pub ppi_31: Peri<'static, peripherals::PPI_CH31>,
}

/// Takes the controller's [`Parts`] out of the chip's peripherals.
#[macro_export]
macro_rules! bluetooth_parts {
    ($p:ident) => {
        $crate::bluetooth::Parts {
            rtc0: $p.RTC0,
            timer0: $p.TIMER0,
            temp: $p.TEMP,
            rng: $p.RNG,
            flash: $p.NVMC,
            ppi_17: $p.PPI_CH17,
            ppi_18: $p.PPI_CH18,
            ppi_19: $p.PPI_CH19,
            ppi_20: $p.PPI_CH20,
            ppi_21: $p.PPI_CH21,
            ppi_22: $p.PPI_CH22,
            ppi_23: $p.PPI_CH23,
            ppi_24: $p.PPI_CH24,
            ppi_25: $p.PPI_CH25,
            ppi_26: $p.PPI_CH26,
            ppi_27: $p.PPI_CH27,
            ppi_28: $p.PPI_CH28,
            ppi_29: $p.PPI_CH29,
            ppi_30: $p.PPI_CH30,
            ppi_31: $p.PPI_CH31,
        }
    };
}

/// Binds the interrupts of [`start`] and [`crate::usb::start`] to a struct of this name. Each program does this for
/// itself: the self-tests bind some of the same interrupts to something else.
#[macro_export]
macro_rules! bind_radio_and_usb {
    ($name:ident) => {
        ::embassy_nrf::bind_interrupts!(
            struct $name {
                RADIO => ::nrf_mpsl::HighPrioInterruptHandler;
                TIMER0 => ::nrf_mpsl::HighPrioInterruptHandler;
                RTC0 => ::nrf_mpsl::HighPrioInterruptHandler;
                EGU0_SWI0 => ::nrf_mpsl::LowPrioInterruptHandler;
                CLOCK_POWER => ::nrf_mpsl::ClockInterruptHandler,
                    ::embassy_nrf::usb::vbus_detect::InterruptHandler;
                USBD => ::embassy_nrf::usb::InterruptHandler<::embassy_nrf::peripherals::USBD>;
            }
        );
    };
}

/// Which end of a link this chip is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, defmt::Format)]
pub enum Role {
    /// The deck: others connect to it, up to this many.
    Peripheral(u8),
    /// The dongle: it looks for the deck and connects.
    Central,
}

/// The interrupts the controller needs, bound to its handlers.
pub trait Interrupts:
    interrupt::typelevel::Binding<interrupt::typelevel::EGU0_SWI0, LowPrioInterruptHandler>
    + interrupt::typelevel::Binding<interrupt::typelevel::RADIO, HighPrioInterruptHandler>
    + interrupt::typelevel::Binding<interrupt::typelevel::TIMER0, HighPrioInterruptHandler>
    + interrupt::typelevel::Binding<interrupt::typelevel::RTC0, HighPrioInterruptHandler>
    + interrupt::typelevel::Binding<interrupt::typelevel::CLOCK_POWER, ClockInterruptHandler>
{
}

impl<T> Interrupts for T where
    T: interrupt::typelevel::Binding<interrupt::typelevel::EGU0_SWI0, LowPrioInterruptHandler>
        + interrupt::typelevel::Binding<interrupt::typelevel::RADIO, HighPrioInterruptHandler>
        + interrupt::typelevel::Binding<interrupt::typelevel::TIMER0, HighPrioInterruptHandler>
        + interrupt::typelevel::Binding<interrupt::typelevel::RTC0, HighPrioInterruptHandler>
        + interrupt::typelevel::Binding<interrupt::typelevel::CLOCK_POWER, ClockInterruptHandler>
{
}

/// The chip's flash, for more than one task.
pub type SharedFlash = Mutex<NoopRawMutex, Flash<'static>>;
/// The same, or a part of it, as each of them has it.
pub type FlashPart = Partition<'static, NoopRawMutex, Flash<'static>>;

/// The controller, running.
#[expect(missing_debug_implementations, reason = "holds peripherals, which have no state to print")]
pub struct Bluetooth {
    /// Takes commands from the host half.
    pub controller: SoftdeviceController<'static>,
    /// The chip's flash, written in the gaps between the radio's appointments.
    pub flash: &'static SharedFlash,
}

/// Starts the controller. The crystal stays on from here: USB needs it, and the pointer has no patience for its start.
///
/// # Errors
/// When the controller refuses. The log says why.
pub async fn start(
    spawner: Spawner,
    parts: Parts,
    irqs: impl Interrupts,
    role: Role,
) -> Result<Bluetooth, Reason> {
    static LAYER: StaticCell<MultiprotocolServiceLayer<'static>> = StaticCell::new();
    static SESSIONS: StaticCell<SessionMem<1>> = StaticCell::new();
    static MEM: StaticCell<Mem<MEMORY>> = StaticCell::new();
    static FLASH: StaticCell<SharedFlash> = StaticCell::new();
    static RNG: StaticCell<Rng<'static, embassy_nrf::mode::Blocking>> = StaticCell::new();

    let refused = |step: &'static str| {
        move |error: nrf_mpsl::Error| {
            defmt::error!("Bluetooth, {}: {}", step, error);
            Reason::PartFault
        }
    };
    let clock = raw::mpsl_clock_lfclk_cfg_t {
        source: narrow(raw::MPSL_CLOCK_LF_SRC_RC),
        rc_ctiv: narrow(raw::MPSL_RECOMMENDED_RC_CTIV),
        rc_temp_ctiv: narrow(raw::MPSL_RECOMMENDED_RC_TEMP_CTIV),
        accuracy_ppm: 500,
        skip_wait_lfclk_started: false,
    };
    let peripherals = nrf_mpsl::Peripherals::new(
        parts.rtc0,
        parts.timer0,
        parts.temp,
        parts.ppi_19,
        parts.ppi_30,
        parts.ppi_31,
    );
    let layer = MultiprotocolServiceLayer::with_timeslots::<interrupt::typelevel::EGU0_SWI0, _, 1>(
        peripherals,
        irqs,
        clock,
        SESSIONS.init(SessionMem::new()),
    )
    .map_err(refused("the radio's scheduler"))?;
    let layer: &'static _ = LAYER.init(layer);

    let crystal = match select(layer.run(), layer.request_hfclk()).await {
        Either::First(never) => never,
        Either::Second(crystal) => crystal.map_err(refused("the crystal"))?,
    };
    spawner.spawn(run(layer, crystal).map_err(|_| Reason::PartFault)?);

    let builder = Builder::new()
        .and_then(|builder| match role {
            Role::Peripheral(links) => builder.support_adv().support_peripheral().peripheral_count(links),
            Role::Central => builder.support_scan().support_central().central_count(1),
        })
        .map_err(refused("its settings"))?;
    let peripherals = nrf_sdc::Peripherals::new(
        parts.ppi_17,
        parts.ppi_18,
        parts.ppi_20,
        parts.ppi_21,
        parts.ppi_22,
        parts.ppi_23,
        parts.ppi_24,
        parts.ppi_25,
        parts.ppi_26,
        parts.ppi_27,
        parts.ppi_28,
        parts.ppi_29,
    );
    let rng = RNG.init(Rng::new_blocking(parts.rng));
    let controller =
        builder.build(peripherals, rng, layer, MEM.init(Mem::new())).map_err(refused("the controller"))?;
    let flash = FLASH.init(Mutex::new(Flash::take(layer, parts.flash)));
    Ok(Bluetooth { controller, flash })
}

/// The constants are small, but of a wider type than the settings.
fn narrow(constant: u32) -> u8 {
    u8::try_from(constant).unwrap_or(u8::MAX)
}

#[embassy_executor::task]
async fn run(layer: &'static MultiprotocolServiceLayer<'static>, crystal: nrf_mpsl::Hfclk) -> ! {
    // Dropping it would stop the crystal.
    let _crystal = crystal;
    layer.run().await
}

/// This chip's Bluetooth address, which never changes.
#[must_use]
pub fn address() -> [u8; 6] {
    let mut address = [0; 6];
    let low = pac::FICR.deviceaddr(0).read().to_le_bytes();
    let high = pac::FICR.deviceaddr(1).read().to_le_bytes();
    for (byte, value) in address.iter_mut().zip(low.into_iter().chain(high)) {
        *byte = value;
    }
    let [.., last] = &mut address;
    // A static random address has its top two bits set.
    *last |= 0xC0;
    address
}
