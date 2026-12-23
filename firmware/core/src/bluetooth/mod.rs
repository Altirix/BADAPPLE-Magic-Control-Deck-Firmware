//! The deck as a Bluetooth keyboard and pointer, for the dongle and for one computer at the same time.
//!
//! Each of the two is paired once and then comes back by itself. A computer proves who it is with a passkey typed on
//! the deck. The dongle has neither keys nor a display, so it can only be paired while the deck is told to.

pub mod server;

use core::{
    cell::{Cell, RefCell},
    sync::atomic::{AtomicU8, Ordering},
};

use deck_core::{
    deck::{Host, Input, Pairing},
    keyboard::hid::MediaKey,
    outbox::Report,
};
use embassy_futures::{
    join::join4,
    select::{Either3, Either4, select3, select4},
};
use embassy_sync::{
    blocking_mutex::raw::{NoopRawMutex, ThreadModeRawMutex},
    channel::Channel,
    signal::Signal,
};
use embassy_time::{Duration, Instant, Ticker, Timer, with_timeout};
use fw_nrf::{mailbox::Mailbox, usb::FINE_WHEELS};
use heapless::Vec;
use nrf_sdc::SoftdeviceController;
use serde::{Deserialize, Serialize};
use server::{CONNECTIONS, Server};
use static_cell::StaticCell;
use trouble_host::prelude::*;

use crate::app;

/// Raise this with every change to [`Bonds`] or to [`Server`]: a paired computer remembers what it found on the deck
/// and does not look again, so it must be paired again.
pub const BONDS_VERSION: u8 = 1;
/// Bytes of the record that holds [`Bonds`].
pub const BONDS_RECORD: usize = 256;

/// Told to pair with a new dongle or computer.
pub static PAIR: Signal<ThreadModeRawMutex, Host> = Signal::new();
/// The passkey typed, or `None` to give up.
pub static PASSKEY: Signal<ThreadModeRawMutex, Option<u32>> = Signal::new();
/// The pairings, when they change.
pub static SAVE_BONDS: Signal<ThreadModeRawMutex, Bonds> = Signal::new();
/// What the dongle has not been told yet.
pub static DONGLE: Mailbox = Mailbox::new();
/// What the computer has not been told yet.
pub static COMPUTER: Mailbox = Mailbox::new();
/// The battery's charge in percent.
static BATTERY: AtomicU8 = AtomicU8::new(100);
/// Links at the same time.
pub const LINKS: u8 = 2;

const NAME: &str = "Magic Control Deck";
/// How long the deck waits for a new dongle or computer.
const PAIRING_TIME: Duration = Duration::from_secs(90);
/// How long an old one has to prove that it is the one.
const PROOF_TIME: Duration = Duration::from_secs(10);
/// How often the deck shows itself. More often finds the computer sooner and takes more of the battery.
const ADVERTISING_INTERVAL: Duration = Duration::from_millis(100);
/// The company id for tests, and what the dongle looks for behind it.
const COMPANY: u16 = 0xFFFF;

type Controller = SoftdeviceController<'static>;
type Stack = trouble_host::Stack<'static, Controller, DefaultPacketPool>;
type Connection = trouble_host::connection::Connection<'static, DefaultPacketPool>;
type GattConnection<'server> = trouble_host::gatt::GattConnection<'static, 'server, DefaultPacketPool>;

/// One pairing.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Bond {
    key: BondInformation,
    /// What it asked to be told about. It does not ask again when it comes back.
    subscriptions: Vec<u8, 64>,
    /// Whether it takes the wheel in parts of a notch.
    fine_wheel: bool,
}

/// The pairings: one dongle and one computer.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Bonds {
    dongle: Option<Bond>,
    computer: Option<Bond>,
}

impl Bonds {
    const fn get(&self, host: Host) -> Option<&Bond> {
        match host {
            Host::Dongle => self.dongle.as_ref(),
            Host::Bluetooth => self.computer.as_ref(),
            Host::Usb => None,
        }
    }

