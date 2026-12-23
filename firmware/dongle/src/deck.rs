//! The radio link to the deck. The dongle takes the part of a computer that the deck is paired with over Bluetooth,
//! and passes on what it hears over USB.
//!
//! It has no button and no display, so plugging it in is the consent: for a minute after that it pairs with a deck
//! that waits for a new dongle.

use core::cell::{Cell, RefCell};

use deck_core::{
    keyboard::hid::{KEYBOARD_ID, KeyboardReport, MEDIA_ID, POINTER_ID, PointerReport},
    outbox::Report,
    radio::{self, Meeting},
    store::Store,
};
use embassy_futures::select::{Either, Either3, select, select3};
use embassy_sync::{
    blocking_mutex::raw::{NoopRawMutex, ThreadModeRawMutex},
    signal::Signal,
};
use embassy_time::{Duration, Instant, Timer, with_timeout};
use fw_nrf::{
    bluetooth::{Bluetooth, FlashPart},
    usb::{self, CAPS_LOCK, CONNECTED, FINE_WHEELS},
};
use nrf_sdc::SoftdeviceController;
use static_cell::StaticCell;
use trouble_host::{advertise::AdStructure, prelude::*};

/// What the dongle is doing, for the LED.
#[derive(Clone, Copy, Debug, PartialEq, Eq, defmt::Format)]
pub enum Status {
    /// No computer listens.
    Idle,
    /// Looking for the deck.
    Searching,
    /// The same, and a new deck would do.
    Open,
    /// The deck is there.
    Linked,
}

/// What the dongle is doing, when that changes.
pub static STATUS: Signal<ThreadModeRawMutex, Status> = Signal::new();

/// The pairing: the last two pages, which `memory.x` keeps free.
const BOND: Store<BondInformation, 128> = Store::new(0x000F_E000, 1);
/// How long a new deck can come after the dongle was plugged in.
const OPEN_TIME: Duration = Duration::from_secs(60);
/// How long the deck has to connect, to prove who it is and to say what it offers.
const PATIENCE: Duration = Duration::from_secs(10);
/// What HID calls the kinds of reports.
const INPUT: u8 = 1;
const OUTPUT: u8 = 2;
const FEATURE: u8 = 3;

type Controller = SoftdeviceController<'static>;
type Stack = trouble_host::Stack<'static, Controller, DefaultPacketPool>;
type Connection = trouble_host::connection::Connection<'static, DefaultPacketPool>;
type Client = GattClient<'static, Controller, DefaultPacketPool, 1>;
type Problem = BleHostError<nrf_sdc::Error>;

struct Dongle {
    stack: &'static Stack,
    bond: RefCell<Option<BondInformation>>,
    open_until: Instant,
    /// A deck heard while looking for one.
    heard: Signal<NoopRawMutex, (Address, Meeting)>,
    caps_lock: Cell<bool>,
    held: Cell<Held>,
}

/// What the deck holds down on the computer.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct Held {
    keys: bool,
    media: bool,
    buttons: bool,
}

/// Where the deck keeps its reports.
#[derive(Default)]
struct Reports {
    keyboard: u16,
    pointer: u16,
    media: u16,
    lights: u16,
    wheel: u16,
}

