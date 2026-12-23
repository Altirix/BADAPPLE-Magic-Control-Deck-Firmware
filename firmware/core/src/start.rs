//! Starts the whole deck: the program, and the battery test, which is the program with something watching.

use deck_core::{capacity::CapacityTest, keyboard::matrix::Matrix, power::Cutoff, selftest::Model};
use embassy_executor::{SpawnError, Spawner};
use embassy_nrf::{
    Peri, peripherals,
    wdt::{self, HaltConfig, WatchdogHandle},
};
use embassy_sync::mutex::Mutex;
use fw_nrf::usb;
use static_cell::StaticCell;

use crate::{
    app,
    board::{Board, Irqs},
    i2c::{Device, SharedBus},
    keyboard, led, link,
    power::{self, Power},
    storage::{self, Storage},
    trackpad,
};

/// Ticks of the 32.768 kHz clock: 10 s.
const WATCHDOG_TICKS: u32 = 327_680;

/// Starts every task.
///
/// # Errors
/// When a task was started before.
pub async fn start(spawner: Spawner, mut board: Board, test: Option<CapacityTest>) -> Result<(), SpawnError> {
    static BUS: StaticCell<SharedBus> = StaticCell::new();

    let reset = fw_nrf::take_reset_reasons();
    defmt::info!("deck {}, reset reasons {=u32:b}", env!("CARGO_PKG_VERSION"), reset.0);

    let mut storage = Storage::new(board.flash);
    let settings = storage.load();
    if let Some(found) = settings.battery_test {
        defmt::info!(
            "the last battery test: {}, for which {} would be gentle",
            found,
            found.suggested_limits()
        );
    }
    app::start(settings);
    spawner.spawn(storage::run(storage)?);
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
        test,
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