    const fn slot(&mut self, host: Host) -> Option<&mut Option<Bond>> {
        match host {
            Host::Dongle => Some(&mut self.dongle),
            Host::Bluetooth => Some(&mut self.computer),
            Host::Usb => None,
        }
    }

    fn whose(&self, identity: &Identity) -> Option<Host> {
        [Host::Dongle, Host::Bluetooth]
            .into_iter()
            .find(|host| self.get(*host).is_some_and(|bond| bond.key.identity.match_identity(identity)))
    }
}

/// Keeps the battery's charge for the computers. They hear of it with the next look at the battery.
pub fn show_battery(percent: u8) {
    BATTERY.store(percent, Ordering::Relaxed);
}

/// Where to post reports for a computer.
const fn mailbox(host: Host) -> Option<&'static Mailbox> {
    match host {
        Host::Dongle => Some(&DONGLE),
        Host::Bluetooth => Some(&COMPUTER),
        Host::Usb => None,
    }
}

/// Waiting for a new dongle or computer.
#[derive(Clone, Copy, Debug)]
struct Open {
    host: Host,
    until: Instant,
}

/// What the parts of the task share.
struct Radio {
    stack: &'static Stack,
    server: &'static Server<'static>,
    bonds: RefCell<Bonds>,
    open: Cell<Option<Open>>,
    dongle_connected: Cell<bool>,
    computer_connected: Cell<bool>,
    /// Links in use, proven or not.
    links: Cell<usize>,
    /// Something that decides about advertising changed.
    changed: Signal<NoopRawMutex, ()>,
    newcomers: Channel<NoopRawMutex, Connection, CONNECTIONS>,
}

/// Runs Bluetooth for good.
#[embassy_executor::task]
pub async fn run(controller: Controller, bonds: Bonds) {
    static RESOURCES: StaticCell<HostResources<DefaultPacketPool, CONNECTIONS, 4, 1, 4>> = StaticCell::new();
    static STACK: StaticCell<Stack> = StaticCell::new();
    static SERVER: StaticCell<Server<'static>> = StaticCell::new();

    let stack: &'static Stack = STACK.init(
        trouble_host::new(controller, RESOURCES.init(HostResources::new()))
            .set_random_address(Address::random(fw_nrf::bluetooth::address()))
            .set_io_capabilities(IoCapabilities::KeyboardOnly)
            .build(),
    );
    let gap = GapConfig::Peripheral(PeripheralConfig {
        name: NAME,
        appearance: &appearance::human_interface_device::KEYBOARD,
    });
    let server = match Server::new_with_config(gap) {
        Ok(server) => SERVER.init(server),
        Err(problem) => return defmt::error!("Bluetooth: {}", problem),
    };
    let radio = Radio {
        stack,
        server,
        bonds: RefCell::new(bonds),
        open: Cell::new(None),
        dongle_connected: Cell::new(false),
        computer_connected: Cell::new(false),
        links: Cell::new(0),
        changed: Signal::new(),
        newcomers: Channel::new(),
    };
    radio.restore_keys();
    let host = async {
        let mut runner = stack.runner();
        loop {
            if let Err(error) = runner.run().await {
                defmt::error!("Bluetooth stopped: {}", defmt::Debug2Format(&error));
            }
            Timer::after_secs(1).await;
        }
    };
    join4(host, radio.advertise(), radio.serve(), radio.serve()).await;
}

impl Radio {
    const fn is_connected(&self, host: Host) -> bool {
        match host {
            Host::Dongle => self.dongle_connected.get(),
            Host::Bluetooth => self.computer_connected.get(),
            Host::Usb => false,
        }
    }

    fn set_connected(&self, host: Host, connected: bool) {
        match host {
            Host::Dongle => self.dongle_connected.set(connected),
            Host::Bluetooth => self.computer_connected.set(connected),
            Host::Usb => {}
        }
        app::handle(Input::Connected(host, connected));
    }

