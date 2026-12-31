//! `TrackerRecord`, the buffer trackers travel in between nodes: 256 rows
//! of 128 bytes. Any node that fills it is read as PSN In is.

use crate::{field, Tracker};

pub const ROWS: usize = 256;
pub const BYTES: usize = 128;
pub const ELEMENT: &str = "TrackerRecord";
/// The name's bytes in a row; a longer one is cut at a whole letter.
pub const NAME_BYTES: usize = 32;
pub const WGSL: &str = "struct TrackerRecord {
    id: u32,
    fields: u32,
    validity: f32,
    age: f32,
    position: vec3f,
    time_low: u32,
    speed: vec3f,
    time_high: u32,
    orientation: vec3f,
    acceleration: vec3f,
    target_position: vec3f,
    reserved: u32,
    name: array<u32, 8>,
}";
/// Each field's name, WGSL type, offset, size and alignment.
pub const FIELDS: [(&str, &str, u32, u32, u32); 13] = [
    ("id", "u32", 0, 4, 4),
    ("fields", "u32", 4, 4, 4),
    ("validity", "f32", 8, 4, 4),
    ("age", "f32", 12, 4, 4),
    ("position", "vec3<f32>", 16, 12, 16),
    ("time_low", "u32", 28, 4, 4),
    ("speed", "vec3<f32>", 32, 12, 16),
    ("time_high", "u32", 44, 4, 4),
    ("orientation", "vec3<f32>", 48, 12, 16),
    ("acceleration", "vec3<f32>", 64, 12, 16),
    ("target_position", "vec3<f32>", 80, 12, 16),
    ("reserved", "u32", 92, 4, 4),
    ("name", "array<u32, 8>", 96, 32, 4),
];

/// One row that holds a tracker.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub tracker: Tracker,
    /// Seconds since its last packet.
    pub age: f32,
    pub name: String,
}

/// `text`'s front, at most `bytes` long, cut at a whole letter.
pub fn cut(text: &str, bytes: usize) -> &str {
    let mut end = text.len().min(bytes);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

/// A row's bytes; none holds nobody, and is all zeros.
pub fn write(row: Option<&Row>) -> [u8; BYTES] {
    let mut bytes = [0; BYTES];
    let Some(Row { tracker, age, name }) = row else { return bytes };
    let mut put = |at: usize, value: [u8; 4]| bytes[at..at + 4].copy_from_slice(&value);
    put(0, u32::from(tracker.id).to_le_bytes());
    put(4, (tracker.fields | field::HERE).to_le_bytes());
    put(8, tracker.validity.to_le_bytes());
    put(12, age.to_le_bytes());
    for (at, value) in
        [(16, tracker.position), (32, tracker.speed), (48, tracker.orientation), (64, tracker.acceleration), (80, tracker.target)]
    {
        for (part, number) in value.iter().enumerate() {
            put(at + part * 4, number.to_le_bytes());
        }
    }
    put(28, (tracker.time as u32).to_le_bytes());
    put(44, ((tracker.time >> 32) as u32).to_le_bytes());
    let name = cut(name, NAME_BYTES).as_bytes();
    bytes[96..96 + name.len()].copy_from_slice(name);
    bytes
}

/// The tracker a row holds. Whoever filled the row, what comes out is sound:
/// no field that isn't a finite number, no place absurdly far out.
pub fn read(bytes: &[u8; BYTES]) -> Option<Row> {
    let word = |at: usize| u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]]);
    let number = |at: usize| f32::from_bits(word(at));
    let three = |at: usize| [number(at), number(at + 4), number(at + 8)];
    let fields = word(4);
    if fields == 0 {
        return None;
    }
    let name = &bytes[96..];
    let end = name.iter().position(|byte| *byte == 0).unwrap_or(NAME_BYTES);
    let tracker = Tracker {
        id: word(0).min(u32::from(u16::MAX)) as u16,
        fields: fields & 0x7f,
        position: three(16),
        speed: three(32),
        orientation: three(48),
        validity: number(8),
        acceleration: three(64),
        target: three(80),
        time: u64::from(word(28)) | u64::from(word(44)) << 32,
    };
    let age = number(12);
    Some(Row {
        tracker: tracker.sound(),
        age: if age.is_finite() { age.max(0.0) } else { 0.0 },
        name: String::from_utf8_lossy(&name[..end]).into_owned(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_row_is_read_as_it_was_written() {
        let row = Row {
            tracker: Tracker {
                id: 65535,
                fields: 0x7f,
                position: [1.0, 2.0, 3.0],
                speed: [4.0, 5.0, 6.0],
                orientation: [7.0, 8.0, 9.0],
                validity: 0.5,
                acceleration: [10.0, 11.0, 12.0],
                target: [13.0, 14.0, 15.0],
                time: 0x0123_4567_89ab_cdef,
            },
            age: 0.25,
            name: "Anna".into(),
        };
        assert_eq!(read(&write(Some(&row))), Some(row));
        assert_eq!(write(None), [0; BYTES]);
        assert_eq!(read(&[0; BYTES]), None);
    }

    /// Id 0 with no field at all is a tracker still.
    #[test]
    fn a_tracker_that_says_nothing_has_a_row() {
        let row = Row { tracker: Tracker::default(), age: 0.0, name: String::new() };
        assert_eq!(read(&write(Some(&row))), Some(row));
    }

    #[test]
    fn a_long_name_is_cut_at_a_whole_letter() {
        let row = |name: &str| Row { tracker: Tracker::default(), age: 0.0, name: name.into() };
        let long = "\u{e9}".repeat(20);
        assert_eq!(read(&write(Some(&row(&long)))).unwrap().name, "\u{e9}".repeat(16));
        let odd = format!("a{long}");
        assert_eq!(read(&write(Some(&row(&odd)))).unwrap().name, format!("a{}", "\u{e9}".repeat(15)));
    }

    #[test]
    fn a_row_another_node_filled_badly_reads_sound() {
        let mut bytes = write(Some(&Row { tracker: Tracker { fields: 0x7f, ..Tracker::default() }, age: 0.0, name: String::new() }));
        bytes[16..20].copy_from_slice(&f32::NAN.to_le_bytes());
        bytes[12..16].copy_from_slice(&f32::NAN.to_le_bytes());
        let row = read(&bytes).unwrap();
        assert_eq!((row.tracker.fields, row.tracker.position, row.age), (0x7e, [0.0; 3], 0.0));
    }

    #[test]
    fn the_fields_stand_where_they_are_written() {
        // WGSL's own rule: each field at the next multiple of its alignment.
        let mut end: u32 = 0;
        for (name, _, offset, size, alignment) in FIELDS {
            assert_eq!(offset, end.next_multiple_of(alignment), "{name}");
            assert!(WGSL.contains(&format!(" {name}: ")), "{name}");
            end = offset + size;
        }
        assert_eq!(end as usize, BYTES);
    }
}
