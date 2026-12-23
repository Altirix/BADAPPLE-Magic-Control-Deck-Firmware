//! New firmware on its way into flash.

#![expect(clippy::arithmetic_side_effects, clippy::unwrap_used, reason = "a surprise must fail the test")]

use std::{fs, path::Path};

use deck_core::update::{
    Answer, CHUNK, Intake, Layout, NRF52840, NoRelay, PAGE, PROTOCOL, Part, Permission, Problem, RP2354A,
    Relay, Request, Updater,
};
use deck_sim::Flash;
use embassy_boot::{BootLoader, BootLoaderConfig};
use embassy_futures::block_on;
use embedded_storage_async::nor_flash::{NorFlash, ReadNorFlash};
use proptest::prelude::*;
use sha2::{Digest, Sha256};

fn hash(image: &[u8]) -> [u8; 32] {
    Sha256::digest(image).into()
}

fn image(length: usize) -> Vec<u8> {
    (0..length).map(|at| u8::try_from(at % 251).unwrap()).collect()
}

fn intake(image: &[u8]) -> Intake {
    Intake::new(u32::try_from(image.len()).unwrap(), hash(image), 8_192).unwrap()
}

/// Sends the image as the tool does. Returns every answer.
fn send(intake: &mut Intake, image: &[u8], flash: &mut Flash) -> Result<Vec<Answer>, Problem> {
    let mut answers = Vec::new();
    for page in image.chunks(PAGE) {
        for chunk in page.chunks(CHUNK) {
            answers.extend(block_on(intake.take(chunk, flash))?);
        }
    }
    Ok(answers)
}

proptest! {
    #[test]
    fn any_image_arrives(length in 1..=8_192_usize, used in any::<u8>()) {
        let image = image(length);
        let mut flash = Flash::used(used);
        let mut intake = intake(&image);
        prop_assert_eq!(intake.percent(), 0);
        let answers = send(&mut intake, &image, &mut flash).unwrap();
        prop_assert_eq!(answers.last(), Some(&Answer::Stored));
        prop_assert_eq!(answers.len(), length.div_ceil(PAGE));
        prop_assert_eq!(intake.percent(), 100);
        let mut stored = vec![0; length];
        block_on(flash.read(0, &mut stored)).unwrap();
        prop_assert_eq!(stored, image);
    }
}

#[test]
fn a_changed_byte_is_noticed() {
    let mut sent = image(5_000);
    let mut intake = intake(&sent);
    sent[4_321] ^= 1;
    assert_eq!(send(&mut intake, &sent, &mut Flash::new()), Err(Problem::Damaged));
}

#[test]
fn more_than_announced_is_refused() {
    let mut intake = intake(&image(30));
    assert_eq!(send(&mut intake, &image(31), &mut Flash::new()), Err(Problem::Unexpected));
    let mut intake = Intake::new(8_192, [0; 32], 8_192).unwrap();
    assert_eq!(block_on(intake.take(&[0; PAGE + 1], &mut Flash::new())), Err(Problem::Unexpected));
}

#[test]
fn an_image_must_fit() {
    for length in [0, 8_193, u32::MAX] {
        assert_eq!(Intake::new(length, [0; 32], 8_192).err(), Some(Problem::BadLength));
    }
}

#[test]
fn a_flash_that_fails_is_reported() {
    let mut flash = Flash::new();
    flash.lose_power_after(Some(3));
    assert_eq!(send(&mut intake(&image(4_096)), &image(4_096), &mut flash), Err(Problem::Flash));
}

/// The number after `name` in the `FLASH` line of a `memory.x`, in bytes.
fn number(line: &str, name: &str) -> u32 {
    let (_, rest) = line.split_once(name).unwrap();
    let word = rest.trim_start_matches([' ', '=']).split([',', ' ']).next().unwrap();
    let kilobytes = || word.strip_suffix('K').unwrap().parse::<u32>().unwrap() * 1_024;
    word.strip_prefix("0x").map_or_else(kilobytes, |hex| u32::from_str_radix(hex, 16).unwrap())
}

