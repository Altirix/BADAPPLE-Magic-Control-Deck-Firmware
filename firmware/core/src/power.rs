//! The battery, the charger, the ports and the rails.

use deck_core::{
    bq25792::{Bq25792, Error, Measurements, Watchdog},
    ch224q::{Ch224q, Source},
    deck,
    gauge::Gauge,
    power::{self, Cutoff, Pack, StartUp},
    selftest::{Model, PowerBus},
};
use embassy_futures::select::{Either3, select3};
use embassy_nrf::{gpio::Input, pac::gpio::vals::Sense, wdt::WatchdogHandle};
use embassy_sync::{blocking_mutex::raw::CriticalSectionRawMutex, signal::Signal};
use embassy_time::{Delay, Duration, Timer, with_timeout};
use heapless::Vec;

use crate::{
    app, board,
    i2c::{Device, PdBuses, Port, SharedBus},
    led::{self, Light, Trouble},
    rails::Rails,
    settings,
};

/// Sent once, when the trackpad and the keyboard have power.
pub static READY: Signal<CriticalSectionRawMutex, Model> = Signal::new();

type BusError = <Device as embedded_hal_async::i2c::ErrorType>::Error;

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
}

/// What the task remembers from one round to the next.
#[derive(Default)]
struct Memory {
    charging: bool,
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

        if memory.cutoff.sample(cells, now.vbat_mv, status.vbus_present) {
            defmt::warn!("the battery is empty: {} mV", now.vbat_mv);
            self.switch_off(WakeOn::Charger).await;
        }

        let gauge = Gauge::new(Device::new(self.bus)).read().await.ok();
        let found = StartUp::decide(Pack::identify(cells, gauge.as_ref()), now.vbat_mv);
        defmt::debug!("{}, {}, {}", found, now, status);

        let battery = found.pack().map(|_| power::battery(cells, now, status, gauge.as_ref()));
        app::handle(deck::Input::Battery(battery));

        if memory.reversed {
            led::show(Light::Trouble(Trouble::ReversedBattery));
        } else if let Some(pack) = found.pack() {
            led::show(Light::Running);
            self.start_rails(memory, pack).await;
        } else {
            led::show(Light::Trouble(Trouble::Battery));
        }

        // The charger forgets everything when its own watchdog runs out.
        if status.watchdog_expired {
            memory.charging = false;
        }
        match found {
            StartUp::Battery(pack) if !memory.reversed => {
                if !memory.charging {
                    self.start_charging(memory, pack).await?;
                }
            }
            StartUp::Battery(_) | StartUp::NoBattery(_) | StartUp::Halt(_) => {
                self.rails.allow_charging(false);
                memory.charging = false;
                charger.set_charging(false).await?;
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
        if matches!(pack, Pack::Own(_)) {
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
            Err(reason) => {
                defmt::error!("keyboard expanders: {}", reason);
                led::show(Light::Trouble(Trouble::Keyboard));
            }
        }
    }

    async fn start_charging(&mut self, memory: &mut Memory, pack: Pack) -> Result<(), Error<BusError>> {
        let mut charger = Bq25792::new(Device::new(self.bus));
        power::configure_charger(&mut charger, pack, Watchdog::Seconds40).await?;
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
        memory.charging = true;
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
        Timer::after(Duration::from_millis(50)).await;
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
