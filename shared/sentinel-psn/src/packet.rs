//! PSN's packets. Each is a chunk that holds chunks: a 32-bit little-endian
//! header of an id (16 bits), the length of what follows (15 bits) and
//! whether that is chunks again (1 bit).
//!
//! A reader takes the ids it knows and passes over the rest, and reads only
//! the front of a chunk longer than it knows, as the protocol asks of it.

use crate::Tracker;

/// The longest packet the protocol sends.
pub const MAX_BYTES: usize = 1500;

const DATA: u16 = 0x6755;
const INFO: u16 = 0x6756;
const HEADER: u16 = 0;
const DATA_LIST: u16 = 1;
const INFO_SYSTEM: u16 = 1;
const INFO_LIST: u16 = 2;
const INFO_NAME: u16 = 0;
const HEADER_BYTES: usize = 12;
const CHUNK_BYTES: usize = 4;

/// What every packet opens with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Header {
    /// Microseconds since its system started.
    pub time: u64,
    pub version: (u8, u8),
    /// One frame is one moment of every tracker, in as many packets as it
    /// takes.
    pub frame: u8,
    pub packets: u8,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Packet {
    /// Where the trackers are.
    Data { header: Header, trackers: Vec<Tracker> },
    /// What the system and its trackers are called.
    Info { header: Header, system: String, names: Vec<(u16, String)> },
}

/// Why bytes are no packet of PSN 2.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fault {
    /// They open with another id.
    NotPsn,
    /// A length runs past the bytes that hold it.
    Cut,
    /// Another version, which reads otherwise.
    Version(u8),
}

struct Chunk<'a> {
    id: u16,
    body: &'a [u8],
}

/// The chunks of `bytes`, one after another. A length past the end is a
/// fault; bytes after the last whole header are none.
struct Chunks<'a>(&'a [u8]);

impl<'a> Iterator for Chunks<'a> {
    type Item = Result<Chunk<'a>, Fault>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.0.is_empty() {
            return None;
        }
        let bytes = std::mem::take(&mut self.0);
        let Some((head, rest)) = bytes.split_at_checked(CHUNK_BYTES) else { return Some(Err(Fault::Cut)) };
        let word = u32::from_le_bytes([head[0], head[1], head[2], head[3]]);
        let Some((body, rest)) = rest.split_at_checked((word >> 16 & 0x7fff) as usize) else { return Some(Err(Fault::Cut)) };
        self.0 = rest;
        Some(Ok(Chunk { id: word as u16, body }))
    }
}

fn numbers<const N: usize>(body: &[u8]) -> Result<[f32; N], Fault> {
    let mut read = [0.0; N];
    for (at, number) in read.iter_mut().enumerate() {
        let four = body.get(at * 4..at * 4 + 4).ok_or(Fault::Cut)?;
        *number = f32::from_le_bytes([four[0], four[1], four[2], four[3]]);
    }
    Ok(read)
}

fn time(body: &[u8]) -> Result<u64, Fault> {
    let eight = body.first_chunk::<8>().ok_or(Fault::Cut)?;
    Ok(u64::from_le_bytes(*eight))
}

fn header(body: &[u8]) -> Result<Header, Fault> {
    let rest = body.get(8..HEADER_BYTES).ok_or(Fault::Cut)?;
    Ok(Header { time: time(body)?, version: (rest[0], rest[1]), frame: rest[2], packets: rest[3] })
}

/// A name as it is shown: to its first zero, without what cannot be drawn.
fn name(body: &[u8]) -> String {
    let end = body.iter().position(|byte| *byte == 0).unwrap_or(body.len());
    String::from_utf8_lossy(&body[..end]).chars().filter(|letter| !letter.is_control()).collect::<String>().trim().to_string()
}

fn tracker(id: u16, body: &[u8]) -> Result<Tracker, Fault> {
    let mut read = Tracker { id, ..Tracker::default() };
    for chunk in Chunks(body) {
        let Chunk { id, body } = chunk?;
        match id {
            0 => read.position = numbers(body)?,
            1 => read.speed = numbers(body)?,
            2 => read.orientation = numbers(body)?,
            3 => [read.validity] = numbers(body)?,
            4 => read.acceleration = numbers(body)?,
            5 => read.target = numbers(body)?,
            6 => read.time = time(body)?,
            _ => continue,
        }
        read.fields |= 1 << id;
    }
    Ok(read)
}

