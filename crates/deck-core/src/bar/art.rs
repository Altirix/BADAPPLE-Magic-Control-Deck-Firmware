//! The Touch Bar's letters and icons. Made by `tools/make_bar_art.py`: change that, not this.
//!
//! The letters are drawn from the font Inter, whose licence is in `OFL.txt`.

/// One picture: where its pixels start in [`PIXELS`], and where it sits on the bar.
#[derive(Clone, Copy, Debug)]
pub(super) struct Art {
    pub(super) start: usize,
    pub(super) left: u16,
    pub(super) top: u16,
    pub(super) width: u16,
    pub(super) height: u16,
    /// From this picture's start to the next one's.
    pub(super) advance: u16,
}

/// How much of each pixel is covered, 0 to 255, row by row.
pub(super) const PIXELS: &[u8] = include_bytes!("art.bin");

/// The printable ASCII characters, from the space on.
pub(super) const LETTERS: [Art; 95] = [
    Art { start: 0, left: 0, top: 0, width: 0, height: 0, advance: 7 },
    Art { start: 0, left: 2, top: 19, width: 5, height: 21, advance: 9 },
    Art { start: 105, left: 2, top: 19, width: 9, height: 8, advance: 14 },
    Art { start: 177, left: 0, top: 19, width: 18, height: 21, advance: 18 },
    Art { start: 555, left: 1, top: 16, width: 16, height: 27, advance: 18 },
    Art { start: 987, left: 2, top: 19, width: 23, height: 22, advance: 28 },
    Art { start: 1_493, left: 1, top: 19, width: 17, height: 21, advance: 18 },
    Art { start: 1_850, left: 2, top: 19, width: 4, height: 8, advance: 9 },
    Art { start: 1_882, left: 2, top: 18, width: 8, height: 26, advance: 10 },
    Art { start: 2_090, left: 1, top: 18, width: 7, height: 26, advance: 10 },
    Art { start: 2_272, left: 1, top: 19, width: 12, height: 12, advance: 15 },
    Art { start: 2_416, left: 2, top: 25, width: 15, height: 14, advance: 19 },
    Art { start: 2_626, left: 1, top: 37, width: 6, height: 8, advance: 8 },
    Art { start: 2_674, left: 1, top: 30, width: 10, height: 3, advance: 13 },
    Art { start: 2_704, left: 2, top: 35, width: 5, height: 5, advance: 8 },
    Art { start: 2_729, left: 0, top: 18, width: 10, height: 25, advance: 10 },
    Art { start: 2_979, left: 1, top: 19, width: 16, height: 21, advance: 18 },
    Art { start: 3_315, left: 1, top: 19, width: 9, height: 21, advance: 12 },
    Art { start: 3_504, left: 1, top: 19, width: 15, height: 21, advance: 17 },
    Art { start: 3_819, left: 1, top: 19, width: 15, height: 21, advance: 18 },
    Art { start: 4_134, left: 1, top: 19, width: 16, height: 21, advance: 18 },
    Art { start: 4_470, left: 2, top: 19, width: 14, height: 21, advance: 17 },
    Art { start: 4_764, left: 1, top: 19, width: 16, height: 21, advance: 18 },
    Art { start: 5_100, left: 1, top: 19, width: 14, height: 21, advance: 16 },
    Art { start: 5_394, left: 1, top: 19, width: 16, height: 21, advance: 18 },
    Art { start: 5_730, left: 1, top: 19, width: 16, height: 21, advance: 18 },
    Art { start: 6_066, left: 2, top: 25, width: 5, height: 15, advance: 8 },
    Art { start: 6_141, left: 1, top: 25, width: 6, height: 20, advance: 9 },
    Art { start: 6_261, left: 2, top: 24, width: 14, height: 16, advance: 19 },
    Art { start: 6_485, left: 2, top: 27, width: 14, height: 10, advance: 19 },
    Art { start: 6_625, left: 3, top: 24, width: 14, height: 16, advance: 19 },
    Art { start: 6_849, left: 1, top: 19, width: 13, height: 21, advance: 15 },
    Art { start: 7_122, left: 1, top: 20, width: 25, height: 26, advance: 28 },
    Art { start: 7_772, left: 0, top: 19, width: 20, height: 21, advance: 20 },
    Art { start: 8_192, left: 2, top: 19, width: 15, height: 21, advance: 18 },
    Art { start: 8_507, left: 1, top: 19, width: 19, height: 21, advance: 21 },
    Art { start: 8_906, left: 2, top: 19, width: 17, height: 21, advance: 20 },
    Art { start: 9_263, left: 2, top: 19, width: 14, height: 21, advance: 17 },
    Art { start: 9_557, left: 2, top: 19, width: 13, height: 21, advance: 16 },
    Art { start: 9_830, left: 1, top: 19, width: 19, height: 21, advance: 21 },
    Art { start: 10_229, left: 2, top: 19, width: 17, height: 21, advance: 21 },
    Art { start: 10_586, left: 2, top: 19, width: 4, height: 21, advance: 8 },
    Art { start: 10_670, left: 1, top: 19, width: 13, height: 21, advance: 16 },
    Art { start: 10_943, left: 2, top: 19, width: 17, height: 21, advance: 19 },
    Art { start: 11_300, left: 2, top: 19, width: 13, height: 21, advance: 16 },
    Art { start: 11_573, left: 2, top: 19, width: 22, height: 21, advance: 26 },
    Art { start: 12_035, left: 2, top: 19, width: 17, height: 21, advance: 21 },
    Art { start: 12_392, left: 1, top: 19, width: 19, height: 21, advance: 21 },
    Art { start: 12_791, left: 2, top: 19, width: 15, height: 21, advance: 18 },
    Art { start: 13_106, left: 1, top: 19, width: 19, height: 23, advance: 22 },
    Art { start: 13_543, left: 2, top: 19, width: 16, height: 21, advance: 18 },
    Art { start: 13_879, left: 1, top: 19, width: 16, height: 21, advance: 18 },
    Art { start: 14_215, left: 1, top: 19, width: 17, height: 21, advance: 18 },
    Art { start: 14_572, left: 2, top: 19, width: 17, height: 21, advance: 21 },
    Art { start: 14_929, left: 0, top: 19, width: 20, height: 21, advance: 20 },
    Art { start: 15_349, left: 0, top: 19, width: 28, height: 21, advance: 28 },
    Art { start: 15_937, left: 0, top: 19, width: 19, height: 21, advance: 20 },
    Art { start: 16_336, left: 0, top: 19, width: 19, height: 21, advance: 20 },
    Art { start: 16_735, left: 1, top: 19, width: 16, height: 21, advance: 18 },
    Art { start: 17_071, left: 2, top: 18, width: 7, height: 26, advance: 10 },
    Art { start: 17_253, left: 0, top: 18, width: 10, height: 25, advance: 10 },
    Art { start: 17_503, left: 1, top: 18, width: 7, height: 26, advance: 10 },
    Art { start: 17_685, left: 1, top: 20, width: 12, height: 9, advance: 13 },
    Art { start: 17_793, left: 0, top: 40, width: 13, height: 3, advance: 13 },
    Art { start: 17_832, left: 2, top: 18, width: 6, height: 5, advance: 9 },
    Art { start: 17_862, left: 1, top: 24, width: 13, height: 17, advance: 16 },
    Art { start: 18_083, left: 2, top: 19, width: 14, height: 21, advance: 17 },
    Art { start: 18_377, left: 1, top: 24, width: 14, height: 16, advance: 16 },
    Art { start: 18_601, left: 1, top: 19, width: 15, height: 21, advance: 17 },
    Art { start: 18_916, left: 1, top: 24, width: 15, height: 16, advance: 16 },
    Art { start: 19_156, left: 0, top: 18, width: 11, height: 22, advance: 11 },
    Art { start: 19_398, left: 1, top: 24, width: 15, height: 22, advance: 17 },
    Art { start: 19_728, left: 2, top: 19, width: 13, height: 21, advance: 17 },
    Art { start: 20_001, left: 1, top: 18, width: 5, height: 22, advance: 7 },
    Art { start: 20_111, left: 0, top: 18, width: 6, height: 28, advance: 7 },
    Art { start: 20_279, left: 2, top: 19, width: 14, height: 21, advance: 16 },
    Art { start: 20_573, left: 2, top: 19, width: 4, height: 21, advance: 7 },
    Art { start: 20_657, left: 2, top: 24, width: 21, height: 16, advance: 25 },
    Art { start: 20_993, left: 2, top: 24, width: 13, height: 16, advance: 17 },
    Art { start: 21_201, left: 1, top: 24, width: 15, height: 16, advance: 17 },
    Art { start: 21_441, left: 2, top: 24, width: 14, height: 22, advance: 17 },
    Art { start: 21_749, left: 1, top: 24, width: 15, height: 22, advance: 17 },
    Art { start: 22_079, left: 2, top: 24, width: 9, height: 16, advance: 11 },
    Art { start: 22_223, left: 1, top: 24, width: 13, height: 16, advance: 15 },
    Art { start: 22_431, left: 0, top: 20, width: 9, height: 20, advance: 10 },
    Art { start: 22_611, left: 2, top: 24, width: 13, height: 16, advance: 17 },
    Art { start: 22_819, left: 0, top: 24, width: 16, height: 16, advance: 16 },
    Art { start: 23_075, left: 0, top: 24, width: 23, height: 16, advance: 23 },
    Art { start: 23_443, left: 0, top: 24, width: 15, height: 16, advance: 16 },
    Art { start: 23_683, left: 0, top: 24, width: 16, height: 22, advance: 16 },
    Art { start: 24_035, left: 1, top: 24, width: 13, height: 16, advance: 16 },
    Art { start: 24_243, left: 1, top: 18, width: 10, height: 26, advance: 12 },
    Art { start: 24_503, left: 3, top: 13, width: 4, height: 34, advance: 10 },
    Art { start: 24_639, left: 1, top: 18, width: 10, height: 26, advance: 12 },
    Art { start: 24_899, left: 2, top: 29, width: 15, height: 6, advance: 19 },
];