    /// Shows the deck to those who may connect, whenever there is one missing.
    async fn advertise(&self) -> ! {
        let mut peripheral = self.stack.peripheral();
        loop {
            self.close_when_late();
            let missing = |host| self.bonds.borrow().get(host).is_some() && !self.is_connected(host);
            let wanted = self.open.get().is_some() || missing(Host::Dongle) || missing(Host::Bluetooth);
            let accept = async {
                if !wanted || self.links.get() >= CONNECTIONS {
                    core::future::pending::<()>().await;
                }
                self.accept(&mut peripheral).await;
            };
            let late = async {
                match self.open.get() {
                    Some(open) => Timer::at(open.until).await,
                    None => core::future::pending().await,
                }
            };
            match select4(accept, PAIR.wait(), self.changed.wait(), late).await {
                Either4::Second(host) => self.open_pairing(host),
                Either4::First(()) | Either4::Third(()) | Either4::Fourth(()) => {}
            }
        }
    }

    /// Waits for someone to connect.
    async fn accept(&self, peripheral: &mut Peripheral<'static, Controller, DefaultPacketPool>) {
        let for_dongle = matches!(self.open.get(), Some(Open { host: Host::Dongle, .. }));
        let [appearance_low, appearance_high] = 0x03C1_u16.to_le_bytes();
        let mut advertisement = [0; 31];
        let mut answer = [0; 31];
        let lengths = AdStructure::encode_slice(
            &[
                AdStructure::Flags(LE_GENERAL_DISCOVERABLE | BR_EDR_NOT_SUPPORTED),
                AdStructure::Unknown { ty: 0x19, data: &[appearance_low, appearance_high] },
                // Computers list what has this service: not while the deck waits for the dongle.
                AdStructure::CompleteServiceUuids16(if for_dongle { &[] } else { &[[0x12, 0x18]] }),
                AdStructure::ManufacturerSpecificData {
                    company_identifier: COMPANY,
                    payload: &deck_core::radio::beacon(for_dongle),
                },
            ],
            &mut advertisement,
        )
        .and_then(|length| {
            let name =
                AdStructure::encode_slice(&[AdStructure::CompleteLocalName(NAME.as_bytes())], &mut answer)?;
            Ok((length, name))
        });
        let Ok((length, answer_length)) = lengths else {
            defmt::error!("Bluetooth: the advertisement is too long");
            return core::future::pending().await;
        };
        let data = Advertisement::ConnectableScannableUndirected {
            adv_data: advertisement.get(..length).unwrap_or_default(),
            scan_data: answer.get(..answer_length).unwrap_or_default(),
        };
        let parameters = AdvertisementParameters {
            interval_min: ADVERTISING_INTERVAL,
            interval_max: ADVERTISING_INTERVAL,
            ..AdvertisementParameters::default()
        };
        let connection =
            async { peripheral.advertise(&parameters, data).await?.accept().await.map_err(Into::into) };
        match connection.await {
            Ok(connection) => {
                self.links.set(self.links.get().saturating_add(1));
                self.newcomers.send(connection).await;
            }
            Err(error) => {
                let error: BleHostError<_> = error;
                defmt::warn!("Bluetooth, advertising: {}", defmt::Debug2Format(&error));
                Timer::after_secs(1).await;
            }
        }
    }

    /// Makes room for a new dongle or computer. The old one stays paired until the new one is.
    fn open_pairing(&self, host: Host) {
        if host == Host::Usb {
            return;
        }
        defmt::info!("Bluetooth: waiting for a new {}", host);
        self.stack.set_io_capabilities(match host {
            Host::Dongle => IoCapabilities::NoInputNoOutput,
            Host::Usb | Host::Bluetooth => IoCapabilities::KeyboardOnly,
        });
        self.open.set(Some(Open { host, until: Instant::now().saturating_add(PAIRING_TIME) }));
        app::handle(Input::Pairing(Some(Pairing::Open(host))));
        for connection in self.stack.connections() {
            let whose = self.bonds.borrow().whose(&connection.peer_identity());
            if whose.is_none_or(|old| old == host) {
                connection.disconnect();
            }
        }
    }

