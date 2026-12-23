# BadApple Magic Control Deck firmware

Firmware for the control deck's three controllers, in Rust on [Embassy](https://embassy.dev). Nothing here
has run on hardware yet.

| Crate | What it is |
|---|---|
| `crates/deck-core` | Drivers, protocols and rules, with no chip in them. The host tests cover this |
| `crates/deck-sim` | Simulated chips for those tests. They fail a test that writes what the board can't take |
| `crates/board-check` | Compares the pin tables with the boards' netlists |
| `firmware/core` | The core board's nRF52840: `deck`, `deck-selftest` and the `try-` programs |
| `firmware/touchbar` | The Touch Bar board's RP2354A: `touchbar`, which runs its own tests at every start, `try-screen` and `try-touch` |
| `firmware/dongle` | The dongle's nRF52840: `dongle` and `dongle-selftest` |
| `firmware/nrf` | What both nRF52840 boards share |
| `firmware/boot-nrf`, `firmware/boot-rp` | The bootloaders of the nRF52840 and the RP2354A |
| `crates/update-deck` | `cargo update-deck`, which loads new firmware over USB |

One image serves every build: it works out the model (A1990 or A2141) and the battery at start-up.

## Changing things

- Pins: `board.rs` in each firmware crate, and nowhere else. After a change to the boards, run
  `python tools/import_pins.py ../BADAPPLE-Magic-Control-Deck`, and `cargo test` names every pin that is wrong.
- What the user can change, and its defaults: `crates/deck-core/src/settings.rs`. The deck keeps it in flash.
- The trackpad: what each gesture does is in `crates/deck-core/src/trackpad/gesture.rs`, speeds, tapping and how hard a
  click is in `settings.rs` beside it.
- Clocks and timings: `firmware/core/src/settings.rs`.
- What the deck does: `crates/deck-core/src/deck.rs`. Everything that happens goes in there as an `Input`, and
  everything to be done comes out as an `Effect`. `firmware/core/src/app.rs` carries both to and from the tasks.
- What the Touch Bar shows: `crates/deck-core/src/bar/screens.rs`. `cargo run -p deck-core --example bar` draws every
  screen into `target/bar.bmp`. The glass is in `draw.rs` next to it, its movement in `motion.rs`. New icons go into
  `tools/make_bar_art.py`.
- The A2141's keys: `A2141_LAYOUT` in `crates/deck-core/src/keyboard/matrix.rs`. It is empty, so an A2141 types
  nothing yet. `deck-selftest` prints the place of every key pressed.

## Setting up (Windows)

