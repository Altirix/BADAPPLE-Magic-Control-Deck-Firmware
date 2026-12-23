//! The battery, the charger, the ports and the rails.

use deck_core::{
    battery::{self, ChargeGuard, Hold, Limits, Load, LoadGuard},
    bq25792::{Bq25792, Cells, Error, Measurements, Status, Watchdog},
    capacity::{CapacityTest, Phase, Reading},
    ch224q::{Ch224q, Source},
    deck,
    gauge::{Gauge, Readings},
    keyboard::matrix::Matrix,
    power::{self, Cutoff, Pack, StartUp},
    selftest::{Model, PowerBus},
};
use embassy_futures::select::{Either3, select3};
use embassy_nrf::{gpio::Input, pac::gpio::vals::Sense, wdt::WatchdogHandle};
use embassy_sync::{blocking_mutex::raw::CriticalSectionRawMutex, signal::Signal};
use embassy_time::{Delay, Duration, Instant, Timer, with_timeout};
use heapless::Vec;

use crate::{
    app, board,
    i2c::{Device, PdBuses, Port, SharedBus},
    led::{self, Light, Trouble},
    rails::Rails,
    settings, storage, update,
};

/// Sent once, when the trackpad and the keyboard have power.
pub static READY: Signal<CriticalSectionRawMutex, Model> = Signal::new();

type BusError = <Device as embedded_hal_async::i2c::ErrorType>::Error;

/// How long the battery test's result may take to get into flash. The watchdog waits longer.
const KEEP_TIMEOUT: Duration = Duration::from_secs(5);

/// What may bring the deck back from being off.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WakeOn {
    /// A charger being plugged in.
    Charger,
    /// That, or the power button.
    ChargerOrButton,
}

/// Looks after the supply.
#[expect(missing_debug_implementations, reason = "holds peripherals, which have no state to print")]
pub struct Power {
    /// The power bus.
    pub bus: &'static SharedBus,
    /// The ports' controllers.
    pub pd: PdBuses,
    /// The switched supplies.
    pub rails: Rails,
    /// The charger's interrupt.
    pub charger_int: Input<'static>,
    /// The power button.
    pub button: Input<'static>,
    /// Reset if this task hangs.
    pub watchdog: Option<WatchdogHandle>,
    /// Already tripped when the battery was empty the last time.
    pub cutoff: Cutoff,
    /// Measures the battery's capacity along the way, if there is one.
    pub test: Option<CapacityTest>,
}

/// What the task remembers from one round to the next.
#[derive(Default)]
struct Memory {
    /// The pack, once it is known: an Apple pack whose gauge falls silent stays one.
    pack: Option<Pack>,
    /// What the charger was last set to, while it charges.
    charging: Option<(Pack, u16)>,
    /// Why it doesn't, for the log.
    hold: Option<Hold>,
    charge: ChargeGuard,
    load: LoadGuard,
    running: bool,
    reversed: bool,
    cutoff: Cutoff,
}

/// Runs [`Power`] for good.
#[embassy_executor::task]
pub async fn run(mut power: Power) -> ! {
    let mut memory = Memory { cutoff: power.cutoff, ..Memory::default() };
    loop {
        power.pet();
        if let Err(error) = power.round(&mut memory).await {
            defmt::error!("charger: {}", error);
            // It may go on alone with its own defaults, which are too much for a small pack.
            power.rails.allow_charging(false);
            memory.charging = None;
            led::show(Light::Trouble(Trouble::Charger));
        }
        power.pet();
        power.rest().await;
    }
}

impl Power {
    fn pet(&mut self) {
        if let Some(watchdog) = &mut self.watchdog {
            watchdog.pet();
        }
    }

    /// Waits for the next round, or for the charger. Switches off when the button is held.
    async fn rest(&mut self) {
        let next = Timer::after(settings::POWER_PERIOD);
        match select3(next, self.charger_int.wait_for_low(), self.button.wait_for_low()).await {
            Either3::First(()) | Either3::Second(()) => {}
            Either3::Third(()) => {
                let released = with_timeout(settings::HOLD_TO_SWITCH_OFF, self.button.wait_for_high()).await;
                if released.is_err() {
                    self.switch_off(WakeOn::ChargerOrButton).await;
                }
                // Allows an update, if one asks.
                update::PRESSED.signal(Instant::now().as_millis());
            }
        }
    }

