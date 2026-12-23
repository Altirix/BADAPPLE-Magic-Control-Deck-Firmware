//! The control deck's program.
#![no_std]
#![no_main]

use deck_core::{keyboard::matrix::Matrix, power::Cutoff, selftest::Model, settings::Settings};
use defmt_rtt as _;
use embassy_executor::{SpawnError, Spawner};
use embassy_nrf::{
    Peri, bind_interrupts, peripherals,
    wdt::{self, HaltConfig, WatchdogHandle},
};
use embassy_sync::mutex::Mutex;
use fw_core::{
    app, bluetooth,
    board::Board,
    i2c::{Device, SharedBus},
    keyboard, led, link,
    power::{self, Power},
    storage::{self, Storage},
    trackpad,
};
use fw_nrf::{Supply, bluetooth::Role, usb};
use nrf_mpsl::{ClockInterruptHandler, HighPrioInterruptHandler, LowPrioInterruptHandler};
use panic_probe as _;
use static_cell::StaticCell;

/// Ticks of the 32.768 kHz clock: 10 s.
const WATCHDOG_TICKS: u32 = 327_680;

bind_interrupts!(
    struct Irqs {
        RADIO => HighPrioInterruptHandler;
        TIMER0 => HighPrioInterruptHandler;
        RTC0 => HighPrioInterruptHandler;
        EGU0_SWI0 => LowPrioInterruptHandler;
        CLOCK_POWER => ClockInterruptHandler, embassy_nrf::usb::vbus_detect::InterruptHandler;
        USBD => embassy_nrf::usb::InterruptHandler<peripherals::USBD>;
    }
);

#[embassy_executor::main]
async fn main(spawner: Spawner) {
    let board = Board::new(fw_nrf::start(Supply::External));
    if start(spawner, board).await.is_err() {
        defmt::error!("a task was started twice");
    }
}

async fn start(spawner: Spawner, mut board: Board) -> Result<(), SpawnError> {
    static BUS: StaticCell<SharedBus> = StaticCell::new();

    let reset = fw_nrf::take_reset_reasons();
    defmt::info!("deck {}, reset reasons {=u32:b}", env!("CARGO_PKG_VERSION"), reset.0);

    // Bluetooth owns the flash from here on, so it comes before the settings.
    match fw_nrf::bluetooth::start(spawner, board.bluetooth, Irqs, Role::Peripheral(bluetooth::LINKS)).await {
        Ok(fw_nrf::bluetooth::Bluetooth { controller, flash }) => {
            let mut storage = Storage::new(flash);
            app::start(storage.settings().await);
            let bonds = storage.bonds().await;
            spawner.spawn(storage::run(storage)?);
            spawner.spawn(bluetooth::run(controller, bonds)?);
        }
        Err(reason) => {
            defmt::error!("no Bluetooth, and the settings can't be read: {}", reason);
            app::start(Settings::default());
        }
    }
    spawner.spawn(app::clock()?);
    spawner.spawn(app::cable()?);
    spawner.spawn(led::run(board.led)?);
    usb::start(spawner, board.usb, Irqs, "Magic Control Deck")?;

    if !board.power_bus.is_idle().await {
        board.power_bus.free().await;
    }
    let bus = BUS.init(Mutex::new(board.power_bus));
    spawner.spawn(power::run(Power {
        bus,
        pd: board.pd,
        rails: board.rails,
        charger_int: board.charger_int,
        button: board.button,
        watchdog: watchdog(board.watchdog),
        cutoff: if fw_nrf::take_empty() { Cutoff::tripped() } else { Cutoff::default() },
    })?);

    let model = power::READY.wait().await;
    spawner.spawn(trackpad::run(board.trackpad, model)?);
    spawner.spawn(link::run(board.link)?);
    if model == Model::A2141 {
        spawner.spawn(keyboard::run(Matrix::new(Device::new(bus), Device::new(bus)))?);
        spawner.spawn(keyboard::light(board.key_light)?);
    }
    Ok(())
}

fn watchdog(peripheral: Peri<'static, peripherals::WDT>) -> Option<WatchdogHandle> {
    let mut config = wdt::Config::default();
    config.timeout_ticks = WATCHDOG_TICKS;
    config.action_during_debug_halt = HaltConfig::Pause;
    if let Ok((_, [handle])) = wdt::Watchdog::try_new::<_, 1>(peripheral, config) {
        Some(handle)
    } else {
        defmt::error!("the watchdog already runs with other settings");
        None
    }
}