[Install Rust](https://rustup.rs), and the Microsoft C++ build tools its installer asks for. The right version and targets install themselves on the first build. Bluetooth has
parts in C, which need LLVM. The last command is for a debug probe:

```powershell
winget install LLVM.LLVM
[Environment]::SetEnvironmentVariable("Path", [Environment]::GetEnvironmentVariable("Path", "User") + ";C:\Program Files\LLVM\bin", "User")
irm https://github.com/probe-rs/probe-rs/releases/latest/download/probe-rs-tools-installer.ps1 | iex
```

## Checks

```powershell
cargo fmt --all --check
cargo clippy --all-targets -- -D warnings
cargo test
cargo clippy --target thumbv7em-none-eabihf -p fw-nrf -p fw-core -p fw-dongle -- -D warnings
cargo clippy --target thumbv7em-none-eabihf -p boot-nrf -- -D warnings
cargo clippy --target thumbv8m.main-none-eabihf -p boot-rp -p fw-touchbar -- -D warnings
```

CI runs these, a coverage floor of 90 %, the dependency and spelling checks, and builds every image. `main` only
takes pull requests that pass.

## First power

Go through "Before power" in the hardware repository's `docs/bring-up.md` first. Then load each board over SWD. The
log appears in the same window.

Every controller needs its bootloader, `boot-nrf` or `boot-rp`, once and before anything else. It prints nothing: stop it
with Ctrl+C when it runs.

Newer nRF52840s arrive with their debug port locked, and probe-rs then refuses to load anything. Erase a new chip first,
which opens it until its next power cycle or pin reset. Keep the power on until `cargo boot-nrf` has run: from then on
it stays open. This wipes the whole chip, settings and pairings too, so it is for a new one only:

```powershell
probe-rs erase --chip nRF52840_xxAA --allow-erase-all
```

```powershell
# Core board
cargo boot-nrf
cargo deck-selftest
# Touch Bar board
cargo boot-rp
cargo touchbar
# Core board
cargo deck-selftest
# Dongle
cargo boot-nrf
cargo dongle-selftest
```

- The Touch Bar board's SWD is at 1.8 V: the probe must follow the target's voltage. It gets its supply from the core
  board, which `deck-selftest` switches on, so the core is loaded first, and
  once more at the end to collect the Touch Bar's results.
- Never power the dongle from the probe. It runs from its USB port. A new one is at 1.8 V until its first program has
  run, so there too the probe must follow the target's voltage.
- `deck-selftest` never charges, never turns on the haptic boost and never asks a port for another voltage. If the
  battery and the cell-count resistor don't fit, it leaves the rails off.
- `ABSENT` means nothing answered: right for a part that is not plugged in.

## Trying one part at a time

Each of these is a program of its own, for looking at or touching one part. Stop it with Ctrl+C.

| Command | Board | What it does |
|---|---|---|
| `cargo try-screen` | Touch Bar | Colours, gradient, checks, a ruler to measure the glass, then brightness from dark to full. The first picture is sent the slow way: if only that one shows, the high-speed mode is at fault |
| `cargo try-touch` | Touch Bar | A line follows each finger, and the log prints every contact. Needs the touch controller's firmware, below |
| `cargo try-keyboard` | Core | Prints every key and the power button. The caps-lock light is on while a key is down |
| `cargo try-trackpad` | Core | Prints every finger's place and force, the clicks, and what the gestures do |
| `cargo try-haptics` | Core | Plays the clicks, and sets their strength and softness with two fingers |
| `cargo try-lights` | Core | Blinks the status LED and fades the keyboard light |
| `cargo try-power` | Core | Prints battery, charger and port readings every second. Switches nothing on |
| `cargo try-usb` | Core | The power button moves the computer's pointer in a square, caps lock switches the status LED |
| `cargo try-radio` | Core | Pings a dongle that runs `cargo dongle-selftest`, and prints how many answers come back |

The Touch Bar board gets its supply from the core board, so run `cargo deck-selftest` on the core before
`cargo try-screen` or `cargo try-touch`. Like the self-test, none of them charges the battery.
Only `cargo try-haptics` turns on the haptic boost, on one or two cells: measure its 10 V first, as `docs/bring-up.md`
says.

## The touch controller's firmware

The Touch Bar's touch controller starts empty: the Mac gives it Apple's firmware at every start, and so must the deck.
That firmware is Apple's, so it is not in this repository, and a build without it has no touch. This takes it out of the
T2 chip's system files, which Apple has on its server:

```powershell
python tools/touch_firmware.py A2141
```

It writes `firmware/touchbar/touch-firmware-a2141.bin`, which git ignores, and the next build takes it in. For the A1990
use `A1990`: that downloads 180 MB, and needs 7-Zip (`winget install 7zip.7zip`). A build can have both, and loads the
one for the model the core reports. `try-touch` runs without the core's word: set the model at the top of
`firmware/touchbar/src/bin/try-touch.rs`. Don't publish an image built with these files.

Apple's files say that both models use the protocol this driver speaks. Two things are assumptions until the first
board: that it works on these bars, and that touch works without the bar's own calibration (`touch-calibration.bin`, if
you have one). The Mac kept the calibration in its own memory, and there is an I2C memory for it on the bar's bus, at
address 0x50; `try-touch` prints what is in it.

## The secret screen

Fn + Shift + A turns the whole Touch Bar into a strip of film, each picture one behind the picture next to it, and the
same keys turn it back. The newest picture goes to your finger.