    /// Looks at everything once, and acts on it.
    async fn round(&mut self, memory: &mut Memory) -> Result<(), Error<BusError>> {
        let mut charger = Bq25792::new(Device::new(self.bus));
        let cells = charger.cells().await?;
        let now = charger.measure(&mut Delay).await?;
        // After the measurement: a source just plugged in takes the charger a moment to accept.
        let status = charger.status().await?;

        let gauge = Gauge::new(Device::new(self.bus)).read().await.ok();
        // The pack's own alarm counts like a voltage under the limit.
        let empty = gauge.is_some_and(|gauge| gauge.alarms.stop_discharging());
        let powered = battery::runs_from_input(status.vbus_present, now, gauge.as_ref());
        if memory.cutoff.sample(cells, if empty { 0 } else { now.vbat_mv }, powered) {
            defmt::warn!("the battery is empty: {} mV", now.vbat_mv);
            self.finish_test().await;
            self.switch_off(WakeOn::Charger).await;
        }

        let pack = Pack::identify_again(memory.pack, cells, gauge.as_ref());
        memory.pack = pack.ok().or(memory.pack);
        let found = StartUp::decide(pack, now.vbat_mv);
        defmt::debug!("{}, {}, {}", found, now, status);

        let battery = found.pack().map(|_| power::battery(cells, now, status, gauge.as_ref(), memory.hold));
        app::handle(deck::Input::Battery(battery));

        if memory.reversed {
            led::show(Light::Trouble(Trouble::ReversedBattery));
        } else if let Some(pack) = found.pack() {
            self.start_rails(memory, pack).await;
            self.watch_test(&now, status, gauge.as_ref());
            led::show(if !memory.running {
                Light::Trouble(Trouble::Keyboard)
            } else if memory.hold.is_some_and(Hold::is_trouble) {
                Light::Trouble(Trouble::Charging)
            } else if self.test.is_some_and(|test| test.phase() == Phase::Full) {
                Light::Unplug
            } else {
                Light::Running
            });
        } else {
            led::show(Light::Trouble(Trouble::Battery));
        }

        // The charger forgets everything when its own watchdog runs out.
        if status.watchdog_expired {
            memory.charging = None;
        }
        match found {
            StartUp::Battery(pack) if !memory.reversed => {
                let limits = Limits::new(pack, gauge.as_ref(), &settings::OWN_PACK);
                let load = memory.load.update(cells, limits, now, gauge.as_ref(), status.vbus_present);
                self.apply_load(load).await;
                match memory.charge.update(pack, limits, gauge.as_ref(), status) {
                    Ok(ma) => {
                        memory.hold = None;
                        self.charge(memory, pack, ma).await?;
                    }
                    Err(hold) => {
                        if memory.hold.replace(hold) != Some(hold) {
                            defmt::warn!("not charging: {}", hold);
                        }
                        self.stop_charging(memory).await?;
                    }
                }
            }
            StartUp::Battery(_) | StartUp::NoBattery(_) | StartUp::Halt(_) => {
                memory.hold = None;
                self.stop_charging(memory).await?;
            }
        }
        if status.vbus_present {
            self.set_input_limits(&now).await?;
        }
        if status.vbus_present && self.source(Port::LeftA).await.is_some() {
            // A computer on left port A reaches the Touch Bar controller's USB pins, which must not see a voltage
            // while the chip is off.
            self.rails.touch_bar_on().await;
        }
        charger.feed_watchdog().await
    }

    /// Switches the rails on, the first time the battery allows it.
    async fn start_rails(&mut self, memory: &mut Memory, pack: Pack) {
        if memory.running {
            return;
        }
        // Never with three cells: an Apple pack's gauge may have missed its turn, or be plugged in later, and could
        // not answer any more. The pack would be charged without its temperature.
        if matches!(pack, Pack::Own(Cells::One | Cells::Two)) {
            self.bus.lock().await.go_fast();
        }
        self.rails.peripherals_on().await;
        self.rails.touch_bar_on().await;
        if pack.needs_haptic_boost() {
            self.rails.haptic_boost_on();
        }
        match PowerBus::scan(&mut Device::new(self.bus)).await.model() {
            Ok(model) => {
                defmt::info!("{}, {}", model, pack);
                memory.running = true;
                app::handle(deck::Input::Ready(model));
                READY.signal(model);
            }
            Err(reason) => defmt::error!("keyboard expanders: {}", reason),
        }
    }

    /// Lets the battery test see this round, and says how it goes.
    fn watch_test(&mut self, now: &Measurements, status: Status, gauge: Option<&Readings>) {
        let Some(test) = &mut self.test else { return };
        let before = test.phase();
        let phase = test.update(Reading {
            now_ms: Instant::now().as_millis(),
            draw_ma: battery::discharge_ma(*now, gauge),
            input_present: status.vbus_present,
            charge: status.charge,
            has_gauge: gauge.is_some(),
        });
        match (before, phase) {
            (Phase::Emptying(before), Phase::Emptying(so_far)) => {
                if so_far.minutes / 5 != before.minutes / 5 {
                    defmt::info!("battery test: {} so far, now at {} mV", so_far, now.vbat_mv);
                }
            }
            _ if before == phase => {}
            (_, Phase::Charging) => defmt::info!("battery test: not full any more, charging again"),
            (_, Phase::Full) => defmt::info!("battery test: full. Unplug every charger and computer now"),
            (_, Phase::Emptying(_)) => {
                defmt::info!("battery test: running down until the deck switches off. Plug nothing in");
            }
            (_, Phase::Stopped(why)) => defmt::error!("battery test: stopped without a result: {}", why),
        }
    }