/// Looks for the deck, and passes on what it sends, whenever a computer listens.
#[embassy_executor::task]
pub async fn run(bluetooth: Bluetooth) {
    static RESOURCES: StaticCell<HostResources<DefaultPacketPool, 1, 3, 1, 2>> = StaticCell::new();
    static STACK: StaticCell<Stack> = StaticCell::new();

    let Bluetooth { controller, flash } = bluetooth;
    let mut flash = fw_nrf::update::all_of(flash);
    let bond = match BOND.load(&mut flash).await {
        Ok(bond) => bond,
        Err(error) => {
            defmt::error!("reading the pairing: {}", error);
            None
        }
    };
    let stack: &'static Stack = STACK.init(
        trouble_host::new(controller, RESOURCES.init(HostResources::new()))
            .set_random_address(Address::random(fw_nrf::bluetooth::address()))
            .set_io_capabilities(IoCapabilities::NoInputNoOutput)
            .build(),
    );
    let dongle = Dongle {
        stack,
        bond: RefCell::new(bond),
        open_until: Instant::now().saturating_add(OPEN_TIME),
        heard: Signal::new(),
        caps_lock: Cell::new(false),
        held: Cell::new(Held::default()),
    };
    dongle.restore_key();
    let dongle = &dongle;
    let host = async {
        let mut runner = stack.runner();
        loop {
            if let Err(error) = runner.run_with_handler(dongle).await {
                defmt::error!("Bluetooth stopped: {}", defmt::Debug2Format(&error));
            }
            Timer::after_secs(1).await;
        }
    };
    let link = async {
        loop {
            STATUS.signal(Status::Idle);
            while !CONNECTED.wait().await {}
            let gone = async { while CONNECTED.wait().await {} };
            dongle.held.take();
            // Without a computer the deck must not find the dongle: it would send its keys nowhere.
            select(gone, dongle.serve(&mut flash)).await;
        }
    };
    select(host, link).await;
}

/// Hears the decks around while the dongle looks for one.
impl EventHandler for Dongle {
    fn on_adv_reports(&self, reports: LeAdvReportsIter<'_>) {
        for report in reports.flatten() {
            let beacon = AdStructure::decode(report.data).flatten().find_map(|part| {
                if let AdStructure::ManufacturerSpecificData { company_identifier: radio::COMPANY, payload } =
                    part
                {
                    Some(payload)
                } else {
                    None
                }
            });
            let address = Address::new(report.addr_kind, report.addr);
            let is_own =
                self.bond.borrow().as_ref().is_some_and(|bond| bond.identity.match_address(&address));
            if let Some(meeting) = beacon.and_then(|beacon| Meeting::decide(beacon, is_own, self.is_open())) {
                self.heard.signal((address, meeting));
            }
        }
    }
}

impl Dongle {
    /// Whether a new deck may come.
    fn is_open(&self) -> bool {
        self.bond.borrow().is_none() || Instant::now() < self.open_until
    }

    /// Finds the deck and stays with it, again and again.
    async fn serve(&self, flash: &mut FlashPart) -> ! {
        let mut central = self.stack.central();
        loop {
            STATUS.signal(if self.is_open() { Status::Open } else { Status::Searching });
            match self.meet(&mut central, flash).await {
                Ok(()) => {}
                Err(problem) => defmt::warn!("the deck: {}", defmt::Debug2Format(&problem)),
            }
            self.release();
            self.restore_key();
            Timer::after_millis(200).await;
        }
    }

    /// One meeting with the deck, from finding it until it leaves.
    async fn meet(
        &self,
        central: &mut Central<'static, Controller, DefaultPacketPool>,
        flash: &mut FlashPart,
    ) -> Result<(), Problem> {
        let (address, meeting) = self.look(central).await?;
        defmt::info!("found a deck: {}", meeting);
        let config = ConnectConfig {
            scan_config: ScanConfig { filter_accept_list: &[address], ..scan() },
            connect_params: pace(0),
        };
        let connection =
            with_timeout(PATIENCE, central.connect(&config)).await.map_err(|_| Error::Timeout)??;
        let pairing = meeting == Meeting::New;
        connection.set_bondable(pairing)?;
        connection.request_security()?;
        let key =
            with_timeout(PATIENCE, self.prove(&connection, pairing)).await.map_err(|_| Error::Timeout)??;
        if let Some(key) = key {
            if let Err(error) = BOND.save(flash, &key).await {
                defmt::error!("keeping the pairing: {}", error);
            }
            self.bond.replace(Some(key));
            defmt::info!("paired with a new deck");
        }

        let client = Client::new(self.stack, &connection).await?;
        // The answers to its questions arrive through this task, too.
        match select(client.task(), self.talk(&client, &connection)).await {
            Either::First(result) | Either::Second(result) => result,
        }
    }

