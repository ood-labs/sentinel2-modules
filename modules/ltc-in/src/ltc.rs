//! SMPTE linear timecode read from sound: an 80-bit word a frame in biphase mark code, a change of sign at each bit's
//! edge and a second one in the middle of a 1, so the signal's polarity says nothing. A word ends in the sync word
//! 0011111111111101.
//!
//! The signal's changes are found against its own level, the length of a bit is learnt and followed from half to double
//! speed, and each whole word is given with the place where it ended, counted in the source's own frames of sound. A word
//! ends with the frame it names, so there the source stands at that frame's end.

/// The rates a word can carry. The drop flag says 29.97; whether 30 is really 29.97 without it no word says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rate {
    Fps24,
    Fps25,
    Fps2997Drop,
    Fps30,
}

impl Rate {
    pub fn name(self) -> &'static str {
        match self {
            Self::Fps24 => "24",
            Self::Fps25 => "25",
            Self::Fps2997Drop => "29.97df",
            Self::Fps30 => "30",
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Label {
    pub hours: u8,
    pub minutes: u8,
    pub seconds: u8,
    pub frames: u8,
}

impl Label {
    pub fn text(self, rate: Rate) -> String {
        let mark = if rate == Rate::Fps2997Drop { ';' } else { ':' };
        format!("{:02}:{:02}:{:02}{mark}{:02}", self.hours, self.minutes, self.seconds, self.frames)
    }
}

/// A word heard.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Heard {
    pub label: Label,
    pub rate: Rate,
    /// Where its last bit ended, in frames on the sound's own clock.
    pub ended: f64,
}

/// Words read before they are heard: what a node here renders reaches a listener ahead of its playing, so each waits for its moment.
#[derive(Debug, Default)]
pub struct Waiting {
    words: std::collections::VecDeque<(Heard, u64)>,
    last_ns: u64,
}

impl Waiting {
    /// Keeps a word that is heard at `at_ns`, never before the word it follows.
    pub fn put(&mut self, heard: Heard, at_ns: u64) {
        self.last_ns = self.last_ns.max(at_ns);
        self.words.push_back((heard, self.last_ns));
    }

    /// The next word heard by `now_ns`, with its moment.
    pub fn take(&mut self, now_ns: u64) -> Option<(Heard, u64)> {
        self.words.pop_front_if(|(_, at)| *at <= now_ns)
    }
}

/// Bits 64 to 79, in the order they are sent.
const SYNC: u16 = 0b0011_1111_1111_1101;
/// A quieter signal than this, -54 dBFS at its peak, is silence.
const FLOOR: f32 = 0.002;

#[derive(Debug, Default)]
pub struct Decoder {
    sample_rate: f64,
    /// The frame the next sample should have.
    next: u64,
    envelope: f32,
    before: f32,
    /// The signal's side, none before it was on either.
    high: Option<bool>,
    last_edge: Option<f64>,
    bits: Bits,
    pace: Pace,
}

/// The changes of sign as bits, and the last 80 of those.
#[derive(Debug, Default)]
struct Bits {
    /// Samples a bit; none while it is learnt.
    period: Option<f64>,
    learning: Vec<f64>,
    /// The first half of a 1, waiting for its second.
    half: Option<f64>,
    word: u128,
    count: u32,
}

/// What the labels say of the rate.
#[derive(Debug, Default)]
struct Pace {
    before: Option<Label>,
    /// The highest frame number in this second, and the one that closed the last whole second.
    highest: u8,
    closed: Option<u8>,
}

impl Decoder {
    /// Reads `samples`, the first of them frame `start` of the source's sound. Frames that are missing, or a new sample
    /// rate, begin it again.
    pub fn read(&mut self, samples: impl IntoIterator<Item = f32>, start: u64, sample_rate: u32, heard: &mut Vec<Heard>) {
        let rate = f64::from(sample_rate);
        if rate <= 0.0 {
            return;
        }
        if rate != self.sample_rate || start != self.next {
            *self = Self { sample_rate: rate, next: start, ..Self::default() };
        }
        // It falls to a third in 50 ms.
        let decay = (-1.0 / (0.05 * rate)).exp() as f32;
        for x in samples {
            let x = if x.is_finite() { x } else { 0.0 };
            let at = self.next as f64;
            self.next += 1;
            self.envelope = x.abs().max(self.envelope * decay);
            if self.envelope < FLOOR {
                // Silence: a word it falls in is no word.
                (self.high, self.last_edge, self.bits) = (None, None, Bits::default());
                self.before = x;
                continue;
            }
            let level = 0.25 * self.envelope;
            let crossed = match self.high {
                Some(true) | None if x < -level => Some(false),
                Some(false) | None if x > level => Some(true),
                _ => None,
            };
            if let Some(high) = crossed {
                // Where the sound passed the level, between the sample before and this one.
                let level = if high { level } else { -level };
                let span = x - self.before;
                let part = if span.abs() > 1e-9 { f64::from((level - self.before) / span).clamp(0.0, 1.0) } else { 1.0 };
                if self.high.replace(high).is_some() {
                    self.edge(at - 1.0 + part, heard);
                }
            }
            self.before = x;
        }
    }