    /// Keeps the battery test's result, if there is one, before the deck switches off.
    async fn finish_test(&mut self) {
        let Some(found) = self.test.as_ref().and_then(CapacityTest::finish) else { return };
        self.rails.all_off();
        defmt::info!("battery test: {}", found);
        storage::SETTINGS_KEPT.reset();
        app::handle(deck::Input::Tested(found));
        if with_timeout(KEEP_TIMEOUT, storage::SETTINGS_KEPT.wait()).await.is_err() {
            defmt::error!("the battery test's result was not kept");
        }
        self.pet();
    }

    /// Passes a change of load on, or switches off when cutting the load was not enough.
    async fn apply_load(&mut self, load: Load) {
        if load == Load::Off {
            defmt::error!("the battery is too hot, or gives too much current");
            self.switch_off(WakeOn::ChargerOrButton).await;
        }
        app::handle(deck::Input::Load(load));
    }

    async fn stop_charging(&mut self, memory: &mut Memory) -> Result<(), Error<BusError>> {
        self.rails.allow_charging(false);
        memory.charging = None;
        Bq25792::new(Device::new(self.bus)).set_charging(false).await
    }

    /// Charges with this current, from the start or by changing it.
    async fn charge(&mut self, memory: &mut Memory, pack: Pack, ma: u16) -> Result<(), Error<BusError>> {
        let mut charger = Bq25792::new(Device::new(self.bus));
        match memory.charging {
            Some(before) if before == (pack, ma) => return Ok(()),
            Some((before, _)) if before == pack => {
                charger.set_charge_current(ma).await?;
                memory.charging = Some((pack, ma));
                return Ok(());
            }
            Some(_) | None => {}
        }
        self.stop_charging(memory).await?;
        power::configure_charger(&mut charger, pack, ma, Watchdog::Seconds40).await?;
        if let Err(fault) = power::check_pack(&mut charger, &mut Delay, pack).await? {
            defmt::warn!("not charging: {}", fault);
            return Ok(());
        }
        self.rails.allow_charging(true);
        Timer::after_millis(500).await;
        let vbat_mv = charger.measure(&mut Delay).await.map(|now| now.vbat_mv);
        if vbat_mv.as_ref().map_or(true, |&mv| power::is_reversed(pack, mv)) {
            self.rails.allow_charging(false);
            charger.set_charging(false).await?;
            memory.reversed = vbat_mv.is_ok();
            defmt::error!("battery backwards, or gone: not charging");
            return Ok(());
        }
        defmt::info!("charging with up to {} mA", ma);
        memory.charging = Some((pack, ma));
        Ok(())
    }

    /// Fits the charger's input limits to what is plugged in now. It only looks once by itself, at plug-in.
    async fn set_input_limits(&mut self, now: &Measurements) -> Result<(), Error<BusError>> {
        let mut sources = Vec::<Source, 4>::new();
        for port in Port::ALL {
            sources.extend(self.source(port).await);
        }
        let mut charger = Bq25792::new(Device::new(self.bus));
        charger.set_input_voltage_limit(power::input_voltage_limit(now.vbus_mv, sources.len())).await?;
        charger.set_input_current_limit(power::input_current_limit(sources)).await
    }

    async fn source(&mut self, port: Port) -> Option<Source> {
        Ch224q::new(self.pd.port(port)).source().await.ok()
    }

    async fn switch_off(&mut self, wake: WakeOn) -> ! {
        defmt::info!("switching off");
        self.rails.all_off();
        // A button still held would start the deck again at once.
        while self.button.is_low() {
            self.pet();
            Timer::after_millis(50).await;
        }
        self.pet();
        if let Err(error) = power::park_charger(&mut Bq25792::new(Device::new(self.bus))).await {
            defmt::warn!("the charger was not told that the deck goes off: {}", error);
        }
        // The A2141's expanders keep their supply, and would keep the caps-lock light on. An A1990 has none.
        if Matrix::new(Device::new(self.bus), Device::new(self.bus)).init().await.is_err() {
            defmt::debug!("no keyboard expanders");
        }
        Timer::after(Duration::from_millis(50)).await;
        // The other tasks still ran until now.
        self.rails.all_off();
        system_off(wake)
    }
}

/// Stops the chip. It starts from the beginning when it wakes.
fn system_off(wake: WakeOn) -> ! {
    fw_nrf::remember_empty(wake == WakeOn::Charger);
    board::wake_on(
        Sense::Low,
        match wake {
            WakeOn::Charger => Sense::Disabled,
            WakeOn::ChargerOrButton => Sense::Low,
        },
    );
    embassy_nrf::power::set_system_off();
    // With a debugger attached the chip only pretends to be off, and the watchdog resets it from here.
    loop {
        cortex_m::asm::wfe();
    }
}