fn flash_line(crate_name: &str) -> (u32, u32) {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../firmware").join(crate_name).join("memory.x");
    let text = fs::read_to_string(path).unwrap();
    let line = text.lines().find(|line| line.trim_start().starts_with("FLASH")).unwrap();
    (number(line, "ORIGIN"), number(line, "LENGTH"))
}

#[test]
fn the_programs_are_linked_for_their_places() {
    let place = |layout: Layout| (layout.base + layout.active, layout.active_size);
    assert_eq!(flash_line("core"), place(NRF52840));
    assert_eq!(flash_line("dongle"), place(NRF52840));
    assert_eq!(flash_line("touchbar"), place(RP2354A));
    let boot = |layout: Layout| (layout.base, layout.state);
    assert_eq!(flash_line("boot-nrf"), boot(NRF52840));
    assert_eq!(flash_line("boot-rp"), boot(RP2354A));
}

#[test]
fn the_places_follow_each_other() {
    for (layout, end) in [(NRF52840, 0xF_C000), (RP2354A, 0x20_0000)] {
        assert!(layout.state + 0x1000 <= layout.active);
        assert!(layout.active + layout.active_size <= layout.next);
        assert!(layout.next + layout.next_size() <= end);
        for address in [layout.state, layout.active, layout.active_size, layout.next] {
            assert_eq!(address % 0x1000, 0);
        }
        // The bootloader notes four words for each page, after two more.
        assert!((2 + 4 * (layout.active_size / 0x1000)) * 4 <= 0x1000);
    }
}

/// Three places in flash, with a program of `PAGES` pages at most.
const PAGES: usize = 3;

/// A controller with its bootloader.
struct Chip {
    active: Flash,
    next: Flash,
    state: Flash,
}

impl Chip {
    /// With this program on it.
    fn new(program: &[u8]) -> Self {
        let mut chip = Self {
            active: Flash::with_pages(PAGES),
            next: Flash::with_pages(PAGES + 1),
            state: Flash::with_pages(1),
        };
        let mut padded = program.to_vec();
        padded.resize(PAGES * PAGE, 0xFF);
        block_on(chip.active.write(0, &padded)).unwrap();
        chip
    }

    /// Starts the way the real bootloader does. False when the power went.
    fn boot(&mut self) -> bool {
        let config =
            BootLoaderConfig { active: &mut self.active, dfu: &mut self.next, state: &mut self.state };
        BootLoader::new(config).prepare_boot(&mut [0; PAGE]).is_ok()
    }

    fn runs(&mut self, program: &[u8]) -> bool {
        let mut found = vec![0; program.len()];
        block_on(self.active.read(0, &mut found)).unwrap();
        found == program
    }

    const fn updater<R: Relay>(&mut self, part: Part, relay: R) -> Updater<&mut Flash, &mut Flash, R> {
        Updater::new(part, &mut self.next, &mut self.state, relay, Permission::Always)
    }

    fn update(&mut self, program: &[u8]) {
        let mut updater = self.updater(Part::Dongle, NoRelay);
        assert_eq!(transfer(&mut updater, Part::Dongle, program), Answer::Stored);
        assert!(!updater.must_restart());
        assert_eq!(block_on(updater.handle(Request::Apply, 0)), Some(Answer::Restarting));
        assert!(updater.must_restart());
    }
}

const fn hello(went_back: bool) -> Answer {
    Answer::Hello { protocol: PROTOCOL, part: Part::Dongle, went_back }
}

fn start(part: Part, program: &[u8]) -> Request {
    Request::Start { part, length: u32::try_from(program.len()).unwrap(), hash: hash(program) }
}

/// Sends a program over USB packets. Returns the last answer.
fn transfer<R: Relay>(
    updater: &mut Updater<&mut Flash, &mut Flash, R>,
    part: Part,
    program: &[u8],
) -> Answer {
    let mut send = |request: Request| {
        let request = Request::from_packet(&request.to_packet().unwrap()).unwrap();
        let answer = block_on(updater.handle(request, 0));
        answer.map(|answer| Answer::from_packet(&answer.to_packet().unwrap()).unwrap())
    };
    let mut last = send(start(part, program)).unwrap();
    for page in program.chunks(PAGE) {
        if last != Answer::Ready {
            break;
        }
        let mut answers = page
            .chunks(CHUNK)
            .filter_map(|chunk| send(Request::Data(heapless::Vec::from_slice(chunk).unwrap())));
        last = answers.next().unwrap();
        assert_eq!(answers.next(), None);
    }
    last
}

