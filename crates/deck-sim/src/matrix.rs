//! The A2141 keyboard behind its two PCAL6416A.

use std::{cell::RefCell, collections::BTreeMap, collections::BTreeSet, rc::Rc};

use crate::Registers;

/// A net on the input board.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Net {
    Y(u8),
    X(u8),
    /// Switches to 3.3 V.
    Modifier(u8),
    Ground,
    Open,
}

use Net::{Ground, Modifier, Open, X, Y};

/// U203 at 0x20, pins `P0_0` to `P1_7`: the table in the hardware notes, `a2141-notes.md`.
const U203: [Net; 16] =
    [Y(2), Y(1), Y(3), Y(4), X(0), X(1), X(2), X(5), X(3), X(9), X(12), X(4), X(11), X(10), Open, Open];
/// U204 at 0x21.
const U204: [Net; 16] = [
    Open,
    Open,
    Open,
    X(6),
    X(7),
    X(8),
    Y(5),
    Y(7),
    Y(6),
    Y(0),
    Open,
    Modifier(0),
    Modifier(1),
    Modifier(2),
    Open,
    Ground,
];

/// The keyboard and what the expanders do to its lines.
#[derive(Debug, Default)]
pub struct Keyboard {
    pressed: BTreeSet<(u8, u8)>,
    modifiers: BTreeSet<u8>,
    chips: [Pins; 2],
}

/// An expander's registers as pin masks.
#[derive(Clone, Copy, Debug)]
struct Pins {
    output: u16,
    input_mask: u16,
    pull_enable: u16,
    pull_up: u16,
}

impl Default for Pins {
    fn default() -> Self {
        Self { output: 0xFFFF, input_mask: 0xFFFF, pull_enable: 0, pull_up: 0xFFFF }
    }
}

impl Keyboard {
    /// The keyboard and its two expanders, to put at 0x20 and 0x21.
    #[must_use]
    pub fn new() -> (Rc<RefCell<Self>>, ExpanderPins, ExpanderPins) {
        let keyboard = Rc::new(RefCell::new(Self::default()));
        let first = ExpanderPins { keyboard: keyboard.clone(), second: false };
        let second = ExpanderPins { keyboard: keyboard.clone(), second: true };
        (keyboard, first, second)
    }

    /// Presses the key at the crossing of drive line `y` and sense line `x`.
    pub fn press(&mut self, y: u8, x: u8) {
        self.pressed.insert((y, x));
    }

    /// Lets it go.
    pub fn release(&mut self, y: u8, x: u8) {
        self.pressed.remove(&(y, x));
    }

    /// Presses right shift (0), left option (1) or control (2).
    pub fn press_modifier(&mut self, index: u8) {
        self.modifiers.insert(index);
    }

    /// Whether the caps-lock LED is lit: U204 `P1_6` is an output and high.
    #[must_use]
    pub const fn caps_led(&self) -> bool {
        let [_, second] = &self.chips;
        second.input_mask & (1 << 14) == 0 && second.output & (1 << 14) != 0
    }

    fn pins(&self) -> impl Iterator<Item = (Net, u16, Pins)> + '_ {
        let [first, second] = self.chips;
        let bits = || (0..16).map(|bit| 1_u16 << bit);
        let first = U203.into_iter().zip(bits()).map(move |(net, bit)| (net, bit, first));
        first.chain(U204.into_iter().zip(bits()).map(move |(net, bit)| (net, bit, second)))
    }

    /// The level of every key line: driven levels spread through the closed keys, without diodes, so ghosts
    /// appear as they do on the real matrix. `None` is a floating line.
    fn levels(&self) -> BTreeMap<Net, bool> {
        let mut driven = BTreeMap::new();
        let mut pulled = BTreeMap::new();
        for (net, bit, pins) in self.pins() {
            if !matches!(net, X(_) | Y(_)) {
                continue;
            }
            if pins.input_mask & bit == 0 {
                driven.insert(net, pins.output & bit != 0);
            } else if pins.pull_enable & bit != 0 {
                pulled.insert(net, pins.pull_up & bit != 0);
            }
        }
        loop {
            let before = driven.len();
            for (y, x) in &self.pressed {
                let (y, x) = (Y(*y), X(*x));
                match (driven.get(&y).copied(), driven.get(&x).copied()) {
                    (Some(a), Some(b)) => assert_eq!(a, b, "two drivers fight over {y:?} and {x:?}"),
                    (Some(level), None) => {
                        driven.insert(x, level);
                    }
                    (None, Some(level)) => {
                        driven.insert(y, level);
                    }
                    (None, None) => {}
                }
            }
            if driven.len() == before {
                break;
            }
        }
        pulled.extend(driven);
        pulled
    }

    fn inputs(&self, second: bool) -> u16 {
        let levels = self.levels();
        let [a, b] = self.chips;
        let (nets, pins) = if second { (U204, b) } else { (U203, a) };
        let mut value = 0;
        for (index, net) in nets.into_iter().enumerate() {
            let bit = 1_u16 << index;
            let pull = (pins.pull_enable & bit != 0).then_some(pins.pull_up & bit != 0);
            let output = (pins.input_mask & bit == 0).then_some(pins.output & bit != 0);
            let level = output.or_else(|| match net {
                X(_) | Y(_) => levels.get(&net).copied(),
                Modifier(index) if self.modifiers.contains(&index) => Some(true),
                Ground => Some(false),
                Modifier(_) | Open => pull,
            });
            let level = level.unwrap_or_else(|| panic!("read {net:?} while it floats"));
            if level {
                value |= bit;
            }
        }
        value
    }
}

/// One of the two expanders.
#[derive(Clone, Debug)]
pub struct ExpanderPins {
    keyboard: Rc<RefCell<Keyboard>>,
    second: bool,
}

impl Registers for ExpanderPins {
    fn read(&mut self, register: u8, buffer: &mut [u8]) {
        let keyboard = self.keyboard.borrow();
        let [a, b] = keyboard.chips;
        let pins = if self.second { b } else { a };
        let pair = match register {
            // A one-byte read is an address probe, which must work before the pulls are set.
            0x00 if buffer.len() < 2 => 0,
            0x00 => keyboard.inputs(self.second),
            0x02 => pins.output,
            0x06 => pins.input_mask,
            0x46 => pins.pull_enable,
            0x48 => pins.pull_up,
            other => panic!("read unexpected expander register {other:#04x}"),
        };
        for (to, from) in buffer.iter_mut().zip(pair.to_le_bytes()) {
            *to = from;
        }
    }

    fn write(&mut self, register: u8, data: &[u8]) {
        let value = match *data {
            [low, high] => u16::from_le_bytes([low, high]),
            _ => panic!("expander registers are written in pairs"),
        };
        let mut keyboard = self.keyboard.borrow_mut();
        let [a, b] = &mut keyboard.chips;
        let pins = if self.second { b } else { a };
        match register {
            0x02 => pins.output = value,
            0x06 => pins.input_mask = value,
            0x46 => pins.pull_enable = value,
            0x48 => pins.pull_up = value,
            other => panic!("wrote unexpected expander register {other:#04x}"),
        }
    }
}