/// Reads one datagram.
pub fn decode(bytes: &[u8]) -> Result<Packet, Fault> {
    let root = Chunks(bytes).next().ok_or(Fault::NotPsn)?;
    let known = bytes.get(..2).is_some_and(|id| [DATA, INFO].contains(&u16::from_le_bytes([id[0], id[1]])));
    if !known {
        return Err(Fault::NotPsn);
    }
    let root = root?;
    let mut head = None;
    let (mut trackers, mut system, mut names) = (Vec::new(), String::new(), Vec::new());
    for chunk in Chunks(root.body) {
        let Chunk { id, body } = chunk?;
        match (root.id, id) {
            (_, HEADER) => {
                let read = header(body)?;
                if read.version.0 != 2 {
                    return Err(Fault::Version(read.version.0));
                }
                head = Some(read);
            }
            (DATA, DATA_LIST) => {
                for one in Chunks(body) {
                    let one = one?;
                    trackers.push(tracker(one.id, one.body)?);
                }
            }
            (INFO, INFO_SYSTEM) => system = name(body),
            (INFO, INFO_LIST) => {
                for one in Chunks(body) {
                    let one = one?;
                    for part in Chunks(one.body) {
                        let part = part?;
                        if part.id == INFO_NAME {
                            names.push((one.id, name(part.body)));
                        }
                    }
                }
            }
            _ => {}
        }
    }
    let header = head.ok_or(Fault::Cut)?;
    Ok(if root.id == DATA { Packet::Data { header, trackers } } else { Packet::Info { header, system, names } })
}

fn chunk(id: u16, body: &[u8], holds: bool) -> Vec<u8> {
    debug_assert!(body.len() <= 0x7fff);
    let word = u32::from(id) | (body.len() as u32) << 16 | u32::from(holds) << 31;
    let mut bytes = word.to_le_bytes().to_vec();
    bytes.extend_from_slice(body);
    bytes
}

/// The packets of one frame that carry `parts`, each no longer than
/// [`MAX_BYTES`]. `front` goes in each of them.
fn frame(root: u16, list: u16, front: &[u8], parts: &[Vec<u8>], time: u64, frame: u8) -> Vec<Vec<u8>> {
    let room = MAX_BYTES - 3 * CHUNK_BYTES - HEADER_BYTES - front.len();
    let mut bodies: Vec<Vec<u8>> = vec![Vec::new()];
    for part in parts {
        if bodies.last().is_some_and(|body| !body.is_empty() && body.len() + part.len() > room) {
            bodies.push(Vec::new());
        }
        if let Some(body) = bodies.last_mut() {
            body.extend_from_slice(part);
        }
    }
    let packets = bodies.len().min(255) as u8;
    let header = [&time.to_le_bytes()[..], &[2, 3, frame, packets]].concat();
    let packed = |body: &Vec<u8>| chunk(root, &[chunk(HEADER, &header, false), front.to_vec(), chunk(list, body, true)].concat(), true);
    bodies.iter().map(packed).collect()
}

/// The packets that say where `trackers` are: each with the fields it has.
pub fn encode_data(trackers: &[Tracker], time: u64, number: u8) -> Vec<Vec<u8>> {
    let one = |tracker: &Tracker| {
        let floats = |values: &[f32]| values.iter().flat_map(|value| value.to_le_bytes()).collect::<Vec<u8>>();
        let mut body = Vec::new();
        for (id, bytes) in [
            (0, floats(&tracker.position)),
            (1, floats(&tracker.speed)),
            (2, floats(&tracker.orientation)),
            (3, floats(&[tracker.validity])),
            (4, floats(&tracker.acceleration)),
            (5, floats(&tracker.target)),
            (6, tracker.time.to_le_bytes().to_vec()),
        ] {
            if tracker.fields & 1 << id != 0 {
                body.extend(chunk(id, &bytes, false));
            }
        }
        chunk(tracker.id, &body, true)
    };
    frame(DATA, DATA_LIST, &[], &trackers.iter().map(one).collect::<Vec<_>>(), time, number)
}