/// The Touch Bar's controller at the other end of the serial link.
struct Wire<'a> {
    bar: Updater<&'a mut Flash, &'a mut Flash, NoRelay>,
    is_cut: bool,
}

impl Relay for Wire<'_> {
    async fn pass(&mut self, request: Request, due: bool) -> Option<Answer> {
        if self.is_cut {
            return None;
        }
        let answer = self.bar.handle(request, 0).await;
        assert_eq!(answer.is_some(), due);
        answer
    }
}

#[test]
fn a_new_program_replaces_the_old_one() {
    let (old, new) = (image(9_000), image(12_000));
    let mut chip = Chip::new(&old);
    assert!(chip.boot());
    assert!(chip.runs(&old));
    chip.update(&new);
    assert!(chip.boot());
    assert!(chip.runs(&new));
    block_on(chip.updater(Part::Dongle, NoRelay).passed_trial()).unwrap();
    assert!(chip.boot());
    assert!(chip.runs(&new));
}

#[test]
fn a_new_program_that_hangs_goes_away_again() {
    let (old, new) = (image(9_000), vec![7; 12_000]);
    let mut chip = Chip::new(&old);
    chip.update(&new);
    assert!(chip.boot());
    assert!(chip.runs(&new));
    // It never said that it works.
    assert!(chip.boot());
    assert!(chip.runs(&old));
    let answer = block_on(chip.updater(Part::Dongle, NoRelay).handle(Request::Hello, 0));
    assert_eq!(answer, Some(hello(true)));
    // The next one can come.
    chip.update(&new);
    assert!(chip.boot());
    assert!(chip.runs(&new));
}

#[test]
fn the_power_can_go_while_programs_are_swapped() {
    let (old, new) = (image(9_000), vec![7; 12_000]);
    for steps in (0..2_100).step_by(83) {
        let mut chip = Chip::new(&old);
        chip.update(&new);
        chip.next.lose_power_after(Some(steps));
        let finished = chip.boot();
        chip.next.lose_power_after(None);
        assert!(finished || chip.boot());
        assert!(chip.runs(&new), "after {steps}");
    }
}

#[test]
fn the_last_program_is_not_overwritten_during_a_trial() {
    let (old, new) = (image(9_000), vec![7; 12_000]);
    let mut chip = Chip::new(&old);
    chip.update(&new);
    assert!(chip.boot());
    let mut updater = chip.updater(Part::Dongle, NoRelay);
    let mut start = || block_on(updater.handle(start(Part::Dongle, &old), 0));
    assert_eq!(start(), Some(Answer::Failed(Problem::TooEarly)));
    block_on(updater.passed_trial()).unwrap();
    let mut start = || block_on(updater.handle(self::start(Part::Dongle, &old), 0));
    assert_eq!(start(), Some(Answer::Ready));
}

#[test]
fn the_core_passes_the_touch_bars_program_on() {
    let (old, new) = (image(9_000), vec![7; 12_000]);
    let (mut core, mut bar) = (Chip::new(&old), Chip::new(&old));
    let wire = Wire { bar: bar.updater(Part::TouchBar, NoRelay), is_cut: false };
    let mut updater = core.updater(Part::Core, wire);
    assert_eq!(transfer(&mut updater, Part::TouchBar, &new), Answer::Stored);
    assert_eq!(updater.percent(), None);
    assert_eq!(transfer(&mut updater, Part::Core, &new), Answer::Stored);
    assert_eq!(block_on(updater.handle(Request::Apply, 0)), Some(Answer::Restarting));
    assert!(updater.must_restart());
    for mut chip in [core, bar] {
        assert!(chip.boot());
        assert!(chip.runs(&new));
    }
}

#[test]
fn a_silent_touch_bar_is_reported() {
    let new = image(9_000);
    let (mut core, mut bar) = (Chip::new(&new), Chip::new(&new));
    let wire = Wire { bar: bar.updater(Part::TouchBar, NoRelay), is_cut: true };
    let mut updater = core.updater(Part::Core, wire);
    assert_eq!(transfer(&mut updater, Part::TouchBar, &new), Answer::Failed(Problem::NoTouchBar));
    assert_eq!(block_on(updater.handle(Request::Apply, 0)), Some(Answer::Failed(Problem::NothingStored)));
}

