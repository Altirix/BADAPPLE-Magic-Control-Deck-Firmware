//! The computer's side of an update.

use std::{
    error, fmt, thread,
    time::{Duration, Instant},
};

use deck_core::update::{Answer, CHUNK, PAGE, PROTOCOL, Part, Problem, Request};
use sha2::{Digest as _, Sha256};

/// A program just started answers after 10 s.
const HELLO_TIMEOUT: Duration = Duration::from_secs(15);
/// For everything else. The Touch Bar gets 5 s of it.
const TIMEOUT: Duration = Duration::from_secs(10);
/// How long someone has to allow the update.
const PATIENCE: Duration = Duration::from_mins(1);
/// The pause before asking again.
const PAUSE: Duration = Duration::from_millis(250);

/// The way to the device.
pub trait Port {
    /// Sends one packet.
    ///
    /// # Errors
    /// When the device is gone.
    fn send(&mut self, packet: &[u8]) -> Result<(), String>;

    /// Waits for a packet. `None` when none came in time.
    ///
    /// # Errors
    /// When the device is gone.
    fn receive(&mut self, timeout: Duration) -> Result<Option<Vec<u8>>, String>;
}

/// Why an update failed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// USB failed.
    Usb(String),
    /// No answer came.
    Silent,
    /// The device's firmware speaks another version of the protocol.
    Protocol(u8),
    /// An answer that doesn't fit the question.
    Confused(Answer),
    /// Nobody allowed the update.
    NotAllowed,
    /// The device refused.
    Refused(Problem),
    /// The image is too big for the message about it.
    TooBig,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Usb(why) => write!(f, "USB: {why}"),
            Self::Silent => write!(f, "the device doesn't answer"),
            Self::Protocol(theirs) => write!(
                f,
                "the device speaks version {theirs} of the update protocol, this tool {PROTOCOL}: load the firmware with \
                 the debug probe once"
            ),
            Self::Confused(answer) => write!(f, "an answer that doesn't fit: {answer:?}"),
            Self::NotAllowed => write!(f, "nobody allowed the update"),
            Self::Refused(problem) => write!(f, "{}", explain(*problem)),
            Self::TooBig => write!(f, "the program is too big"),
        }
    }
}

impl error::Error for Error {}

const fn explain(problem: Problem) -> &'static str {
    match problem {
        Problem::WrongPart => "this device has no such part",
        Problem::BadLength => "the program doesn't fit",
        Problem::Unexpected => "the device lost count of the data. Try again",
        Problem::Damaged => "the program arrived damaged. Try again",
        Problem::Flash => "the device's flash failed",
        Problem::NoTouchBar => "the Touch Bar's controller doesn't answer",
        Problem::TooEarly => "the firmware there is still on trial. Try again in 10 seconds",
        Problem::NothingStored => "nothing was stored",
    }
}

/// What to tell the person at the computer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    /// They have to allow it.
    Allow,
    /// This much of a part is there, in percent.
    Progress(Part, usize),
}

/// A device that answered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Device {
    /// The program that answered.
    pub part: Part,
    /// It is back because its successor didn't work.
    pub went_back: bool,
}

fn send(port: &mut impl Port, request: &Request) -> Result<(), Error> {
    port.send(&request.to_packet().ok_or(Error::TooBig)?).map_err(Error::Usb)
}

fn receive(port: &mut impl Port, timeout: Duration) -> Result<Answer, Error> {
    let packet = port.receive(timeout).map_err(Error::Usb)?.ok_or(Error::Silent)?;
    match Answer::from_packet(&packet) {
        Some(Answer::Failed(problem)) => Err(Error::Refused(problem)),
        Some(answer) => Ok(answer),
        None => Err(Error::Usb("an answer this tool doesn't know".into())),
    }
}

/// Asks who is there.
///
/// # Errors
/// When no device answers that this tool can work with.
pub fn hello(port: &mut impl Port) -> Result<Device, Error> {
    send(port, &Request::Hello)?;
    let end = Instant::now().checked_add(HELLO_TIMEOUT).ok_or(Error::Silent)?;
    loop {
        match receive(port, end.saturating_duration_since(Instant::now())) {
            Ok(Answer::Hello { protocol: PROTOCOL, part, went_back }) => {
                return Ok(Device { part, went_back });
            }
            Ok(Answer::Hello { protocol, .. }) => return Err(Error::Protocol(protocol)),
            // Left over from an update that was broken off.
            Ok(
                Answer::NotAllowed | Answer::Ready | Answer::Stored | Answer::Restarting | Answer::Failed(_),
            )
            | Err(Error::Refused(_)) => {}
            Err(error) => return Err(error),
        }
    }
}

/// Sends the images and restarts into them. The Touch Bar's must come before the core's.
///
/// # Errors
/// When something goes wrong. Then the device keeps the firmware it has.
pub fn update(
    port: &mut impl Port,
    images: &[(Part, Vec<u8>)],
    mut tell: impl FnMut(Event),
) -> Result<(), Error> {
    for (part, image) in images {
        start(port, *part, image, &mut tell)?;
        let mut sent = 0_usize;
        for page in image.chunks(PAGE) {
            for chunk in page.chunks(CHUNK) {
                let data = heapless::Vec::from_slice(chunk).map_err(|_| Error::TooBig)?;
                send(port, &Request::Data(data))?;
            }
            sent = sent.saturating_add(page.len());
            let expected = if sent == image.len() { Answer::Stored } else { Answer::Ready };
            let answer = receive(port, TIMEOUT)?;
            if answer != expected {
                return Err(Error::Confused(answer));
            }
            tell(Event::Progress(*part, sent.saturating_mul(100).checked_div(image.len()).unwrap_or(100)));
        }
    }
    send(port, &Request::Apply)?;
    let answer = receive(port, TIMEOUT)?;
    if answer == Answer::Restarting { Ok(()) } else { Err(Error::Confused(answer)) }
}

/// Announces an image, again and again until someone allows it.
fn start(way: &mut impl Port, part: Part, image: &[u8], tell: &mut impl FnMut(Event)) -> Result<(), Error> {
    let length = u32::try_from(image.len()).map_err(|_| Error::TooBig)?;
    let request = Request::Start { part, length, hash: Sha256::digest(image).into() };
    let asked = Instant::now();
    let mut has_told = false;
    loop {
        send(way, &request)?;
        match receive(way, TIMEOUT)? {
            Answer::Ready => return Ok(()),
            Answer::NotAllowed if asked.elapsed() < PATIENCE => {
                if !has_told {
                    tell(Event::Allow);
                    has_told = true;
                }
                thread::sleep(PAUSE);
            }
            Answer::NotAllowed => return Err(Error::NotAllowed),
            answer @ (Answer::Hello { .. } | Answer::Stored | Answer::Restarting | Answer::Failed(_)) => {
                return Err(Error::Confused(answer));
            }
        }
    }
}
