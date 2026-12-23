//! The tool against the firmware's own side of the protocol.

#![expect(
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing,
    clippy::unwrap_used,
    reason = "a surprise must fail the test"
)]

use std::{collections::VecDeque, time::Duration};

use deck_core::update::{Answer, NRF52840, NoRelay, PROTOCOL, Part, Permission, Problem, Request, Updater};
use deck_sim::Flash;
use embassy_futures::block_on;
use update_deck::{
    image::{self, Error as ImageError},
    sender::{self, Device, Error, Event, Port},
};

/// A dongle on the desk.
struct Desk {
    updater: Updater<Flash, Flash, NoRelay>,
    answers: VecDeque<Vec<u8>>,
    now: u64,
    /// The first bytes of data arrive changed.
    is_noisy: bool,
    /// Someone allows the update after being asked this often.
    allow_after: u32,
}

impl Desk {
    fn new() -> Self {
        let flash = Flash::with_pages(4);
        Self {
            updater: Updater::new(
                Part::Dongle,
                flash,
                Flash::with_pages(1),
                NoRelay,
                Permission::Asked(None),
            ),
            answers: VecDeque::new(),
            now: 0,
            is_noisy: false,
            allow_after: 2,
        }
    }
}

impl Port for Desk {
    fn send(&mut self, packet: &[u8]) -> Result<(), String> {
        self.now += 1;
        let mut request = Request::from_packet(packet).unwrap();
        if let (true, Request::Data(bytes)) = (self.is_noisy, &mut request) {
            bytes[0] ^= 1;
            self.is_noisy = false;
        }
        let answer = block_on(self.updater.handle(request, self.now));
        if answer == Some(Answer::NotAllowed) {
            self.allow_after -= 1;
            if self.allow_after == 0 {
                self.updater.allow(self.now);
            }
        }
        self.answers.extend(answer.map(|answer| answer.to_packet().unwrap().to_vec()));
        Ok(())
    }

    fn receive(&mut self, _timeout: Duration) -> Result<Option<Vec<u8>>, String> {
        Ok(self.answers.pop_front())
    }
}

fn update(desk: &mut Desk, part: Part) -> (Result<(), Error>, Vec<Event>) {
    let mut events = Vec::new();
    let result = sender::update(desk, &[(part, vec![5; 10_000])], |event| events.push(event));
    (result, events)
}

#[test]
fn an_image_is_sent_once_someone_allows_it() {
    let mut desk = Desk::new();
    let (result, events) = update(&mut desk, Part::Dongle);
    assert_eq!(result, Ok(()));
    assert_eq!(
        events,
        [
            Event::Allow,
            Event::Progress(Part::Dongle, 40),
            Event::Progress(Part::Dongle, 81),
            Event::Progress(Part::Dongle, 100)
        ]
    );
    assert!(desk.updater.must_restart());
}

#[test]
fn a_damaged_image_is_not_started() {
    let mut desk = Desk::new();
    desk.is_noisy = true;
    assert_eq!(update(&mut desk, Part::Dongle).0, Err(Error::Refused(Problem::Damaged)));
    assert!(!desk.updater.must_restart());
}

#[test]
fn another_device_refuses() {
    let (result, events) = update(&mut Desk::new(), Part::Core);
    assert_eq!(result, Err(Error::Refused(Problem::WrongPart)));
    assert_eq!(events, []);
}

#[test]
fn old_answers_are_skipped() {
    let mut desk = Desk::new();
    for answer in [Answer::Ready, Answer::Failed(Problem::Flash)] {
        desk.answers.push_back(answer.to_packet().unwrap().to_vec());
    }
    assert_eq!(sender::hello(&mut desk), Ok(Device { part: Part::Dongle, went_back: false }));
    assert_eq!(sender::hello(&mut Answers(vec![])), Err(Error::Silent));
}

/// Says what it is told to.
struct Answers(Vec<Answer>);

impl Port for Answers {
    fn send(&mut self, _packet: &[u8]) -> Result<(), String> {
        Ok(())
    }

    fn receive(&mut self, _timeout: Duration) -> Result<Option<Vec<u8>>, String> {
        Ok(self.0.pop().map(|answer| answer.to_packet().unwrap().to_vec()))
    }
}