The film is not in this repository, for it isn't ours to publish. Pack your own copy of the video. This needs ffmpeg
(`winget install Gyan.FFmpeg`):

```powershell
cargo make-film bad-apple.webm
```

It writes `target/film.bin`, says how big it is, and prints the command that loads it with the debug probe on the Touch
Bar board. That is needed once: updates leave the film alone. There is room for 984 KB.

## The program

When everything passes, load it:

```powershell
cargo deck
```

## Keyboard layers

| Layer | How | What changes |
|---|---|---|
| Fn | Hold Fn | Arrows become Home, End, Page Up and Page Down. Backspace is Delete, Enter is Insert. F-keys and media keys trade places |
| Navigation | Hold caps lock | H J K L are ← ↓ ↑ →. Y U I O are Home, Page Down, Page Up and End. `1` to `=` are F1 to F12. Backspace is Delete, Enter is Insert |
| Numbers | Caps lock + Tab, stays on | U I O are 4 5 6, J K L are 1 2 3, M is 0. `0` is /, P is *, `;` is - and `/` is + |

A short press of caps lock is still caps lock. With the numbers on, it switches them off instead. Keys that a layer
doesn't change keep working, so Shift with Navigation selects text.

The layers are in `crates/deck-core/src/keyboard/keymap.rs`. `caps_lock_layer: false` in its
`Options::default` makes caps lock a plain key again.

## The core's status LED

| LED | Meaning |
|---|---|
| On | Starting |
| Off | All is well |
| 2 blinks | The charger does not answer |
| 3 blinks | The battery does not fit the cell-count resistor, or is flat |
| 4 blinks | The battery is plugged in backwards |
| 5 blinks | Only one of the A2141's two keyboard expanders answers |
| Slow, even blinks | The battery test waits for the charger to be unplugged |
| 6 blinks | Charging stopped to protect the battery: too hot, its gauge silent, a charger fault, or it took too long |

Hold the power button for three seconds to switch off. A press or a charger starts the deck again; after the battery
ran empty, only a charger does.

## The battery's limits

| | Apple's pack | An own pack |
|---|---|---|
| Charge current | What its gauge asks for, at most half its capacity an hour and 3 A | Half its capacity an hour, at most 2.5 A |
| Discharge current | Its capacity in an hour, at most 3 A | The same, or what its data sheet says |
| Charging by temperature | None below 0 °C or above 45 °C, a fifth of its capacity an hour below 10 °C | Not measured: the board has no sensor for it |
| Charge voltage | What its gauge asks for, at most 13.05 V. No charge while it asks for less than 10.8 V | 4.2 V a cell |
| Longest charge | 24 h | 12 h |

**An own pack's capacity must be set** in `OWN_PACK` in `firmware/core/src/settings.rs`. Until then it is charged with
500 mA at most and may give 1 A.

Too much current, 50 °C or a low battery dims the lights and then switches them off. If the battery still gives half
more than its limit, or reaches 60 °C, the deck switches off. Firmware looks every two seconds and can't disconnect the
battery, so it is no short-circuit protection: an own pack must have its own protection circuit.

A source too weak for the deck lets the battery run down with the cable in. The deck then saves power and switches off
like without a cable, and starts again when the cable is plugged in anew.

With a debug probe connected, a program that crashes stands still instead of restarting. After a panic the charger is
off, but not after a hard fault, or when you stop the chip from a debugger: then unplug every charger and computer, as
the charger goes on with its own limits.

### Measuring an own pack

```powershell
cargo battery-test
```

This is the whole program with a test on top, so the deck works meanwhile and every limit above applies. It takes most
of a day, and the debug probe can come off once it runs.

1. Plug a charger in, and wait until the LED blinks slowly. After six blinks, unplug the charger and plug it in again.
2. Unplug every charger and computer. Leave the deck alone until it switches itself off. Plugging one in, or switching
   the deck off, ends the test without a result.
3. Plug the charger in, connect the probe and run the command again. The log starts with the result and with gentle
   limits for a used pack, to copy into `OWN_PACK`. Nothing changes by itself. Then load `cargo deck` again.