    fn close_pairing(&self) {
        if self.open.take().is_some() {
            app::handle(Input::Pairing(None));
        }
        self.changed.signal(());
    }

    fn close_when_late(&self) {
        if self.open.get().is_some_and(|open| open.until <= Instant::now()) {
            defmt::info!("Bluetooth: nobody came to pair");
            self.close_pairing();
        }
    }

    /// Looks after one connection after the other.
    async fn serve(&self) -> ! {
        loop {
            let connection = self.newcomers.receive().await;
            match connection.clone().with_attribute_server(&self.server.server) {
                Ok(gatt) => self.talk(&gatt).await,
                Err(error) => defmt::error!("Bluetooth: {}", error),
            }
            connection.disconnect();
            self.links.set(self.links.get().saturating_sub(1));
            self.changed.signal(());
        }
    }

    /// Finds out who it is, and then passes reports on until it leaves.
    async fn talk(&self, gatt: &GattConnection<'_>) {
        let connection = gatt.raw();
        let known = self.bonds.borrow().whose(&connection.peer_identity());
        let open = self.open.get();
        // The one that is about to be replaced does not get in the way of the new one, unless it is the same.
        let (host, until) = match (known, open) {
            (Some(host), Some(open)) if host != open.host => (host, None),
            (_, Some(open)) => (open.host, Some(open.until)),
            (Some(host), None) => (host, None),
            (None, None) => return,
        };
        let pairing = until.is_some();
        let Some(mailbox) = mailbox(host) else { return };
        if let Some(bond) = self.bonds.borrow().get(host).filter(|_| known.is_some())
            && let Ok(table) = ClientAttTableView::try_from_raw(&bond.subscriptions)
        {
            self.server.set_client_att_table(connection, &table);
        }
        if connection.set_bondable(pairing).is_err() || connection.request_security().is_err() {
            return;
        }
        let proof = until.unwrap_or_else(|| Instant::now().saturating_add(PROOF_TIME));
        if self.prove(gatt, host, pairing, proof).await.is_none() {
            defmt::info!("Bluetooth: {} did not prove who it is", host);
            self.restore_keys();
            if pairing && let Some(open) = self.open.get() {
                app::handle(Input::Pairing(Some(Pairing::Open(open.host))));
            }
            return;
        }
        let fine_wheel = self.has_fine_wheel(host);
        mailbox.clear();
        mailbox.post(|outbox| outbox.set_fine_wheel(fine_wheel));
        self.set_connected(host, true);
        self.changed.signal(());
        if let Err(problem) = self.pass_on(gatt, host, mailbox).await {
            defmt::info!("Bluetooth: {} is gone, {}", host, problem);
        }
        self.set_connected(host, false);
    }

    /// Waits until the connection is encrypted with the key of a pairing, old or new. `None` if that fails.
    #[expect(clippy::wildcard_enum_match_arm, reason = "the stack's other events change nothing here")]
    async fn prove(
        &self,
        gatt: &GattConnection<'_>,
        host: Host,
        pairing: bool,
        until: Instant,
    ) -> Option<()> {
        PASSKEY.reset();
        loop {
            let event = match select3(gatt.next(), PASSKEY.wait(), Timer::at(until)).await {
                Either3::First(event) => event,
                Either3::Second(Some(passkey)) => {
                    gatt.pass_key_input(passkey).ok()?;
                    continue;
                }
                Either3::Second(None) => {
                    self.close_pairing();
                    return None;
                }
                Either3::Third(()) => return None,
            };
            match event {
                GattConnectionEvent::PassKeyInput if pairing => {
                    app::handle(Input::Pairing(Some(Pairing::Passkey { typed: 0 })));
                }
                GattConnectionEvent::Encrypted { .. } | GattConnectionEvent::PairingComplete { .. }
                    if self.has_kept_key(gatt.raw(), host) =>
                {
                    // While the deck waits for a new one, the old one must not take its place.
                    return (!pairing).then_some(());
                }
                GattConnectionEvent::PairingComplete { security_level, bond } if pairing => {
                    // A computer must have shown a passkey: without one, anyone in between could listen.
                    if host == Host::Bluetooth && security_level != SecurityLevel::EncryptedAuthenticated {
                        defmt::warn!("Bluetooth: the computer asked for no passkey");
                        return None;
                    }
                    self.remember(host, bond?);
                    return Some(());
                }
                GattConnectionEvent::PairingFailed(error) => {
                    defmt::warn!("Bluetooth, pairing: {}", error);
                    return None;
                }
                GattConnectionEvent::BondLost if !pairing => {
                    defmt::warn!("Bluetooth: {} forgot the deck. Pair it again", host);
                    return None;
                }
                GattConnectionEvent::PairingComplete { .. } | GattConnectionEvent::Disconnected { .. } => {
                    return None;
                }
                event => self.answer(gatt, host, event).await,
            }
        }
    }

