//! `cargo make-film` packs a video for the Touch Bar, with the help of ffmpeg.
#![expect(clippy::print_stdout, reason = "a command-line program")]

use std::{
    env,
    error::Error,
    fs,
    io::{ErrorKind, Read as _},
    num::NonZero,
    path::Path,
    process::{Command, ExitCode, Stdio},
};

use deck_core::film::{Film, HEIGHT, PLACE, Player, ROOM, WIDTH};
use make_film::{Packer, picture};

const USAGE: &str = "usage: cargo make-film VIDEO [PICTURES PER SECOND]";
/// Pictures per second, unless the command names another number.
const RATE: &str = "15";
const TARGET: &str = "target/film.bin";
/// Where the processor sees the flash.
const FLASH: u32 = 0x1000_0000;

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            println!("{error}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), Box<dyn Error>> {
    let mut arguments = env::args().skip(1);
    let video = arguments.next().ok_or(USAGE)?;
    let rate: NonZero<u32> = arguments.next().as_deref().unwrap_or(RATE).parse().map_err(|_| USAGE)?;
    if arguments.next().is_some() {
        return Err(USAGE.into());
    }
    if !Path::new(&video).is_file() {
        return Err(format!("there is no file {video}").into());
    }

    let pictures = pictures(&video, rate)?;
    let mut packer = Packer::new();
    for picture in &pictures {
        packer.add(picture);
    }
    let film = packer.finish(rate.get());

    // Play it as the bar will.
    let opened = Film::open(&film).map_err(|_| "the film can't be opened: this is a fault in make-film")?;
    let mut player = Player::new(opened);
    if pictures.iter().any(|picture| player.next_picture() != picture) {
        return Err("the film plays back wrong: this is a fault in make-film".into());
    }

    let seconds = opened.pictures() / rate;
    println!(
        "{} pictures, {}:{:02}, {} KB",
        opened.pictures(),
        seconds / 60,
        seconds % 60,
        film.len() / 1024
    );
    if film.len() > usize::try_from(ROOM)? {
        return Err(
            format!("too big: there is room for {} KB. Try fewer pictures a second", ROOM / 1024).into()
        );
    }
    if let Some(folder) = Path::new(TARGET).parent() {
        fs::create_dir_all(folder)?;
    }
    fs::write(TARGET, film)?;
    println!("Load it with the debug probe on the Touch Bar's controller:\n");
    println!(
        "probe-rs download --chip RP235x --binary-format bin --base-address {:#x} {TARGET}",
        FLASH.saturating_add(PLACE)
    );
    Ok(())
}

/// The video's pictures, cut to the shape of the bar's.
fn pictures(video: &str, rate: NonZero<u32>) -> Result<Vec<deck_core::film::Picture>, Box<dyn Error>> {
    let filter = format!(
        "fps={rate},scale={WIDTH}:{HEIGHT}:force_original_aspect_ratio=increase:flags=area,crop={WIDTH}:{HEIGHT},format=gray"
    );
    let mut ffmpeg = Command::new("ffmpeg")
        .args(["-v", "error", "-nostdin", "-i", video, "-an", "-vf", &filter, "-f", "rawvideo", "-"])
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|error| {
            if error.kind() == ErrorKind::NotFound {
                "ffmpeg is missing. On Windows: winget install Gyan.FFmpeg".to_owned()
            } else {
                format!("ffmpeg: {error}")
            }
        })?;
    let mut grey = Vec::new();
    ffmpeg.stdout.take().ok_or("ffmpeg has no output")?.read_to_end(&mut grey)?;
    if !ffmpeg.wait()?.success() {
        return Err("ffmpeg could not read the video".into());
    }
    let size = usize::from(WIDTH).saturating_mul(usize::from(HEIGHT));
    let pictures: Vec<_> = grey.chunks_exact(size).map(picture).collect();
    if pictures.is_empty() { Err("the video has no pictures".into()) } else { Ok(pictures) }
}