    /// Listens until the right deck is heard.
    async fn look(
        &self,
        central: &mut Central<'static, Controller, DefaultPacketPool>,
    ) -> Result<(Address, Meeting), Problem> {
        self.heard.reset();
        let mut scanner = Scanner::new(central);
        let _session = scanner.scan(&scan()).await?;
        let closes = async {
            if self.bond.borrow().is_some() {
                Timer::at(self.open_until).await;
                STATUS.signal(Status::Searching);
            }
            core::future::pending::<()>().await;
        };
        match select(self.heard.wait(), closes).await {
            Either::First(found) => Ok(found),
            Either::Second(()) => Err(Error::Timeout.into()),
        }
    }

    /// Waits until the link is encrypted with the deck's key. Returns the key if it is a new one.
    #[expect(clippy::wildcard_enum_match_arm, reason = "the stack's other events change nothing here")]
    async fn prove(&self, connection: &Connection, pairing: bool) -> Result<Option<BondInformation>, Error> {
        loop {
            match connection.next().await {
                ConnectionEvent::PairingComplete { bond, .. } if pairing => {
                    return bond.map(Some).ok_or(Error::InvalidState);
                }
                ConnectionEvent::PairingComplete { .. } | ConnectionEvent::Encrypted { .. } if !pairing => {
                    return if self.has_kept_key(connection) { Ok(None) } else { Err(Error::InvalidState) };
                }
                ConnectionEvent::BondLost if !pairing => return Err(Error::NotFound),
                ConnectionEvent::PairingFailed(error) => return Err(error),
                ConnectionEvent::Disconnected { .. } => return Err(Error::Disconnected),
                _ => {}
            }
        }
    }

    /// Whether the link is encrypted with the key kept, and not with one made just now by someone else.
    fn has_kept_key(&self, connection: &Connection) -> bool {
        let identity = connection.peer_identity();
        connection.security_level().is_ok_and(|level| level.encrypted())
            && self.bond.borrow().as_ref().is_some_and(|kept| {
                self.stack.with_bond_information(|all| {
                    all.iter()
                        .find(|bond| bond.identity.match_identity(&identity))
                        .is_some_and(|bond| bond.ltk == kept.ltk)
                })
            })
    }

    /// Gives the stack exactly the key kept. It also keeps those of pairings that failed.
    fn restore_key(&self) {
        while let Some(identity) =
            self.stack.with_bond_information(|all| all.first().map(|bond| bond.identity))
        {
            if self.stack.remove_bond_information(identity).is_err() {
                break;
            }
        }
        if let Some(bond) = self.bond.borrow().as_ref()
            && self.stack.add_bond_information(bond.clone()).is_err()
        {
            defmt::error!("Bluetooth: no room for the pairing");
        }
    }

    /// Finds the deck's reports and passes them on until it leaves.
    async fn talk(&self, client: &Client, connection: &Connection) -> Result<(), Problem> {
        let mut heard = client.listen_all()?;
        let reports = with_timeout(PATIENCE, find_reports(client)).await.map_err(|_| Error::Timeout)??;
        // The computer gets whole notches from here if it wants them.
        client.write_handle(reports.wheel, &[FINE_WHEELS]).await?;
        client.write_handle(reports.lights, &[lights(self.caps_lock.get())]).await?;
        STATUS.signal(Status::Linked);
        // While nothing happens the deck may sleep through 30 of the link's appointments.
        connection.update_connection_params(self.stack, &pace(30)).await?;
        loop {
            match select3(heard.next(), CAPS_LOCK.wait(), left(connection)).await {
                Either3::First(notification) => {
                    let bytes: &[u8] = notification.as_ref();
                    if let Some(report) = reports.read(notification.handle(), bytes) {
                        self.note(report);
                        usb::post(|outbox| outbox.post(report));
                    }
                }
                Either3::Second(on) => {
                    self.caps_lock.set(on);
                    client.write_handle(reports.lights, &[lights(on)]).await?;
                }
                Either3::Third(()) => return Err(Error::Disconnected.into()),
            }
        }
    }
}