    /// Whether the connection is encrypted with the key kept for this one. The stack also takes a key made a moment
    /// ago by anyone who uses the same address.
    fn has_kept_key(&self, connection: &Connection, host: Host) -> bool {
        let identity = connection.peer_identity();
        let bonds = self.bonds.borrow();
        let Some(kept) = bonds.get(host).filter(|kept| kept.key.identity.match_identity(&identity)) else {
            return false;
        };
        connection.security_level().is_ok_and(|level| level.encrypted())
            && self.stack.with_bond_information(|all| {
                all.iter()
                    .find(|bond| bond.identity.match_identity(&identity))
                    .is_some_and(|bond| bond.ltk == kept.key.ltk)
            })
    }

    /// Keeps a new pairing in place of the old one.
    fn remember(&self, host: Host, key: BondInformation) {
        let mut bonds = self.bonds.borrow_mut();
        let Some(slot) = bonds.slot(host) else { return };
        *slot = Some(Bond { key, subscriptions: Vec::new(), fine_wheel: false });
        SAVE_BONDS.signal(bonds.clone());
        drop(bonds);
        self.restore_keys();
        defmt::info!("Bluetooth: paired with a new {}", host);
        self.close_pairing();
    }

    /// Gives the stack exactly the keys kept. It also keeps those of pairings that were refused.
    fn restore_keys(&self) {
        while let Some(identity) =
            self.stack.with_bond_information(|all| all.first().map(|bond| bond.identity))
        {
            if self.stack.remove_bond_information(identity).is_err() {
                break;
            }
        }
        let bonds = self.bonds.borrow();
        for bond in [&bonds.dongle, &bonds.computer].into_iter().flatten() {
            if self.stack.add_bond_information(bond.key.clone()).is_err() {
                defmt::error!("Bluetooth: no room for a pairing");
            }
        }
    }

    /// Sends reports until the connection ends.
    async fn pass_on(&self, gatt: &GattConnection<'_>, host: Host, mailbox: &Mailbox) -> Result<(), Error> {
        if host == Host::Bluetooth {
            // Fast enough for a pointer. While nothing happens the deck may sleep through 20 of them.
            let wish = RequestedConnParams {
                min_connection_interval: Duration::from_micros(7_500),
                max_connection_interval: Duration::from_millis(15),
                max_latency: 20,
                supervision_timeout: Duration::from_secs(4),
                ..RequestedConnParams::default()
            };
            if gatt.raw().update_connection_params(self.stack, &wish).await.is_err() {
                defmt::warn!("Bluetooth: the computer did not take the faster pace");
            }
        }
        let mut told = None;
        let mut battery = Ticker::every(Duration::from_secs(10));
        loop {
            match select3(gatt.next(), mailbox.wait(), battery.next()).await {
                Either3::First(GattConnectionEvent::Disconnected { .. }) => {
                    return Err(Error::Disconnected);
                }
                Either3::First(event) => self.answer(gatt, host, event).await,
                Either3::Second(()) => {
                    while let Some(report) = mailbox.take() {
                        // The connection is slow at times, but it says so when it ends.
                        if !matches!(
                            with_timeout(Duration::from_millis(500), self.send(gatt, report)).await,
                            Ok(Ok(()))
                        ) {
                            mailbox.put_back(report);
                            break;
                        }
                    }
                }
                Either3::Third(()) => {
                    let percent = BATTERY.load(Ordering::Relaxed);
                    if told != Some(percent) {
                        self.server.battery.level.notify(gatt, &percent, true).await?;
                        told = Some(percent);
                    }
                }
            }
        }
    }

