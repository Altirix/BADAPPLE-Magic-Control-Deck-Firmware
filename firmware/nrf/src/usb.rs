//! The USB keyboard and pointer, and the way in for updates. The deck uses it over a cable, the dongle for the radio link.

use deck_core::{
    keyboard::hid::{KEYBOARD_DESCRIPTOR, MediaKey, POINTER_AND_MEDIA_DESCRIPTOR, POINTER_ID, PointerReport},
    outbox::{Outbox, Report},
    update::{USB_CLASS, USB_PROTOCOL},
};
use embassy_executor::{SpawnError, Spawner};
use embassy_futures::select::{Either, select};
use embassy_nrf::{
    Peri,
    interrupt::typelevel::{Binding, CLOCK_POWER, USBD},
    peripherals,
    usb::{
        self,
        vbus_detect::{self, HardwareVbusDetect},
    },
};
use embassy_sync::{blocking_mutex::raw::CriticalSectionRawMutex, signal::Signal};
use embassy_time::{Duration, Timer, with_timeout};
use embassy_usb::{
    Builder, Handler, UsbDevice,
    class::hid::{
        Config as HidConfig, HidBootProtocol, HidProtocolMode, HidReader, HidReaderWriter, HidSubclass,
        HidWriter, ReportId, RequestHandler, State,
    },
    control::OutResponse,
    msos::{self, windows_version},
};
use static_cell::StaticCell;

use crate::{mailbox::Mailbox, update};

/// The test ids of pid.codes. They must be replaced before anyone else gets a deck.
pub const VENDOR: u16 = 0x1209;
/// The other half of them.
pub const PRODUCT: u16 = 0x0001;

/// Which request Windows uses to read what is meant for it.
const MICROSOFT_VENDOR_CODE: u8 = 0x20;
/// The name under which Windows programs find the interface for updates.
const UPDATE_INTERFACE: &str = "{4C6F1B0A-5D0E-4B51-9C0B-6E2D7A3F9A51}";

type Driver = usb::Driver<'static, HardwareVbusDetect>;

/// What the computer has not been told yet.
static MAILBOX: Mailbox = Mailbox::new();
/// The computer's caps-lock light, when it changes.
pub static CAPS_LOCK: Signal<CriticalSectionRawMutex, bool> = Signal::new();
/// Whether a computer is on the cable, when it changes. A charger is not one.
pub static CONNECTED: Signal<CriticalSectionRawMutex, bool> = Signal::new();
/// Wakes a sleeping computer.
static WAKE: Signal<CriticalSectionRawMutex, ()> = Signal::new();

/// The interrupts the USB device needs, bound to its handlers.
pub trait Interrupts:
    Binding<USBD, usb::InterruptHandler<peripherals::USBD>>
    + Binding<CLOCK_POWER, vbus_detect::InterruptHandler>
    + 'static
{
}

impl<T> Interrupts for T where
    T: Binding<USBD, usb::InterruptHandler<peripherals::USBD>>
        + Binding<CLOCK_POWER, vbus_detect::InterruptHandler>
        + 'static
{
}

/// Starts the USB device. It connects once there is 5 V on the port, and not before.
///
/// # Errors
/// When called twice.
pub fn start(
    spawner: Spawner,
    usbd: Peri<'static, peripherals::USBD>,
    irqs: impl Interrupts,
    product: &'static str,
) -> Result<(), SpawnError> {
    static CONFIGURATION: StaticCell<[u8; 256]> = StaticCell::new();
    static MICROSOFT: StaticCell<[u8; 256]> = StaticCell::new();
    static BOS: StaticCell<[u8; 64]> = StaticCell::new();
    static CONTROL: StaticCell<[u8; 64]> = StaticCell::new();
    static KEYBOARD: StaticCell<State<'static>> = StaticCell::new();
    static POINTER: StaticCell<State<'static>> = StaticCell::new();
    static WHEEL: StaticCell<Wheel> = StaticCell::new();
    static CABLE: StaticCell<Cable> = StaticCell::new();

    let driver = Driver::new(usbd, irqs, HardwareVbusDetect::new(irqs));
    let mut config = embassy_usb::Config::new(VENDOR, PRODUCT);
    config.manufacturer = Some("BadApple");
    config.product = Some(product);
    config.max_power = 500;
    config.supports_remote_wakeup = true;
    let mut builder = Builder::new(
        driver,
        config,
        CONFIGURATION.init([0; 256]),
        BOS.init([0; 64]),
        MICROSOFT.init([0; 256]),
        CONTROL.init([0; 64]),
    );
    let keyboard = HidReaderWriter::<_, 1, 8>::new(
        &mut builder,
        KEYBOARD.init(State::new()),
        HidConfig {
            report_descriptor: KEYBOARD_DESCRIPTOR,
            request_handler: None,
            poll_ms: 1,
            max_packet_size: 8,
            hid_subclass: HidSubclass::Boot,
            hid_boot_protocol: HidBootProtocol::Keyboard,
        },
    );
    let pointer = HidWriter::<_, { PointerReport::LENGTH }>::new(
        &mut builder,
        POINTER.init(State::new()),
        HidConfig {
            report_descriptor: POINTER_AND_MEDIA_DESCRIPTOR,
            request_handler: Some(WHEEL.init(Wheel)),
            poll_ms: 1,
            max_packet_size: 16,
            hid_subclass: HidSubclass::No,
            hid_boot_protocol: HidBootProtocol::None,
        },
    );
    // Windows gives the interface for updates its own general driver when it is asked like this.
    builder.msos_descriptor(windows_version::WIN8_1, MICROSOFT_VENDOR_CODE);
    let mut function = builder.function(USB_CLASS, 0, USB_PROTOCOL);
    function.msos_feature(msos::CompatibleIdFeatureDescriptor::new("WINUSB", ""));
    function.msos_feature(msos::RegistryPropertyFeatureDescriptor::new(
        "DeviceInterfaceGUIDs",
        msos::PropertyData::RegMultiSz(&[UPDATE_INTERFACE]),
    ));
    let mut interface = function.interface();
    let mut endpoints = interface.alt_setting(USB_CLASS, 0, USB_PROTOCOL, None);
    let requests = endpoints.endpoint_bulk_out(None, 64);
    let answers = endpoints.endpoint_bulk_in(None, 64);
    drop(function);
    builder.handler(CABLE.init(Cable));
    let (reader, keyboard) = keyboard.split();
    spawner.spawn(device(builder.build())?);
    spawner.spawn(lights(reader)?);
    spawner.spawn(update::carry(requests, answers)?);
    spawner.spawn(writer(keyboard, pointer)?);
    Ok(())
}