    fn edge(&mut self, at: f64, heard: &mut Vec<Heard>) {
        let Some(before) = self.last_edge.replace(at) else { return };
        let Some(word) = self.bits.interval(at - before, self.sample_rate) else { return };
        let digits = |first: u32, units: u32, tens: u32| {
            let part = |from: u32, wide: u32| ((word >> from) & ((1 << wide) - 1)) as u8;
            part(first, units) + 10 * part(first + 8, tens)
        };
        let label = Label { hours: digits(48, 4, 2), minutes: digits(32, 4, 3), seconds: digits(16, 4, 3), frames: digits(0, 4, 2) };
        let units = [0, 16, 32, 48].map(|first| (word >> first) & 15);
        if label.hours > 23 || label.minutes > 59 || label.seconds > 59 || label.frames > 29 || units.iter().any(|digit| *digit > 9) {
            return;
        }
        let pace = self.sample_rate / (80.0 * self.bits.period.unwrap_or(f64::INFINITY));
        let rate = self.pace.rate(word >> 10 & 1 == 1, label, pace);
        heard.push(Heard { label, rate, ended: at });
    }
}

impl Bits {
    /// Takes the time between two changes of sign, and gives the word it completes, its first bit lowest.
    fn interval(&mut self, d: f64, sample_rate: f64) -> Option<u128> {
        if d <= 0.0 {
            return None;
        }
        // From 30 frames at double speed, with room, to 24 at half.
        let (shortest, longest) = (sample_rate / (80.0 * 30.0 * 2.5), sample_rate / (80.0 * 24.0 * 0.4));
        let Some(period) = self.period else {
            if d < 0.4 * shortest || d > longest {
                self.learning.clear();
                return None;
            }
            self.learning.push(d);
            if self.learning.len() >= 24 {
                // A word holds many zeros, each a whole bit between two changes: the longest of these is the bit.
                self.learning.sort_by(f64::total_cmp);
                self.period = Some(self.learning[self.learning.len() * 9 / 10]);
                self.learning.clear();
                self.half = None;
            }
            return None;
        };
        let part = d / period;
        if (0.75..1.5).contains(&part) {
            self.half = None;
            self.period = Some(period + 0.1 * (d - period));
            self.bit(false)
        } else if (0.25..0.75).contains(&part) {
            let Some(first) = self.half.take() else {
                self.half = Some(d);
                return None;
            };
            self.period = Some(period + 0.1 * (first + d - period));
            self.bit(true)
        } else if (1.5..3.0).contains(&part) {
            // A change was lost, or the tape is spliced. The bit's length holds, and the next sync word finds the place.
            self.half = None;
            self.count = 0;
            None
        } else {
            // Silence, or another speed: the bit is learnt again.
            *self = Self::default();
            None
        }
    }

    fn bit(&mut self, one: bool) -> Option<u128> {
        self.word = (self.word >> 1) | (u128::from(one) << 79);
        self.count = (self.count + 1).min(80);
        let sync = (self.word >> 64) as u16;
        if self.count < 80 || sync.reverse_bits() != SYNC {
            return None;
        }
        self.count = 0;
        Some(self.word)
    }
}

impl Pace {
    /// The rate, by the drop flag, then by the last frame number of a whole second, whatever its speed. Before the first
    /// whole second it is read from `pace`, the words a second, as if the source ran at its own speed.
    fn rate(&mut self, drop: bool, label: Label, pace: f64) -> Rate {
        let before = self.before.replace(label);
        if before.is_some_and(|before| label.frames == 0 && before.frames == self.highest && (before.seconds + 1) % 60 == label.seconds) {
            self.closed = Some(self.highest);
        }
        let same_second = before.is_some_and(|before| before.seconds == label.seconds && label.frames >= before.frames);
        self.highest = if same_second { self.highest.max(label.frames) } else { label.frames };
        if drop {
            return Rate::Fps2997Drop;
        }
        if self.highest >= 25 {
            return Rate::Fps30;
        }
        match self.closed {
            Some(25..) => return Rate::Fps30,
            Some(24) => return Rate::Fps25,
            Some(_) => return if self.highest == 24 { Rate::Fps25 } else { Rate::Fps24 },
            None => {}
        }
        match pace {
            27.5.. => Rate::Fps30,
            ..24.5 if self.highest < 24 => Rate::Fps24,
            _ => Rate::Fps25,
        }
    }
}

#[cfg(test)]
#[path = "ltc_tests.rs"]
mod tests;
