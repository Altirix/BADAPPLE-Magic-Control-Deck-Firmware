//! The trackpad's controller, which on an A1990 also scans the keyboard.

use deck_core::{
    applespi::{self, Command, Event},
    keyboard::KeySet,
    pointer::Pointer,
    selftest::Model,
};
use embassy_futures::select::{Either, select};
use embassy_nrf::{
    gpio::{Input, Level, Output, OutputDrive, Pull},
    spim::{self, Spim},
};
use embassy_time::{Delay, Timer};
use fw_nrf::usb::{self, CAPS_LOCK};

use crate::{
    board::{Irqs, TrackpadPort},
    input, settings,
};

/// The controller, ready to talk to.
#[expect(missing_debug_implementations, reason = "holds peripherals, which have no state to print")]
pub struct Trackpad {
    driver: applespi::Trackpad<Spim<'static>, Output<'static>, Delay>,
    int_l: Input<'static>,
    _enable: Output<'static>,
}

/// What can go wrong talking to the trackpad.
pub type Error = applespi::Error<spim::Error>;

impl Trackpad {
    /// Takes the pins to their working levels. The trackpad's supply must be on.
    pub async fn open(port: TrackpadPort) -> Self {
        let mut config = spim::Config::default();
        config.frequency = settings::TRACKPAD_CLOCK;
        config.mode = spim::MODE_0;
        let spi = Spim::new(port.spi, Irqs, port.clock, port.miso, port.mosi, config);
        let select = Output::new(port.select_l, Level::High, OutputDrive::Standard);
        let enable = Output::new(port.enable, Level::High, OutputDrive::Standard);
        let int_l = Input::new(port.int_l, Pull::Up);
        Timer::after(settings::TRACKPAD_START).await;
        Self { driver: applespi::Trackpad::new(spi, select, Delay), int_l, _enable: enable }
    }

    /// Waits until the controller has something to say. Can be cancelled, unlike the transfers.
    pub async fn wait(&mut self) {
        self.int_l.wait_for_low().await;
    }

    /// Reads what the controller has to say.
    ///
    /// # Errors
    /// When the packet is damaged.
    pub async fn read(&mut self) -> Result<Event, Error> {
        self.driver.receive().await
    }

    /// Sends a command. Its answer comes like any other event.
    ///
    /// # Errors
    /// When the controller does not take it.
    pub async fn send(&mut self, command: Command) -> Result<(), Error> {
        self.driver.send(command).await
    }
}

/// Turns what the trackpad sends into reports for the computer.
#[embassy_executor::task]
pub async fn run(port: TrackpadPort, model: Model) -> ! {
    let mut trackpad = Trackpad::open(port).await;
    let mut pointer = Pointer::new(settings::POINTER);
    send(&mut trackpad, Command::EnableMultitouch).await;
    if model == Model::A1990 {
        send(&mut trackpad, Command::Backlight(settings::KEY_LIGHT)).await;
    }
    loop {
        // On an A2141 the keyboard's own task takes the caps-lock light.
        let caps = async {
            match model {
                Model::A1990 => CAPS_LOCK.wait().await,
                Model::A2141 => core::future::pending().await,
            }
        };
        match select(trackpad.wait(), caps).await {
            Either::First(()) => receive(&mut trackpad, &mut pointer, model).await,
            Either::Second(on) => send(&mut trackpad, Command::CapsLed(on)).await,
        }
    }
}

async fn receive(trackpad: &mut Trackpad, pointer: &mut Pointer, model: Model) {
    match trackpad.read().await {
        Ok(Event::Touches(touches)) => {
            if let Some(report) = pointer.update(&touches) {
                usb::post(|outbox| outbox.pointer(report));
            }
        }
        Ok(Event::Keys(keys)) if model == Model::A1990 => input::keyboard(keys),
        Ok(Event::Keys(_) | Event::RollOver | Event::Done | Event::Partial | Event::Identity { .. }) => {}
        Ok(Event::Other { kind }) => {
            defmt::debug!("the trackpad sent a message of unknown type {=u16:x}", kind);
        }
        Err(error) => {
            defmt::warn!("trackpad: {}", error);
            // A line stuck low must not keep the other tasks from running.
            Timer::after_millis(10).await;
        }
    }
}

/// Sends a command, a few times if the controller is still starting.
async fn send(trackpad: &mut Trackpad, command: Command) {
    for _ in 0..5 {
        match trackpad.send(command).await {
            Ok(()) => return,
            Err(error) => defmt::warn!("the trackpad did not take {}: {}", command, error),
        }
        Timer::after_millis(100).await;
    }
    // Keys held while the controller restarted would otherwise stay held.
    input::keyboard(KeySet::EMPTY);
}