The result is what the deck can use: it stops at 3.45 V a cell, with a few percent left. The charger's data sheet gives
no accuracy for the current out of the battery, so compare it with a meter in the battery's lead once before trusting it.

## Updates

With the bootloaders and one version of the firmware on the boards, new versions come over USB, without the probe:

```powershell
cargo update-deck
```

It builds the firmware and sends it to both of the deck's controllers. Plug the deck in with a USB cable, and press its
power button briefly when the tool asks. `cargo update-deck core` and `cargo update-deck touchbar` do only one of them.
The transfer takes about a minute, and the deck another minute to change over, in which it is dark.

For the dongle, plug it in and start this within a minute:

```powershell
cargo update-deck dongle
```

- A new version has to run for ten seconds before it stays, and the Touch Bar's also has to hear from the core. If it
  hangs or restarts before that, the old one comes back at the next start.
- The power may go at any time. The change goes on where it was.
- An image is only checked for damage, not for who made it. That is what the button is for: a program on the computer
  can't change the firmware by itself.
- On Linux, the user needs write access to the USB device.
- Every program is linked for its place behind the bootloader. The places are in `crates/deck-core/src/update.rs`.

## Not written yet

Updates over the radio: the deck needs a cable for them.
The USB ids are the test ids of pid.codes and must be replaced before anyone else gets a deck.

## The trackpad

| Fingers | What they do |
| --- | --- |
| One | Move the pointer. A tap or a press clicks |
| One, pressed harder | A second click: play or pause |
| One, along the right edge | Volume |
| Two | Scroll, and glide on. A pinch zooms, a tap or a press is the right button |
| Three | Up: task view. Down: desktop. Left and right: the next and the last desktop. Tap or press: middle button |
| Four or five | Up and down: bigger and smaller window. Left and right: forward and back. Pinch: start menu. Spread: desktop |
| Four, a tap | Quick settings |
| Two, with Fn held | Up and down: stronger and weaker clicks. Right and left: softer and crisper. The deck remembers it |

The shortcuts are those of Windows. How the clicks are played comes from
[applespi-haptic](https://github.com/ukbodypilot/applespi-haptic), which was tried on a 12-inch MacBook only. If a deck's
trackpad has no such actuator, everything but the clicks works.

## Bluetooth

1. Hold Fn+3 for three seconds. The deck shows up as "Magic Control Deck" for 90 seconds.
2. Pick it in the computer's Bluetooth settings, which then show a six-digit number.
3. Type the number on the deck and press Enter. Escape gives up.

The deck keeps one computer, and a new one takes the place of the old one. It comes back by itself from then on.
After an update that changes `BONDS_VERSION`, remove the deck on the computer and pair again.

## The dongle

Load it with `cargo dongle`. It is a keyboard and trackpad to the computer, which needs no Bluetooth of its own.

1. Plug the dongle into the computer. For a minute after that it takes a new deck, and its LED blinks fast.
2. Hold Fn+2 on the deck for three seconds.

| LED | Meaning |
|---|---|
| On | The deck is there |
| Blinks slowly | Looking for the deck |
| Blinks fast | The same, and a new deck may come |
| Off | The computer does not listen |

Neither shows a number, so someone close by with the right equipment could join in while the two pair. Afterwards the
link is encrypted.

## Nordic's library

The lower half of Bluetooth is Nordic's own library, whose
[licence](https://github.com/nrfconnect/sdk-nrfxlib/blob/main/LICENSE) allows it on Nordic's chips only.

## Keys the deck keeps for itself

| Keys | What they do |
| --- | --- |
| Fn+1, Fn+2, Fn+3 | Use the USB cable, the dongle or Bluetooth whenever it can be reached |
| Fn+0 | Use the best one that can be reached: the cable, then the dongle, then Bluetooth |
| Fn+2 or Fn+3, held for three seconds | Pair with a new dongle or Bluetooth computer |
| F5, F6 as media keys (Fn+F5, Fn+F6) | Keyboard light down and up |
