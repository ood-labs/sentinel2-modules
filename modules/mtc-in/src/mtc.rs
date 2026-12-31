//! MIDI Time Code as the MIDI Manufacturers Association's document writes it, read from a port's messages.
//!
//! A sender that runs says a label over eight quarter-frame messages (`F1 0nnn dddd`), one digit's part in each, four
//! messages a frame. The eight spell the frame at which the first was sent, so its label is two frames old once it is
//! whole: from there each message is its own quarter of a frame, and its label is put right by its place among the
//! eight. A sender that jumps or stands says the whole label in one message (`F0 7F <device> 01 01 hh mm ss ff F7`).

/// The four rates it carries, by their number in the hours' byte.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rate {
    Fps24,
    Fps25,
    /// 29.97, two frame numbers left out each minute but in each tenth.
    Fps2997Drop,
    Fps30,
}

impl Rate {
    fn of(number: u8) -> Self {
        [Self::Fps24, Self::Fps25, Self::Fps2997Drop, Self::Fps30][usize::from(number & 3)]
    }

    fn frames(self) -> u8 {
        match self {
            Self::Fps24 => 24,
            Self::Fps25 => 25,
            Self::Fps2997Drop | Self::Fps30 => 30,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Fps24 => "24",
            Self::Fps25 => "25",
            Self::Fps2997Drop => "29.97df",
            Self::Fps30 => "30",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Label {
    pub hours: u8,
    pub minutes: u8,
    pub seconds: u8,
    pub frames: u8,
}

impl Label {
    fn is_valid(self, rate: Rate) -> bool {
        let dropped = rate == Rate::Fps2997Drop && self.frames < 2 && self.seconds == 0 && self.minutes % 10 != 0;
        self.hours < 24 && self.minutes < 60 && self.seconds < 60 && self.frames < rate.frames() && !dropped
    }

    /// The label of the next frame, the last of a day followed by the first.
    fn next(self, rate: Rate) -> Self {
        let Self { mut hours, mut minutes, mut seconds, mut frames } = self;
        frames += 1;
        if frames >= rate.frames() {
            (frames, seconds) = (0, seconds + 1);
        }
        if seconds == 60 {
            (seconds, minutes) = (0, minutes + 1);
        }
        if minutes == 60 {
            (minutes, hours) = (0, (hours + 1) % 24);
        }
        let next = Self { hours, minutes, seconds, frames };
        if next.is_valid(rate) {
            next
        } else {
            Self { frames: 2, ..next }
        }
    }

    /// `01:02:03:04`, a semicolon before the frames where numbers are left out.
    pub fn text(self, rate: Rate) -> String {
        let mark = if rate == Rate::Fps2997Drop { ';' } else { ':' };
        format!("{:02}:{:02}:{:02}{mark}{:02}", self.hours, self.minutes, self.seconds, self.frames)
    }
}

/// What one message said.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Heard {
    pub label: Label,
    pub rate: Rate,
    /// How far into the frame, in quarters of one.
    pub subframe: f64,
    /// A place named without running from it.
    pub locate: bool,
}

#[derive(Debug, Default)]
pub struct Decoder {
    pieces: [u8; 8],
    /// Pieces heard in order since the last first one.
    heard: usize,
    /// The label at the first piece of these eight, once eight have said one.
    group: Option<(Label, Rate)>,
}

impl Decoder {
    /// Reads one MIDI message; nothing for one that says no timecode yet.
    pub fn read(&mut self, bytes: &[u8]) -> Option<Heard> {
        match bytes {
            [0xf1, data] => self.quarter(*data),
            [0xf0, 0x7f, _, 0x01, 0x01, hours, minutes, seconds, frames, 0xf7] => {
                *self = Self::default();
                let rate = Rate::of(hours >> 5);
                let label = Label { hours: hours & 31, minutes: *minutes, seconds: *seconds, frames: *frames };
                label.is_valid(rate).then_some(Heard { label, rate, subframe: 0.0, locate: true })
            }
            _ => None,
        }
    }

    fn quarter(&mut self, data: u8) -> Option<Heard> {
        let piece = usize::from(data >> 4 & 7);
        if piece == 0 && self.heard == 8 {
            // Eight quarters later: two frames on.
            self.group = self.group.map(|(label, rate)| (label.next(rate).next(rate), rate));
            self.heard = 0;
        } else if piece != self.heard {
            // One lost, or a tape wound backwards: a whole label is waited for.
            (self.group, self.heard) = (None, 0);
            if piece != 0 {
                return None;
            }
        }
        self.pieces[piece] = data & 15;
        self.heard += 1;
        if self.heard == 8 {
            let digits = |low: usize, mask: u8| self.pieces[low] | (self.pieces[low + 1] & mask) << 4;
            let label = Label { frames: digits(0, 1), seconds: digits(2, 3), minutes: digits(4, 3), hours: digits(6, 1) };
            let rate = Rate::of(self.pieces[7] >> 1);
            self.group = label.is_valid(rate).then_some((label, rate));
        }
        let (label, rate) = self.group?;
        let label = if piece < 4 { label } else { label.next(rate) };
        Some(Heard { label, rate, subframe: (piece % 4) as f64 / 4.0, locate: false })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn label(text: &str) -> Label {
        let part = |at: usize| text[at..at + 2].parse().unwrap();
        Label { hours: part(0), minutes: part(3), seconds: part(6), frames: part(9) }
    }

    /// The eight messages that say `text`.
    fn eight(text: &str, rate: u8) -> Vec<[u8; 2]> {
        let at = label(text);
        let hours = at.hours | rate << 5;
        [at.frames, at.seconds, at.minutes, hours]
            .iter()
            .flat_map(|value| [value & 15, value >> 4])
            .enumerate()
            .map(|(piece, digit)| [0xf1, (piece as u8) << 4 | digit])
            .collect()
    }

    /// What each message says, as `label+quarters`.
    fn said(decoder: &mut Decoder, messages: &[[u8; 2]]) -> Vec<String> {
        messages
            .iter()
            .map(|bytes| match decoder.read(bytes) {
                Some(it) => format!("{}+{}", it.label.text(it.rate), it.subframe * 4.0),
                None => "-".into(),
            })
            .collect()
    }

    #[test]
    fn a_label_spelled_over_two_frames_is_put_right_by_its_place() {
        let mut decoder = Decoder::default();
        let first = said(&mut decoder, &eight("01:02:03:22", 1));
        assert_eq!(first[..7], ["-"; 7]);
        assert_eq!(first[7], "01:02:03:23+3", "the frame after the one it spells, in its last quarter");
        let then = said(&mut decoder, &eight("01:02:03:24", 1));
        assert_eq!(then[0], "01:02:03:24+0");
        assert_eq!(then[3..5], ["01:02:03:24+3", "01:02:04:00+0"]);
    }

    #[test]
    fn it_is_heard_from_any_piece_and_a_lost_one_waits_for_a_whole_label() {
        let mut decoder = Decoder::default();
        assert_eq!(said(&mut decoder, &eight("00:00:00:08", 0)[3..]), ["-"; 5]);
        assert_eq!(said(&mut decoder, &eight("00:00:00:10", 0))[7], "00:00:00:11+3");
        let mut lost = eight("00:00:00:12", 0);
        lost.remove(2);
        assert_eq!(said(&mut decoder, &lost), ["00:00:00:12+0", "00:00:00:12+1", "-", "-", "-", "-", "-"]);
        assert_eq!(said(&mut decoder, &eight("00:00:00:14", 0))[7], "00:00:00:15+3");
    }

    #[test]
    fn a_tape_wound_backwards_says_nothing() {
        let mut decoder = Decoder::default();
        said(&mut decoder, &eight("00:00:10:00", 3));
        for frames in [28, 26, 24] {
            let mut back = eight(&format!("00:00:09:{frames}"), 3);
            back.reverse();
            assert_eq!(said(&mut decoder, &back), ["-"; 8]);
        }
    }

    #[test]
    fn a_jump_inside_a_run_is_heard_once_it_is_whole() {
        let mut decoder = Decoder::default();
        said(&mut decoder, &eight("00:00:01:00", 3));
        assert_eq!(said(&mut decoder, &eight("10:00:00:00", 3))[7], "10:00:00:01+3");
    }

    #[test]
    fn a_minute_of_drop_frame_leaves_its_two_numbers_out() {
        let mut at = label("00:00:59:28");
        let mut seen = Vec::new();
        for _ in 0..3 {
            at = at.next(Rate::Fps2997Drop);
            seen.push(at.text(Rate::Fps2997Drop));
        }
        assert_eq!(seen, ["00:00:59;29", "00:01:00;02", "00:01:00;03"]);
        assert_eq!(label("00:09:59:29").next(Rate::Fps2997Drop).text(Rate::Fps2997Drop), "00:10:00;00");
        assert_eq!(label("23:59:59:24").next(Rate::Fps25).text(Rate::Fps25), "00:00:00:00");
    }

    #[test]
    fn a_whole_label_names_a_place_and_one_that_names_no_frame_is_left() {
        let mut decoder = Decoder::default();
        let full = |hours: u8, frames: u8| [0xf0, 0x7f, 0x7f, 1, 1, hours, 2, 3, frames, 0xf7];
        let heard = decoder.read(&full(1 | 1 << 5, 4)).unwrap();
        assert_eq!((heard.label.text(heard.rate).as_str(), heard.rate.name(), heard.locate), ("01:02:03:04", "25", true));
        assert_eq!(decoder.read(&full(1 | 1 << 5, 25)), None);
        for other in [&[0x90, 60, 100][..], &[0xf8], &[0xf1], &[], &[0xf0, 0x7e, 0x7f, 6, 1, 0xf7]] {
            assert_eq!(decoder.read(other), None, "{other:?}");
        }
    }
}
