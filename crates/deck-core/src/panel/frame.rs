//! The picture in memory, kept as the packets that go out.
//!
//! The Touch Bar's controller has room for one frame and little else, so the frame is not a plain picture that is
//! packed later: every line already has its packet header, its command and its checksum around it.

use core::{iter, ops::Range};

use heapless::Vec;

use super::{CRC, LINE_BYTES, LONG, MAX_LENGTH, Shape, WIDTH, WRITE_ON, header};

/// Bytes a line takes on the wire: header, command, pixels and checksum.
pub const LINE_PACKET: usize = 4 + 1 + LINE_BYTES + 2;
/// Words in the head of a burst: what the serialiser's FIFO holds before it starts.
pub const HEAD_WORDS: usize = 8;
/// Most words in the tail of a burst.
pub const MAX_TAIL_WORDS: usize = 12;

const WORDS: usize = (LINE_PACKET * 2_170).div_ceil(4);
/// Pixels across, as a length.
const WIDTH_PIXELS: usize = LINE_BYTES / 3;
const _: () =
    assert!(MAX_LENGTH == 2_170 && WIDTH == 60 && LINE_BYTES == 180, "change the sizes here as well");
/// The first pixel's place in a packet.
const PIXELS: usize = 5;
/// The command and the pixels: what the checksum covers.
const COVERED: Range<usize> = 4..LINE_PACKET - 2;
/// Tells the panel that high-speed data starts.
const SYNC: u8 = 0xB8;
/// "End of transmission": the reference ends every transmission with this packet.
const END: [u8; 4] = [0x08, 0x0F, 0x0F, 0x01];
/// After its last bit the lane is held at the opposite level. The last bit of [`END`] is a zero.
const TRAIL: u8 = 0xFF;
/// Whole words of [`TRAIL`]: the clock must run on after the data, for 60 ns and 52 bits.
const TRAIL_WORDS: usize = 10;

/// Works out the packets' checksums: CRC-16-CCITT, low bit first, from 0xFFFF.
pub trait Checksum {
    /// The checksum of some of the bytes that these words are in memory, low byte first.
    fn checksum(&mut self, words: &[u32], bytes: Range<usize>) -> u16;
}

/// The checksum done by the processor.
#[derive(Clone, Copy, Debug, Default)]
pub struct Software;

impl Checksum for Software {
    fn checksum(&mut self, words: &[u32], bytes: Range<usize>) -> u16 {
        let mut digest = CRC.digest();
        for at in bytes {
            digest.update(&[byte(words, at)]);
        }
        digest.finalize()
    }
}

/// The picture.
///
/// Pixels are placed as the person sees the bar: `x` from its left end and `y` from its top.
#[derive(Debug)]
pub struct Frame {
    words: [u32; WORDS],
    shape: Shape,
}