impl Dongle {
    fn note(&self, report: Report) {
        let before = self.held.get();
        self.held.set(match report {
            Report::Keyboard(report) => Held { keys: report != KeyboardReport::default(), ..before },
            Report::Media(key) => Held { media: key.is_some(), ..before },
            Report::Pointer(report) => Held { buttons: report.buttons != 0, ..before },
        });
    }

    /// Lets go of what the deck held: it can't do that itself any more. A computer that sleeps would wake up from it,
    /// so it hears nothing if there is nothing to let go of.
    fn release(&self) {
        if self.held.take() != Held::default() {
            usb::post(|outbox| {
                outbox.keyboard(KeyboardReport::default());
                outbox.media(None);
                outbox.pointer(PointerReport::default());
            });
        }
    }
}

impl Reports {
    fn read(&self, handle: u16, bytes: &[u8]) -> Option<Report> {
        let id = match handle {
            handle if handle == self.keyboard => KEYBOARD_ID,
            handle if handle == self.pointer => POINTER_ID,
            handle if handle == self.media => MEDIA_ID,
            _ => return None,
        };
        Report::from_radio(id, bytes)
    }
}

/// Asks the deck where its reports are, and to send them.
async fn find_reports(client: &Client) -> Result<Reports, Problem> {
    let mut reports = Reports::default();
    let services = client.services_by_uuid(&service::HUMAN_INTERFACE_DEVICE.into()).await?;
    let hid = services.first().ok_or(Error::NotFound)?;
    for characteristic in &client.characteristics::<12>(hid).await? {
        if characteristic.uuid != characteristic::REPORT.into() {
            continue;
        }
        let reference = client
            .descriptor_by_uuid::<_, [u8]>(characteristic, &descriptors::REPORT_REFERENCE.into())
            .await?;
        let mut which = [0; 2];
        client.read_descriptor(&reference, &mut which).await?;
        let place = match which {
            [KEYBOARD_ID, INPUT] => &mut reports.keyboard,
            [KEYBOARD_ID, OUTPUT] => &mut reports.lights,
            [POINTER_ID, INPUT] => &mut reports.pointer,
            [POINTER_ID, FEATURE] => &mut reports.wheel,
            [MEDIA_ID, INPUT] => &mut reports.media,
            _ => continue,
        };
        *place = characteristic.handle;
        if let Some(subscription) = characteristic.cccd_handle {
            client.write_handle(subscription, &[1, 0]).await?;
        }
    }
    Ok(reports)
}

/// Waits until the connection ends.
async fn left(connection: &Connection) {
    while !matches!(connection.next().await, ConnectionEvent::Disconnected { .. }) {}
}

const fn lights(caps_lock: bool) -> u8 {
    if caps_lock { 0b10 } else { 0 }
}

/// Listens all the time: the dongle has the computer's power.
fn scan() -> ScanConfig<'static> {
    let time = Duration::from_millis(50);
    ScanConfig { active: false, interval: time, window: time, ..ScanConfig::default() }
}

/// The fastest pace there is, for the pointer. The deck may leave out `latency` appointments when it has nothing to say.
fn pace(latency: u16) -> RequestedConnParams {
    let interval = Duration::from_micros(7_500);
    RequestedConnParams {
        min_connection_interval: interval,
        max_connection_interval: interval,
        max_latency: latency,
        supervision_timeout: Duration::from_secs(2),
        ..RequestedConnParams::default()
    }
}
