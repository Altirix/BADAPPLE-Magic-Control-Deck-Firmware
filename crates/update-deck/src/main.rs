//! `cargo update-deck` builds the firmware and loads it over USB.
#![expect(clippy::print_stdout, reason = "a command-line program")]

use std::{
    env,
    error::Error,
    fs,
    io::{self, Write as _},
    path::Path,
    process::{Command, ExitCode},
    thread,
    time::{Duration, Instant},
};

use deck_core::update::{Part, USB_CLASS, USB_PROTOCOL};
use nusb::{
    DeviceInfo, Endpoint, MaybeFuture as _,
    transfer::{Bulk, In, Out, TransferError},
};
use update_deck::{
    image,
    sender::{self, Device, Event, Port},
};

const USAGE: &str =
    "usage: cargo update-deck [core] [touchbar]   the deck, both controllers unless you name one
       cargo update-deck dongle              the dongle";

/// The firmware's USB ids, as in `fw_nrf::usb`.
const VENDOR: u16 = 0x1209;
/// The other half of them.
const PRODUCT: u16 = 0x0001;
/// How long a packet may wait for the device: it writes to flash in between.
const SEND_TIMEOUT: Duration = Duration::from_secs(15);
/// How long the device may take to swap the programs and to start.
const RETURN_TIMEOUT: Duration = Duration::from_mins(3);

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            println!("\n{error}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), Box<dyn Error>> {
    let mut parts = Vec::new();
    for argument in env::args().skip(1) {
        parts.push(match argument.as_str() {
            "core" => Part::Core,
            "touchbar" => Part::TouchBar,
            "dongle" => Part::Dongle,
            _ => return Err(USAGE.into()),
        });
    }
    if parts.is_empty() {
        parts = vec![Part::TouchBar, Part::Core];
    }
    let is_dongle = parts.contains(&Part::Dongle);
    if is_dongle && parts.len() > 1 {
        return Err(USAGE.into());
    }
    // The core restarts itself, so the Touch Bar goes first.
    parts.sort_by_key(|part| *part != Part::TouchBar);

    let images =
        parts.iter().map(|part| Ok((*part, build(*part)?))).collect::<Result<Vec<_>, Box<dyn Error>>>()?;
    let target = if is_dongle { Part::Dongle } else { Part::Core };
    let (mut port, _) = find(target, Duration::ZERO)?;
    sender::update(&mut port, &images, tell)?;
    drop(port);
    if parts == [Part::TouchBar] {
        println!("\nDone. The Touch Bar stays dark for about 20 seconds while it changes over.");
        return Ok(());
    }

    println!("\nChanging over. This takes about a minute: leave it plugged in.");
    // It is still there for a moment.
    thread::sleep(Duration::from_secs(5));
    let (_, device) = find(target, RETURN_TIMEOUT)?;
    if device.went_back {
        return Err("The new firmware didn't work, and the old one is back.".into());
    }
    println!("Done.");
    Ok(())
}

fn tell(event: Event) {
    match event {
        Event::Allow => println!(
            "Press the deck's power button briefly to allow the update. For the dongle: unplug it, plug it in and \
             start again."
        ),
        Event::Progress(part, percent) => {
            print!("\r{}: {percent} %   ", name(part));
            if percent == 100 {
                println!();
            }
            // Only for looks.
            drop(io::stdout().flush());
        }
    }
}

const fn name(part: Part) -> &'static str {
    match part {
        Part::Core => "Core",
        Part::TouchBar => "Touch Bar",
        Part::Dongle => "Dongle",
    }
}

/// Builds a program and returns its image.
fn build(part: Part) -> Result<Vec<u8>, Box<dyn Error>> {
    let (package, program, target) = match part {
        Part::Core => ("fw-core", "deck", "thumbv7em-none-eabihf"),
        Part::TouchBar => ("fw-touchbar", "touchbar", "thumbv8m.main-none-eabihf"),
        Part::Dongle => ("fw-dongle", "dongle", "thumbv7em-none-eabihf"),
    };
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let status = Command::new(env::var_os("CARGO").unwrap_or_else(|| "cargo".into()))
        .current_dir(&root)
        .args(["build", "--locked", "--release", "--target", target, "-p", package, "--bin", program])
        .status()?;
    if !status.success() {
        return Err(format!("{program} doesn't build").into());
    }
    let target_dir = env::var_os("CARGO_TARGET_DIR").map_or_else(|| root.join("target"), Into::into);
    let file = fs::read(target_dir.join(target).join("release").join(program))?;
    Ok(image::from_elf(&file, part.layout())?)
}

/// Waits for the device that runs this program.
fn find(target: Part, patience: Duration) -> Result<(UsbPort, Device), Box<dyn Error>> {
    let start = Instant::now();
    loop {
        let mut trouble = None;
        for info in nusb::list_devices().wait()? {
            if (info.vendor_id(), info.product_id()) != (VENDOR, PRODUCT) {
                continue;
            }
            match UsbPort::open(&info).and_then(|mut port| Ok((sender::hello(&mut port)?, port))) {
                Ok((device, port)) if device.part == target => return Ok((port, device)),
                Ok(_) => {}
                Err(error) => trouble = Some(error),
            }
        }
        if start.elapsed() >= patience {
            let nobody = || format!("No {} on USB. Is its cable in?", name(target).to_lowercase()).into();
            return Err(trouble.unwrap_or_else(nobody));
        }
        thread::sleep(Duration::from_secs(1));
    }
}

/// The interface for updates of a device.
struct UsbPort {
    out: Endpoint<Bulk, Out>,
    answers: Endpoint<Bulk, In>,
}

impl UsbPort {
    fn open(info: &DeviceInfo) -> Result<Self, Box<dyn Error>> {
        let device = info.open().wait()?;
        let configuration = device.active_configuration()?;
        let number = configuration
            .interface_alt_settings()
            .find(|interface| (interface.class(), interface.protocol()) == (USB_CLASS, USB_PROTOCOL))
            .ok_or("this firmware can't be updated over USB: load it with the debug probe once")?
            .interface_number();
        let interface = device.claim_interface(number).wait()?;
        let addresses = interface
            .descriptor()
            .into_iter()
            .flat_map(|descriptor| descriptor.endpoints().collect::<Vec<_>>());
        let addresses = addresses.map(|endpoint| endpoint.address()).collect::<Vec<_>>();
        let address = |is_in: bool| addresses.iter().copied().find(|address| (address & 0x80 != 0) == is_in);
        let (Some(from), Some(to)) = (address(true), address(false)) else {
            return Err("the interface for updates has no endpoints".into());
        };
        Ok(Self { out: interface.endpoint(to)?, answers: interface.endpoint(from)? })
    }
}

impl Port for UsbPort {
    fn send(&mut self, packet: &[u8]) -> Result<(), String> {
        let done = self.out.transfer_blocking(packet.to_vec().into(), SEND_TIMEOUT);
        done.status.map_err(|error| error.to_string())
    }

    fn receive(&mut self, timeout: Duration) -> Result<Option<Vec<u8>>, String> {
        let buffer = self.answers.allocate(self.answers.max_packet_size());
        let done = self.answers.transfer_blocking(buffer, timeout);
        match done.status {
            Ok(()) => Ok(Some(done.buffer.into_vec())),
            Err(TransferError::Cancelled) => Ok(None),
            Err(error) => Err(error.to_string()),
        }
    }
}
