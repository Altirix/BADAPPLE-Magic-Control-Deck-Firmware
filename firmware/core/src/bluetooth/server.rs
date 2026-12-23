//! What a Bluetooth computer finds on the deck: a keyboard and pointer, a battery, and who made it.
#![expect(missing_docs, reason = "the macros add items without any")]
#![expect(unused_qualifications, reason = "in what the macros write")]

use deck_core::keyboard::hid::{KEYBOARD_ID, MEDIA_ID, POINTER_ID, PointerReport, REPORT_MAP};
use embassy_sync::blocking_mutex::raw::NoopRawMutex;
use trouble_host::prelude::*;

/// The dongle and a computer.
pub const CONNECTIONS: usize = 2;
/// Bytes of a pointer report, without its id.
pub const POINTER_BYTES: usize = PointerReport::LENGTH - 1;

const INPUT: u8 = 1;
const OUTPUT: u8 = 2;
const FEATURE: u8 = 3;

/// Everything there is to read, write and listen to.
#[gatt_server(connections_max = CONNECTIONS, mutex_type = NoopRawMutex)]
pub struct Server {
    pub hid: Hid,
    pub battery: Battery,
    pub device: Device,
}

/// The keyboard and the pointer. Only a paired computer may touch it.
#[gatt_service(uuid = service::HUMAN_INTERFACE_DEVICE)]
pub struct Hid {
    /// HID 1.11, no country, may wake the computer and be connected at any time.
    #[characteristic(uuid = characteristic::HID_INFORMATION, read, permissions(encrypted), value = [0x11, 0x01, 0x00, 0x03])]
    pub information: [u8; 4],
    #[characteristic(uuid = characteristic::REPORT_MAP, read, permissions(encrypted), value = REPORT_MAP)]
    pub map: [u8; REPORT_MAP.len()],
    /// The computer says here that it sleeps.
    #[characteristic(uuid = characteristic::HID_CONTROL_POINT, write_without_response, permissions(encrypted))]
    pub control: u8,
    /// Always the report protocol: the boot protocol is for a PC's set-up screens, which don't speak Bluetooth.
    #[characteristic(uuid = characteristic::PROTOCOL_MODE, read, write_without_response, permissions(encrypted), value = 1)]
    pub protocol: u8,
    #[descriptor(uuid = descriptors::REPORT_REFERENCE, read, value = [KEYBOARD_ID, INPUT])]
    #[characteristic(uuid = characteristic::REPORT, read, notify, permissions(encrypted), value = [0; 8])]
    pub keyboard: [u8; 8],
    /// The keyboard's lights, from the computer.
    #[descriptor(uuid = descriptors::REPORT_REFERENCE, read, value = [KEYBOARD_ID, OUTPUT])]
    #[characteristic(uuid = characteristic::REPORT, read, write, write_without_response, permissions(encrypted), value = 0)]
    pub lights: u8,
    #[descriptor(uuid = descriptors::REPORT_REFERENCE, read, value = [POINTER_ID, INPUT])]
    #[characteristic(uuid = characteristic::REPORT, read, notify, permissions(encrypted), value = [0; POINTER_BYTES])]
    pub pointer: [u8; POINTER_BYTES],
    /// The computer asks here for the wheel in parts of a notch.
    #[descriptor(uuid = descriptors::REPORT_REFERENCE, read, value = [POINTER_ID, FEATURE])]
    #[characteristic(uuid = characteristic::REPORT, read, write, permissions(encrypted), value = 0)]
    pub wheel: u8,
    #[descriptor(uuid = descriptors::REPORT_REFERENCE, read, value = [MEDIA_ID, INPUT])]
    #[characteristic(uuid = characteristic::REPORT, read, notify, permissions(encrypted), value = [0; 2])]
    pub media: [u8; 2],
}

/// How full the battery is.
#[gatt_service(uuid = service::BATTERY)]
pub struct Battery {
    #[characteristic(uuid = characteristic::BATTERY_LEVEL, read, notify, permissions(encrypted), value = 100)]
    pub level: u8,
}

/// Who made it.
#[gatt_service(uuid = service::DEVICE_INFORMATION)]
pub struct Device {
    #[characteristic(uuid = characteristic::MANUFACTURER_NAME_STRING, read, value = *b"BadApple")]
    pub manufacturer: [u8; 8],
    /// The same ids as on USB, then the version.
    #[characteristic(uuid = characteristic::PNP_ID, read, value = pnp_id())]
    pub pnp: [u8; 7],
}

const fn pnp_id() -> [u8; 7] {
    /// The ids are USB's.
    const FROM_USB: u8 = 2;
    let [vendor_low, vendor_high] = fw_nrf::usb::VENDOR.to_le_bytes();
    let [product_low, product_high] = fw_nrf::usb::PRODUCT.to_le_bytes();
    [FROM_USB, vendor_low, vendor_high, product_low, product_high, 0x00, 0x01]
}
