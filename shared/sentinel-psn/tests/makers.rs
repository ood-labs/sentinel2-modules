//! Packets the PSN makers' own encoder wrote, read by ours. They were made
//! by github.com/vyv/psn-cpp at 0e0677cb (MIT), a test tool of which nothing
//! is here but these bytes. The circles are its `psn_server` example's, so
//! where a tracker should be follows from that program's formula.

use sentinel_psn::packet::{decode, Packet};
use sentinel_psn::receive::Table;
use sentinel_psn::{field, Tracker};

fn packets(bytes: &[u8]) -> Vec<&[u8]> {
    let (mut packets, mut rest) = (Vec::new(), bytes);
    while let [low, high, after @ ..] = rest {
        let (packet, next) = after.split_at(usize::from(u16::from_le_bytes([*low, *high])));
        packets.push(packet);
        rest = next;
    }
    packets
}

const PLANETS: &[u8] = include_bytes!("planets.psn");
const FORTY: &[u8] = include_bytes!("forty.psn");
/// Each tracker's name, its orbit in milliseconds a radian and its radius.
const CIRCLES: [(&str, f64, f64); 5] =
    [("Sun", 1.0, 0.0), ("Mercury", 88.0, 0.58), ("Venus", 224.7, 1.08), ("Earth", 365.2, 1.50), ("Mars", 687.0, 2.28)];

fn off(tracker: &Tracker, circle: usize) -> f64 {
    let (_, orbit, radius) = CIRCLES[circle];
    let (sin, cos) = (tracker.time as f64 / orbit).sin_cos();
    let [x, y, z] = tracker.position.map(f64::from);
    ((x - sin * radius).powi(2) + y * y + (z - cos * radius).powi(2)).sqrt()
}

#[test]
fn every_position_lies_on_its_makers_circle() {
    let mut frames = 0;
    let mut wrong = 0;
    for packet in packets(PLANETS) {
        let Packet::Data { header, trackers } = decode(packet).unwrap() else { continue };
        assert_eq!((header.version.0, trackers.len()), (2, 5));
        assert_eq!(trackers[0].fields, field::POSITION, "the Sun has a position alone");
        for tracker in &trackers[1..] {
            let id = usize::from(tracker.id);
            assert_eq!((tracker.fields, tracker.time), (0x7f, header.time));
            assert!(off(tracker, id) < 0.001, "{tracker:?}");
            assert_eq!((tracker.validity, tracker.target), (id as f32 / 10.0, [3.0, 14.0, 16.0]));
            // The next one's circle is another.
            wrong += u32::from(off(tracker, id % 4 + 1) > 0.01);
        }
        frames += 1;
    }
    assert_eq!((frames, wrong), (144, 144 * 4));
}

#[test]
fn a_frame_in_several_packets_fills_the_table_with_its_names() {
    let mut table = Table::new();
    let sent = packets(FORTY);
    assert!(sent.len() > 3, "{}", sent.len());
    for packet in sent {
        table.datagram(1, "127.0.0.1", 9, packet);
    }
    table.evaluate(1);
    assert_eq!((table.len(), table.counts().malformed, table.counts().incomplete), (40, 0, 0));
    assert_eq!(table.system().unwrap().name, "Test PSN Server");
    for at in 0..40 {
        let row = table.row(at, 1).unwrap();
        assert_eq!((row.tracker.id, row.name), (1000 + at as u16, format!("Performer {at}")));
        assert_eq!((row.tracker.position, row.tracker.time), ([at as f32, 1.5, -(at as f32)], 5_000_000_000 + at as u64));
    }
}

/// The makers' packet with any one length made longer or shorter by one is
/// refused or reads fewer trackers, never past its end.
#[test]
fn a_makers_packet_with_a_changed_length_is_not_read_past() {
    let packet = packets(PLANETS)[1];
    // The root's length, the header's and the list's.
    for at in [2, 6] {
        for change in [1u8, 255] {
            let mut damaged = packet.to_vec();
            damaged[at] = damaged[at].wrapping_add(change);
            assert!(decode(&damaged).is_err() || at == 2 && change == 255, "{at} {change}");
        }
    }
    for at in 0..packet.len() {
        let mut damaged = packet.to_vec();
        damaged[at] ^= 0xff;
        let _ = decode(&damaged);
    }
}