impl Frame {
    /// A frame of no length, all zeros so that it takes no room in the flash. [`Self::start`] makes it usable.
    #[must_use]
    #[expect(
        clippy::large_stack_arrays,
        clippy::large_stack_frames,
        reason = "the firmware calls it for a static, at compile time"
    )]
    pub const fn new() -> Self {
        Self { words: [0; WORDS], shape: Shape { length: 0, flip_x: false, flip_y: false } }
    }

    /// Makes the frame a black picture for this bar. A bar longer than [`MAX_LENGTH`] is cut off.
    pub fn start(&mut self, shape: Shape) {
        self.shape = Shape { length: shape.length.min(MAX_LENGTH), ..shape };
        self.words.fill(0);
        let [low, high] = [181, 0];
        for line in 0..self.shape.length {
            let start = start_of(line);
            for (at, byte) in (start..).zip(header(LONG, low, high).into_iter().chain([WRITE_ON])) {
                self.put(at, byte);
            }
        }
    }

    /// Pixels along the bar.
    #[must_use]
    pub const fn length(&self) -> u16 {
        self.shape.length
    }

    /// Sets a pixel. One outside the bar is ignored.
    pub fn set(&mut self, x: u16, y: u16, colour: [u8; 3]) {
        if let Some(place) = self.place(x, y) {
            for (at, byte) in (place..).zip(colour) {
                self.put(at, byte);
            }
        }
    }

    /// Sets a whole column of pixels, from the top down. Much faster than one by one. One outside the bar is ignored.
    pub fn column(&mut self, x: u16, column: &[[u8; 3]; WIDTH_PIXELS]) {
        // The place of the pixel that comes first in the packet.
        let top = if self.shape.flip_y { WIDTH.saturating_sub(1) } else { 0 };
        let Some(place) = self.place(x, top) else { return };
        let mut bytes = [0; LINE_BYTES];
        let places = bytes.as_chunks_mut().0;
        if self.shape.flip_y {
            places.iter_mut().zip(column.iter().rev()).for_each(|(to, colour)| *to = *colour);
        } else {
            places.iter_mut().zip(column).for_each(|(to, colour)| *to = *colour);
        }
        // The packets do not start at whole words, so every word is put together from two.
        let shift = u32::try_from(place % 4).unwrap_or(0).saturating_mul(8);
        let Some(words) = self.words.get_mut(place / 4..) else { return };
        let mut left_over = u64::from(words.first().copied().unwrap_or(0)) & low_bits(shift);
        let mut words = words.iter_mut();
        // In this order: the other way round, the end of the bytes would swallow a word.
        for (four, word) in bytes.as_chunks().0.iter().zip(words.by_ref()) {
            let both = left_over | (u64::from(u32::from_le_bytes(*four)) << shift);
            let [low, high] = halves(both);
            *word = low;
            left_over = u64::from(high);
        }
        if let Some(word) = words.next() {
            let [kept, _] = halves(u64::from(*word) & !low_bits(shift) | left_over);
            *word = kept;
        }
    }

    /// The colour of a pixel. `None` outside the bar.
    #[must_use]
    pub fn get(&self, x: u16, y: u16) -> Option<[u8; 3]> {
        let place = self.place(x, y)?;
        let mut colour = [0; 3];
        for (at, byte) in (place..).zip(&mut colour) {
            *byte = self.byte(at);
        }
        Some(colour)
    }

    /// The command that writes one of the panel's lines, with its pixels: for sending it in low-power mode.
    #[must_use]
    pub fn line(&self, line: u16) -> [u8; LINE_BYTES + 1] {
        let start = start_of(line).saturating_add(COVERED.start);
        let mut at = start..;
        [(); LINE_BYTES + 1].map(|()| at.next().map_or(0, |at| self.byte(at)))
    }

    /// The panel's lines for a range of `x`, cut to the bar. `None` if nothing is left.
    #[must_use]
    pub fn lines(&self, x: &Range<u16>) -> Option<Range<u16>> {
        let length = self.shape.length;
        let (start, end) = (x.start, x.end.min(length));
        if start >= end {
            return None;
        }
        Some(if self.shape.flip_x {
            length.saturating_sub(end)..length.saturating_sub(start)
        } else {
            start..end
        })
    }

    /// Finishes these lines, as [`Self::lines`] gives them, and makes the bit stream that sends them. `None` for
    /// lines the bar does not have.
    pub fn burst(&mut self, lines: &Range<u16>, sums: &mut impl Checksum) -> Option<Burst<'_>> {
        if lines.is_empty() || lines.end > self.shape.length {
            return None;
        }
        self.seal(lines, sums);
        let (start, end) = (start_of(lines.start), start_of(lines.end));

        // Whole words go out straight from the frame. The bytes before the first one end the head, those after
        // the last one start the tail.
        let (first, last) = (start.div_ceil(4), end / 4);
        let mut head = [0; HEAD_WORDS * 4];
        let early = first.saturating_mul(4).saturating_sub(start);
        let sync = head.len().saturating_sub(early).saturating_sub(1);
        let opening = iter::once(SYNC).chain((start..).take(early).map(|at| self.byte(at)));
        for (to, byte) in head.iter_mut().skip(sync).zip(opening) {
            *to = byte;
        }

        let mut tail = Vec::new();
        let mut closing = (last.saturating_mul(4)..end).map(|at| self.byte(at)).chain(END).peekable();
        while closing.peek().is_some() {
            let word = [(); 4].map(|()| closing.next().unwrap_or(TRAIL));
            tail.push(u32::from_le_bytes(word)).ok()?;
        }
        tail.extend_from_slice(&[u32::from_le_bytes([TRAIL; 4]); TRAIL_WORDS]).ok()?;

        let mut words = [0; HEAD_WORDS];
        for (word, bytes) in words.iter_mut().zip(head.as_chunks().0) {
            *word = u32::from_le_bytes(*bytes);
        }
        Some(Burst { head: words, body: self.words.get(first..last)?, tail })
    }

    /// Writes the checksums of these lines.
    fn seal(&mut self, lines: &Range<u16>, sums: &mut impl Checksum) {
        for line in lines.clone() {
            let start = start_of(line);
            let end = start.saturating_add(COVERED.end);
            let sum = sums.checksum(&self.words, start.saturating_add(COVERED.start)..end);
            for (at, byte) in (end..).zip(sum.to_le_bytes()) {
                self.put(at, byte);
            }
        }
    }

    /// Where a pixel's first byte is.
    fn place(&self, x: u16, y: u16) -> Option<usize> {
        let line = if self.shape.flip_x { self.shape.length.checked_sub(x)?.checked_sub(1)? } else { x };
        let across = if self.shape.flip_y { WIDTH.checked_sub(y)?.checked_sub(1)? } else { y };
        (line < self.shape.length && across < WIDTH).then(|| {
            start_of(line).saturating_add(PIXELS).saturating_add(usize::from(across).saturating_mul(3))
        })
    }

    fn byte(&self, at: usize) -> u8 {
        byte(&self.words, at)
    }

    fn put(&mut self, at: usize, value: u8) {
        if let Some(word) = self.words.get_mut(at / 4) {
            let mut bytes = word.to_le_bytes();
            if let Some(byte) = bytes.get_mut(at % 4) {
                *byte = value;
            }
            *word = u32::from_le_bytes(bytes);
        }
    }
}

/// As many ones from the low end. For 0 to 63.
const fn low_bits(count: u32) -> u64 {
    (1_u64 << count).wrapping_sub(1)
}

/// The low and the high word.
fn halves(value: u64) -> [u32; 2] {
    let half = |value: u64| u32::try_from(value & low_bits(32)).unwrap_or(0);
    [half(value), half(value >> 32_u32)]
}

fn byte(words: &[u32], at: usize) -> u8 {
    let [a, b, c, d] = words.get(at / 4).copied().unwrap_or(0).to_le_bytes();
    match at % 4 {
        0 => a,
        1 => b,
        2 => c,
        _ => d,
    }
}

impl Default for Frame {
    fn default() -> Self {
        Self::new()
    }
}

/// The first byte of a line's packet.
fn start_of(line: u16) -> usize {
    usize::from(line).saturating_mul(LINE_PACKET)
}

/// The bit stream of one high-speed transmission, low bit of each word first.
#[derive(Clone, Debug)]
pub struct Burst<'a> {
    /// The lane at zero while it changes over, at least 220 bits, then the sync byte.
    pub head: [u32; HEAD_WORDS],
    /// The packets, straight from the frame.
    pub body: &'a [u32],
    /// The end of the packets, then the lane held while the clock runs on.
    pub tail: Vec<u32, MAX_TAIL_WORDS>,
}