#[test]
fn wrong_requests_are_refused() {
    let new = image(100);
    let mut chip = Chip::new(&new);
    let mut updater = chip.updater(Part::Dongle, NoRelay);
    let mut send = |request| block_on(updater.handle(request, 0));
    assert_eq!(send(Request::Hello), Some(hello(false)));
    assert_eq!(send(start(Part::Core, &new)), Some(Answer::Failed(Problem::WrongPart)));
    let data = || Request::Data(heapless::Vec::from_slice(&[1; CHUNK]).unwrap());
    assert_eq!(send(data()), Some(Answer::Failed(Problem::Unexpected)));
    assert_eq!(send(Request::Apply), Some(Answer::Failed(Problem::NothingStored)));
    assert_eq!(send(start(Part::Dongle, &[])), Some(Answer::Failed(Problem::BadLength)));
    assert_eq!(send(start(Part::Dongle, &new)), Some(Answer::Ready));
    assert_eq!(updater.percent(), Some(0));
    updater.give_up();
    assert_eq!(updater.percent(), None);
}

#[test]
fn someone_has_to_allow_it() {
    let new = image(100);
    let mut chip = Chip::new(&new);
    let mut updater =
        Updater::new(Part::Core, &mut chip.next, &mut chip.state, NoRelay, Permission::Asked(None));
    let request = start(Part::Core, &new);
    // A press that answers no question does not count.
    updater.allow(500);
    assert_eq!(block_on(updater.handle(request.clone(), 1_000)), Some(Answer::NotAllowed));
    updater.allow(999);
    updater.allow(61_000);
    assert_eq!(block_on(updater.handle(request.clone(), 62_000)), Some(Answer::NotAllowed));
    updater.allow(63_000);
    assert_eq!(block_on(updater.handle(request.clone(), 122_000)), Some(Answer::Ready));
    // It lasts while it is in use.
    assert_eq!(block_on(updater.handle(request, 180_000)), Some(Answer::Ready));
    let mut later = Permission::Given(0);
    assert!(later.ask(59_999));
    assert!(!later.ask(119_999));
    later.give(120_000);
    assert!(later.ask(120_000));
}

/// A deck whose two controllers have different firmware must still be able to take both.
#[test]
fn the_messages_of_updates_never_change() {
    use deck_core::link::{FromTouchBar, ToTouchBar};
    let bytes = |message: &ToTouchBar| postcard::to_slice(message, &mut [0; 48]).unwrap().to_vec();
    assert_eq!(bytes(&ToTouchBar::Hello { protocol: 5 }), [0, 5]);
    assert_eq!(bytes(&ToTouchBar::Update(Request::Hello)), [1, 0]);
    let mut expected = vec![1, 1, 1, 0x80, 0x01];
    expected.extend([3; 32]);
    let start = Request::Start { part: Part::TouchBar, length: 128, hash: [3; 32] };
    assert_eq!(bytes(&ToTouchBar::Update(start)), expected);
    let data = Request::Data(heapless::Vec::from_slice(&[9, 8]).unwrap());
    assert_eq!(bytes(&ToTouchBar::Update(data)), [1, 2, 2, 9, 8]);
    assert_eq!(bytes(&ToTouchBar::Update(Request::Apply)), [1, 3]);
    let bytes = |answer| postcard::to_slice(&FromTouchBar::Update(answer), &mut [0; 48]).unwrap().to_vec();
    assert_eq!(bytes(Answer::Hello { protocol: 1, part: Part::TouchBar, went_back: true }), [1, 0, 1, 1, 1]);
    assert_eq!(bytes(Answer::NotAllowed), [1, 1]);
    assert_eq!(bytes(Answer::Ready), [1, 2]);
    assert_eq!(bytes(Answer::Stored), [1, 3]);
    assert_eq!(bytes(Answer::Restarting), [1, 4]);
    assert_eq!(bytes(Answer::Failed(Problem::NothingStored)), [1, 5, 7]);
}