/// The icons.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum Icon {
    /// `ScreenDarker`.
    ScreenDarker,
    /// `ScreenBrighter`.
    ScreenBrighter,
    /// `Windows`.
    Windows,
    /// `Search`.
    Search,
    /// `KeysDarker`.
    KeysDarker,
    /// `KeysBrighter`.
    KeysBrighter,
    /// `Previous`.
    Previous,
    /// `PlayPause`.
    PlayPause,
    /// `Next`.
    Next,
    /// `Mute`.
    Mute,
    /// `Quieter`.
    Quieter,
    /// `Louder`.
    Louder,
    /// `Menu`.
    Menu,
    /// `Snip`.
    Snip,
    /// `Clipboard`.
    Clipboard,
    /// `Emoji`.
    Emoji,
    /// `Desktop`.
    Desktop,
    /// `Microphone`.
    Microphone,
    /// `Lock`.
    Lock,
    /// `Tasks`.
    Tasks,
    /// `Clock`.
    Clock,
    /// `Deck`.
    Deck,
    /// `Note`.
    Note,
    /// `Cable`.
    Cable,
    /// `Radio`.
    Radio,
    /// `Bluetooth`.
    Bluetooth,
    /// `Charging`.
    Charging,
    /// `Battery`.
    Battery,
    /// `Start`.
    Start,
    /// `Pause`.
    Pause,
    /// `Reset`.
    Reset,
    /// `Download`.
    Download,
}