#[embassy_executor::task]
async fn device(mut device: UsbDevice<'static, Driver>) -> ! {
    loop {
        device.run_until_suspend().await;
        WAKE.reset();
        if matches!(select(device.wait_resume(), WAKE.wait()).await, Either::Second(()))
            && let Err(error) = device.remote_wakeup().await
        {
            defmt::debug!("the computer does not want to be woken: {}", error);
        }
    }
}

#[embassy_executor::task]
async fn writer(
    mut keyboard: HidWriter<'static, Driver, 8>,
    mut pointer: HidWriter<'static, Driver, { PointerReport::LENGTH }>,
) -> ! {
    loop {
        MAILBOX.wait().await;
        keyboard.ready().await;
        while let Some(report) = MAILBOX.take() {
            let write = async {
                match report {
                    Report::Keyboard(report) => keyboard.write(&report.to_bytes()).await,
                    Report::Pointer(report) => pointer.write(&report.to_bytes()).await,
                    Report::Media(key) => pointer.write(&MediaKey::report(key)).await,
                }
            };
            if !matches!(with_timeout(Duration::from_millis(100), write).await, Ok(Ok(()))) {
                MAILBOX.put_back(report);
                Timer::after_millis(20).await;
                keyboard.ready().await;
            }
        }
    }
}

/// Changes what the computer is to be told, and wakes it if it sleeps.
pub fn post(change: impl FnOnce(&mut Outbox)) {
    MAILBOX.post(change);
    WAKE.signal(());
}

#[embassy_executor::task]
async fn lights(reader: HidReader<'static, Driver, 1>) -> ! {
    reader.run(false, &mut Lights).await
}

/// Notices computers coming and going.
struct Cable;

impl Cable {
    fn connected(connected: bool) {
        // A key pressed for the last computer must not stay down on this one.
        MAILBOX.clear();
        CONNECTED.signal(connected);
    }
}

impl Handler for Cable {
    fn enabled(&mut self, _enabled: bool) {
        Self::connected(false);
    }

    fn reset(&mut self) {
        Self::connected(false);
    }

    fn configured(&mut self, configured: bool) {
        Self::connected(configured);
    }
}

/// Lets the computer ask for the wheel in parts of a notch.
struct Wheel;

/// Both wheels' switches in the pointer's feature report.
pub const FINE_WHEELS: u8 = 0b0101;

impl RequestHandler for Wheel {
    fn get_report(&mut self, id: ReportId, buffer: &mut [u8]) -> Option<usize> {
        let (ReportId::Feature(POINTER_ID), [id, switches, ..]) = (id, buffer) else { return None };
        *id = POINTER_ID;
        *switches = if MAILBOX.has_fine_wheel() { FINE_WHEELS } else { 0 };
        Some(2)
    }

    fn set_report(&mut self, id: ReportId, data: &[u8]) -> OutResponse {
        let (ReportId::Feature(POINTER_ID), [POINTER_ID, switches]) = (id, data) else {
            return OutResponse::Rejected;
        };
        MAILBOX.post(|outbox| outbox.set_fine_wheel(switches & FINE_WHEELS != 0));
        OutResponse::Accepted
    }
}

struct Lights;

impl RequestHandler for Lights {
    fn set_report(&mut self, _id: ReportId, data: &[u8]) -> OutResponse {
        if let [lights, ..] = data {
            CAPS_LOCK.signal(lights & 0b10 != 0);
        }
        OutResponse::Accepted
    }

    fn get_protocol(&self) -> HidProtocolMode {
        HidProtocolMode::Report
    }
}