#[test]
fn a_device_that_makes_no_sense_is_left_alone() {
    let hello = Answer::Hello { protocol: PROTOCOL + 1, part: Part::Core, went_back: false };
    assert_eq!(sender::hello(&mut Answers(vec![hello])), Err(Error::Protocol(PROTOCOL + 1)));
    let send = |answers| sender::update(&mut Answers(answers), &[(Part::Core, vec![5; 10])], |_event| {});
    assert_eq!(send(vec![hello]), Err(Error::Confused(hello)));
    assert_eq!(send(vec![Answer::Ready, Answer::Ready]), Err(Error::Confused(Answer::Ready)));
    assert_eq!(send(vec![Answer::Ready, Answer::Stored, Answer::Ready]), Err(Error::Confused(Answer::Ready)));
    assert_eq!(send(vec![Answer::Restarting, Answer::Stored, Answer::Ready]), Ok(()));
}

#[test]
fn every_error_says_something() {
    let problems = [
        Problem::WrongPart,
        Problem::BadLength,
        Problem::Unexpected,
        Problem::Damaged,
        Problem::Flash,
        Problem::NoTouchBar,
        Problem::TooEarly,
        Problem::NothingStored,
    ];
    let mut texts = problems.map(|problem| Error::Refused(problem).to_string()).to_vec();
    texts.extend(
        [
            Error::Usb("gone".into()),
            Error::Silent,
            Error::Protocol(9),
            Error::Confused(Answer::Ready),
            Error::NotAllowed,
            Error::TooBig,
        ]
        .map(|error| error.to_string()),
    );
    texts.extend([ImageError::Empty, ImageError::WrongPlace].map(|error| error.to_string()));
    let count = texts.len();
    texts.sort();
    texts.dedup();
    assert_eq!(texts.len(), count);
}

/// A 32-bit ELF file with these segments: type, address in flash, content.
fn elf(segments: &[(u32, u32, &[u8])]) -> Vec<u8> {
    let half = |value: usize| u16::try_from(value).unwrap().to_le_bytes();
    let word = |value: usize| u32::try_from(value).unwrap().to_le_bytes();
    let mut file = vec![0x7F, b'E', b'L', b'F', 1, 1, 1];
    file.resize(16, 0);
    file.extend([half(2), half(40)].concat());
    file.extend([word(1), word(0), word(52), word(0), word(0)].concat());
    file.extend([half(52), half(32), half(segments.len()), half(40), half(0), half(0)].concat());
    let mut at = 52 + 32 * segments.len();
    for (kind, address, content) in segments {
        let address = usize::try_from(*address).unwrap();
        let kind = usize::try_from(*kind).unwrap();
        for value in [kind, at, 0x2000_0000, address, content.len(), content.len() + 8, 0, 4] {
            file.extend(word(value));
        }
        at += content.len();
    }
    for (_, _, content) in segments {
        file.extend(*content);
    }
    file
}

#[test]
fn an_image_holds_what_belongs_into_flash() {
    let file = elf(&[(1, 0x9000, &[1, 2, 3]), (4, 0, &[9]), (1, 0x9008, &[4]), (1, 0x2000_0000, &[])]);
    assert_eq!(image::from_elf(&file, NRF52840), Ok(vec![1, 2, 3, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 4]));
}

#[test]
fn programs_for_another_place_are_refused() {
    let place = |segments: &[(u32, u32, &[u8])]| image::from_elf(&elf(segments), NRF52840);
    assert_eq!(place(&[(1, 0, &[1])]), Err(ImageError::WrongPlace));
    assert_eq!(place(&[(1, 0x8_1FFF, &[1, 2])]), Err(ImageError::WrongPlace));
    assert_eq!(place(&[]), Err(ImageError::Empty));
    let mut cut = elf(&[(1, 0x9000, &[1, 2, 3])]);
    cut.pop();
    assert!(matches!(image::from_elf(&cut, NRF52840), Err(ImageError::NotElf(_))));
    assert!(image::from_elf(b"MZ", NRF52840).unwrap_err().to_string().contains("not a program"));
}