impl Icon {
    pub(super) const fn art(self) -> Art {
        match self {
            Self::ScreenDarker => Art { start: 24_989, left: 5, top: 18, width: 24, height: 24, advance: 34 },
            Self::ScreenBrighter => {
                Art { start: 25_565, left: 1, top: 14, width: 32, height: 32, advance: 34 }
            }
            Self::Windows => Art { start: 26_589, left: 2, top: 18, width: 30, height: 24, advance: 34 },
            Self::Search => Art { start: 27_309, left: 4, top: 17, width: 28, height: 28, advance: 34 },
            Self::KeysDarker => Art { start: 28_093, left: 4, top: 28, width: 26, height: 12, advance: 34 },
            Self::KeysBrighter => Art { start: 28_405, left: 4, top: 21, width: 26, height: 19, advance: 34 },
            Self::Previous => Art { start: 28_899, left: 2, top: 18, width: 27, height: 24, advance: 34 },
            Self::PlayPause => Art { start: 29_547, left: 4, top: 18, width: 28, height: 24, advance: 34 },
            Self::Next => Art { start: 30_219, left: 5, top: 18, width: 27, height: 24, advance: 34 },
            Self::Mute => Art { start: 30_867, left: 4, top: 18, width: 29, height: 24, advance: 34 },
            Self::Quieter => Art { start: 31_563, left: 4, top: 18, width: 23, height: 24, advance: 34 },
            Self::Louder => Art { start: 32_115, left: 2, top: 18, width: 29, height: 24, advance: 34 },
            Self::Menu => Art { start: 32_811, left: 4, top: 17, width: 26, height: 26, advance: 34 },
            Self::Snip => Art { start: 33_487, left: 4, top: 17, width: 26, height: 26, advance: 34 },
            Self::Clipboard => Art { start: 34_163, left: 5, top: 15, width: 24, height: 30, advance: 34 },
            Self::Emoji => Art { start: 34_883, left: 2, top: 15, width: 30, height: 30, advance: 34 },
            Self::Desktop => Art { start: 35_783, left: 2, top: 17, width: 30, height: 26, advance: 34 },
            Self::Microphone => Art { start: 36_563, left: 2, top: 15, width: 30, height: 30, advance: 34 },
            Self::Lock => Art { start: 37_463, left: 7, top: 15, width: 20, height: 30, advance: 34 },
            Self::Tasks => Art { start: 38_063, left: 1, top: 17, width: 32, height: 26, advance: 34 },
            Self::Clock => Art { start: 38_895, left: 2, top: 15, width: 30, height: 30, advance: 34 },
            Self::Deck => Art { start: 39_795, left: 2, top: 20, width: 30, height: 20, advance: 34 },
            Self::Note => Art { start: 40_395, left: 2, top: 15, width: 28, height: 30, advance: 34 },
            Self::Cable => Art { start: 41_235, left: 8, top: 15, width: 18, height: 30, advance: 34 },
            Self::Radio => Art { start: 41_775, left: 2, top: 19, width: 30, height: 26, advance: 34 },
            Self::Bluetooth => Art { start: 42_555, left: 8, top: 14, width: 18, height: 32, advance: 34 },
            Self::Charging => Art { start: 43_131, left: 5, top: 14, width: 22, height: 32, advance: 34 },
            Self::Battery => Art { start: 43_835, left: 1, top: 22, width: 32, height: 16, advance: 34 },
            Self::Start => Art { start: 44_347, left: 8, top: 17, width: 21, height: 26, advance: 34 },
            Self::Pause => Art { start: 44_893, left: 9, top: 18, width: 16, height: 24, advance: 34 },
            Self::Reset => Art { start: 45_277, left: 4, top: 15, width: 26, height: 28, advance: 34 },
            Self::Download => Art { start: 46_005, left: 4, top: 15, width: 26, height: 30, advance: 34 },
        }
    }
}
