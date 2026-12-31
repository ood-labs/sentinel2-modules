//! MIDI messages, and how a control's movement becomes a value: directly,
//! by picking up the value it finds, or step by step for an endless knob.

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Cc,
    Note,
    PitchBend,
    Aftertouch,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    Absolute,
    Pickup,
    Relative,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Encoding {
    TwosComplement,
    BinaryOffset,
    SignedBit,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Message {
    pub kind: Kind,
    pub channel: u8,
    pub number: u8,
    pub raw: u16,
    pub status: u8,
    pub timestamp_ns: u64,
}

impl Message {
    /// Host input delivers complete messages; running-status assembly belongs
    /// to the device backend. Reject malformed/truncated packets before indexing.
    pub fn parse(bytes: &[u8], timestamp_ns: u64) -> Option<Self> {
        let status = *bytes.first()?;
        let command = status >> 4;
        let kind = match command {
            8 | 9 => Kind::Note,
            11 => Kind::Cc,
            14 => Kind::PitchBend,
            10 | 13 => Kind::Aftertouch,
            _ => return None,
        };
        let size = if command == 13 { 2 } else { 3 };
        if bytes.len() != size || bytes.get(1..).is_none_or(|tail| tail.iter().any(|byte| *byte > 127)) {
            return None;
        }
        let first = *bytes.get(1)?;
        let second = *bytes.get(2).unwrap_or(&0);
        let number = if matches!(command, 13 | 14) {
            0
        } else {
            first
        };
        let raw = match command {
            8 => 0,
            13 => first as u16,
            14 => first as u16 | ((second as u16) << 7),
            _ => second as u16,
        };
        Some(Self {
            kind,
            channel: (status & 15) + 1,
            number,
            raw,
            status,
            timestamp_ns,
        })
    }

    pub fn note_off(self) -> bool {
        self.kind == Kind::Note && self.raw == 0
    }

    /// The Event kind Sentinel's nodes know this message by.
    pub fn event_type(self) -> u16 {
        match self.kind {
            Kind::Note => {
                if self.note_off() {
                    3
                } else {
                    2
                }
            }
            Kind::Cc => 4,
            Kind::PitchBend => 6,
            Kind::Aftertouch => 7,
        }
    }
}

impl Kind {
    pub fn minimum(self) -> f32 {
        if self == Self::PitchBend {
            -1.0
        } else {
            0.0
        }
    }
}

pub fn relative_step(raw: u8, encoding: Encoding) -> i16 {
    let raw = (raw & 127) as i16;
    match encoding {
        Encoding::TwosComplement => {
            if raw < 64 {
                raw
            } else {
                raw - 128
            }
        }
        Encoding::BinaryOffset => raw - 64,
        Encoding::SignedBit => {
            if raw & 64 != 0 {
                -(raw & 63)
            } else {
                raw
            }
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Mapping {
    pub value: f32,
    pub previous: Option<f32>,
    pub tracking: bool,
}

impl Mapping {
    pub fn reset(&mut self, held: f32) {
        *self = Self {
            value: held,
            previous: None,
            tracking: false,
        };
    }

    pub fn apply(
        &mut self,
        message: Message,
        mode: Mode,
        encoding: Encoding,
        sensitivity: f32,
    ) -> f32 {
        let raw = message.raw as f32;
        let physical = if message.kind == Kind::PitchBend {
            (raw - 8192.0) / if raw < 8192.0 { 8192.0 } else { 8191.0 }
        } else {
            raw / 127.0
        };
        match mode {
            Mode::Relative => {
                self.value = (self.value
                    + relative_step((message.raw & 127) as u8, encoding) as f32 * sensitivity
                        / 127.0)
                    .clamp(message.kind.minimum(), 1.0);
            }
            Mode::Absolute => self.value = physical,
            Mode::Pickup => {
                let epsilon = if message.kind == Kind::PitchBend {
                    1.0 / 8191.0
                } else {
                    0.5 / 127.0
                };
                if !self.tracking
                    && ((physical - self.value).abs() <= epsilon
                        || self.previous.is_some_and(|previous| {
                            (previous - self.value) * (physical - self.value) <= 0.0
                        }))
                {
                    self.tracking = true;
                }
                if self.tracking {
                    self.value = physical;
                }
            }
        }
        self.previous = Some(physical);
        self.value
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn cc(raw: u8) -> Message {
        Message::parse(&[0xb0, 7, raw], 123).unwrap()
    }
    #[test]
    fn messages_preserve_channel_number_raw_status_and_timestamp() {
        let note = Message::parse(&[0x9f, 60, 0], 987).unwrap();
        assert!(note.note_off());
        assert_eq!(note.event_type(), 3);
        for (bytes, expected) in [
            (&[0x90, 60, 1][..], 2),
            (&[0xb0, 7, 0], 4),
            (&[0xe0, 0, 0], 6),
            (&[0xd0, 0], 7),
        ] {
            assert_eq!(Message::parse(bytes, 0).unwrap().event_type(), expected);
        }
        assert_eq!(
            (
                note.channel,
                note.number,
                note.raw,
                note.status,
                note.timestamp_ns
            ),
            (16, 60, 0, 0x9f, 987)
        );
        assert_eq!(Message::parse(&[0x80, 60, 127], 0).unwrap().raw, 0);
        assert_eq!(Message::parse(&[0xe0, 127, 127], 0).unwrap().raw, 16383);
        assert_eq!(Message::parse(&[0xd2, 99], 0).unwrap().number, 0);
        assert_eq!(Message::parse(&[0xa2, 41, 99], 0).unwrap().number, 41);
        for bytes in [
            &[][..],
            &[0xb0],
            &[0xb0, 7],
            &[0xb0, 7, 128],
            &[0xd0, 5, 6],
            &[0xf8],
            &[0x70, 1, 1],
        ] {
            assert!(Message::parse(bytes, 0).is_none(), "{bytes:?}");
        }
    }
    #[test]
    fn relative_encoding_boundary_vectors_and_sensitivity() {
        for (encoding, expected) in [
            (Encoding::TwosComplement, [0, 1, 63, -64, -63, -1]),
            (Encoding::BinaryOffset, [-64, -63, -1, 0, 1, 63]),
            (Encoding::SignedBit, [0, 1, 63, 0, -1, -63]),
        ] {
            assert_eq!(
                [0, 1, 63, 64, 65, 127].map(|v| relative_step(v, encoding)),
                expected
            );
        }
        let mut mapping = Mapping::default();
        mapping.reset(0.5);
        let value = mapping.apply(cc(1), Mode::Relative, Encoding::TwosComplement, 2.0);
        assert!((value - (0.5 + 2.0 / 127.0)).abs() < 1e-6);
        assert_eq!(
            mapping.apply(cc(63), Mode::Relative, Encoding::TwosComplement, 10.0),
            1.0
        );
        assert_eq!(
            mapping.apply(cc(64), Mode::Relative, Encoding::TwosComplement, 10.0),
            0.0
        );
    }
    #[test]
    fn pickup_waits_for_crossing_from_either_side_and_resets_on_software_edit() {
        for (first, same_side, crossed) in [(20, 30, 80), (100, 90, 50)] {
            let mut mapping = Mapping::default();
            mapping.reset(0.5);
            for raw in [first, same_side] {
                assert_eq!(
                    mapping.apply(cc(raw), Mode::Pickup, Encoding::TwosComplement, 1.0),
                    0.5
                );
                assert!(!mapping.tracking);
            }
            assert_eq!(
                mapping.apply(cc(crossed), Mode::Pickup, Encoding::TwosComplement, 1.0),
                crossed as f32 / 127.0
            );
            assert!(mapping.tracking);
            mapping.reset(0.75);
            assert_eq!(
                mapping.apply(cc(20), Mode::Pickup, Encoding::TwosComplement, 1.0),
                0.75
            );
            assert!(!mapping.tracking);
        }
    }
    #[test]
    fn pitch_bend_has_exact_endpoints_and_center() {
        let mut mapping = Mapping::default();
        for (bytes, value) in [
            ([0xe0, 0, 0], -1.0),
            ([0xe0, 0, 64], 0.0),
            ([0xe0, 127, 127], 1.0),
        ] {
            assert_eq!(
                mapping.apply(
                    Message::parse(&bytes, 0).unwrap(),
                    Mode::Absolute,
                    Encoding::TwosComplement,
                    1.0
                ),
                value
            );
        }
    }
}