/// The packets that say what the system and its trackers are called.
pub fn encode_info(system: &str, names: &[(u16, &str)], time: u64, number: u8) -> Vec<Vec<u8>> {
    let short = |name: &str| crate::record::cut(name, 255).as_bytes().to_vec();
    let one = |(id, name): &(u16, &str)| chunk(*id, &chunk(INFO_NAME, &short(name), false), true);
    let front = chunk(INFO_SYSTEM, &short(system), false);
    frame(INFO, INFO_LIST, &front, &names.iter().map(one).collect::<Vec<_>>(), time, number)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::field;

    fn full(id: u16) -> Tracker {
        let at = f32::from(id);
        Tracker {
            id,
            fields: 0x7f,
            position: [at, 2.0, -at],
            speed: [0.1, 0.2, 0.3],
            orientation: [0.0, 1.5, 0.0],
            validity: 0.75,
            acceleration: [1.0, 2.0, 3.0],
            target: [4.0, 5.0, 6.0],
            time: 0x1_0000_0001 + u64::from(id),
        }
    }

    #[test]
    fn what_is_sent_is_what_is_read_in_packets_that_fit() {
        let sent: Vec<Tracker> = (0..64).map(full).collect();
        let packets = encode_data(&sent, 7, 9);
        assert!(packets.len() > 1 && packets.iter().all(|packet| packet.len() <= MAX_BYTES), "{}", packets.len());
        let mut read = Vec::new();
        for packet in &packets {
            let Ok(Packet::Data { header, trackers }) = decode(packet) else { panic!() };
            assert_eq!(header, Header { time: 7, version: (2, 3), frame: 9, packets: packets.len() as u8 });
            read.extend(trackers);
        }
        assert_eq!(read, sent);

        let names: Vec<String> = (0..200).map(|id| format!("Performer {id}")).collect();
        let named: Vec<(u16, &str)> = names.iter().enumerate().map(|(id, name)| (id as u16, name.as_str())).collect();
        let mut read = Vec::new();
        for packet in encode_info("Stage", &named, 1, 2) {
            assert!(packet.len() <= MAX_BYTES);
            let Ok(Packet::Info { system, names, .. }) = decode(&packet) else { panic!() };
            assert_eq!(system, "Stage");
            read.extend(names);
        }
        assert_eq!(read.len(), 200);
        assert_eq!(read[199], (199, "Performer 199".into()));
    }

    /// A frame of nobody is one packet: a listener learns that the system is there.
    #[test]
    fn nobody_is_a_packet_too() {
        let packets = encode_data(&[], 1, 1);
        assert_eq!(packets.len(), 1);
        assert!(matches!(decode(&packets[0]), Ok(Packet::Data { trackers, .. }) if trackers.is_empty()));
    }

    #[test]
    fn a_tracker_carries_only_the_fields_it_has() {
        let sent = Tracker { id: 3, fields: field::POSITION | field::VALIDITY, position: [1.0, 2.0, 3.0], validity: 1.0, ..Tracker::default() };
        let packets = encode_data(&[sent], 0, 0);
        assert_eq!(packets[0].len(), 4 + 16 + 4 + 4 + 16 + 8);
        assert_eq!(decode(&packets[0]), Ok(Packet::Data { header: Header { time: 0, version: (2, 3), frame: 0, packets: 1 }, trackers: vec![sent] }));
    }

    /// No cut of a packet and no changed byte reads past its end or stops the
    /// reader: this test's own out-of-bounds would panic.
    #[test]
    fn no_damage_reads_past_the_end() {
        let packet = encode_data(&[full(1), full(2)], 1, 1).remove(0);
        for end in 0..packet.len() {
            assert!(decode(&packet[..end]).is_err(), "{end}");
        }
        for at in 0..packet.len() {
            for value in [0, 1, 0x7f, 0x80, 0xff] {
                let mut damaged = packet.clone();
                damaged[at] = value;
                let _ = decode(&damaged);
            }
        }
        for bytes in [&b""[..], &[0x55], &[0x55, 0x67], &[0; 40], b"Art-Net\0 not a tracker"] {
            assert!(decode(bytes).is_err());
        }
    }

    #[test]
    fn what_is_unknown_is_passed_over_and_what_is_longer_is_read_at_its_front() {
        let tracker = [chunk(9, &[1, 2, 3], false), chunk(3, &[&0.5f32.to_le_bytes()[..], &[9; 6]].concat(), false)].concat();
        let list = [chunk(5, &tracker, true)].concat();
        let header = [&1u64.to_le_bytes()[..], &[2, 9, 1, 1, 77, 78]].concat();
        let packet = chunk(DATA, &[chunk(0, &header, false), chunk(44, b"later", false), chunk(1, &list, true)].concat(), true);
        let Ok(Packet::Data { trackers, .. }) = decode(&packet) else { panic!() };
        assert_eq!(trackers, [Tracker { id: 5, fields: field::VALIDITY, validity: 0.5, ..Tracker::default() }]);
    }

    #[test]
    fn another_version_is_named() {
        let header = [&1u64.to_le_bytes()[..], &[1, 0, 1, 1]].concat();
        assert_eq!(decode(&chunk(DATA, &chunk(0, &header, false), true)), Err(Fault::Version(1)));
    }

    #[test]
    fn a_name_ends_at_its_zero_and_holds_no_control_letters() {
        assert_eq!(name(b"Anna\0\0\0"), "Anna");
        assert_eq!(name(b" An\nna\x07 "), "Anna");
        assert_eq!(name(&[b'A', 0xff]), "A\u{fffd}");
    }
}