    async fn send(&self, gatt: &GattConnection<'_>, report: Report) -> Result<(), Error> {
        let hid = &self.server.hid;
        // Bluetooth has the report's id beside the bytes, and not in them.
        match report {
            Report::Keyboard(report) => hid.keyboard.notify(gatt, &report.to_bytes(), true).await,
            Report::Pointer(report) => {
                let [_id, bytes @ ..] = report.to_bytes();
                hid.pointer.notify(gatt, &bytes, false).await
            }
            Report::Media(key) => {
                let [_id, bytes @ ..] = MediaKey::report(key);
                hid.media.notify(gatt, &bytes, false).await
            }
        }
    }

    /// Answers what the computer reads and writes.
    async fn answer(
        &self,
        gatt: &GattConnection<'_>,
        host: Host,
        event: GattConnectionEvent<'static, '_, DefaultPacketPool>,
    ) {
        let GattConnectionEvent::Gatt { event } = event else { return };
        let mut written = false;
        let reply = match event {
            GattEvent::Write(write) => {
                written = true;
                // Only a computer that has proven who it is gets this far with these two.
                if let Some(value) = write.with_data(|_, bytes| bytes.first().copied())
                    && self.is_connected(host)
                {
                    if write.handle() == self.server.hid.lights.handle {
                        app::handle(Input::CapsLock(host, value & 0b10 != 0));
                    } else if write.handle() == self.server.hid.wheel.handle {
                        self.set_fine_wheel(host, value & FINE_WHEELS != 0);
                    }
                }
                write.accept()
            }
            GattEvent::Read(read) => {
                if read.handle() == self.server.hid.wheel.handle {
                    // The dongle and the computer each have their own.
                    let switches = if self.has_fine_wheel(host) { FINE_WHEELS } else { 0 };
                    if self.server.set(&self.server.hid.wheel, &switches).is_err() {
                        defmt::warn!("Bluetooth: no value for the wheel");
                    }
                }
                read.accept()
            }
            GattEvent::Other(other) => other.accept(),
            GattEvent::NotAllowed(event) => event.accept(),
        };
        match reply {
            Ok(reply) => reply.send().await,
            Err(error) => defmt::warn!("Bluetooth, answering: {}", error),
        }
        if written {
            self.keep_subscriptions(gatt.raw(), host);
        }
    }

    fn has_fine_wheel(&self, host: Host) -> bool {
        self.bonds.borrow().get(host).is_some_and(|bond| bond.fine_wheel)
    }

    /// Keeps whether a computer takes the wheel in parts of a notch.
    fn set_fine_wheel(&self, host: Host, fine: bool) {
        if let Some(mailbox) = mailbox(host) {
            mailbox.post(|outbox| outbox.set_fine_wheel(fine));
        }
        let mut bonds = self.bonds.borrow_mut();
        if let Some(Some(bond)) = bonds.slot(host)
            && bond.fine_wheel != fine
        {
            bond.fine_wheel = fine;
            SAVE_BONDS.signal(bonds.clone());
        }
    }

    /// Keeps what a paired computer listens to, when that has changed.
    fn keep_subscriptions(&self, connection: &Connection, host: Host) {
        let mut bonds = self.bonds.borrow_mut();
        if bonds.whose(&connection.peer_identity()) != Some(host) {
            return;
        }
        let Some(Some(bond)) = bonds.slot(host) else { return };
        let Some(table) = self.server.get_client_att_table(connection) else { return };
        if bond.subscriptions == table.raw() {
            return;
        }
        if let Ok(subscriptions) = Vec::from_slice(table.raw()) {
            bond.subscriptions = subscriptions;
            SAVE_BONDS.signal(bonds.clone());
        }
    }
}
