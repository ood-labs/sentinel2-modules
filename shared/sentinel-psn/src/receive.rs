//! What a listener holds of the tracking systems it hears.
//!
//! One system at a time fills the table: ids are each system's own, so two
//! would write over one another. Each tracker keeps its row while it lives.

use std::collections::BTreeMap;

use crate::packet::{decode, Fault, Header, Packet};
use crate::record::{Row, ROWS};
use crate::Tracker;

/// The systems held at most; more are senders gone wrong.
const SYSTEMS: usize = 16;
/// How long a system that sends only names, or nothing, is remembered.
const FORGET_NS: u64 = 5_000_000_000;

/// Whether what came was PSN.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counts {
    pub received: u64,
    /// Datagrams that are no PSN, or whose lengths run past their end.
    pub malformed: u64,
    /// Datagrams of a version that isn't read, and the last such version.
    pub other_version: u64,
    pub version: u8,
    /// Frames that came without all their packets.
    pub incomplete: u64,
}

struct Held {
    tracker: Tracker,
    at: u64,
    row: Option<usize>,
}

struct Frame {
    number: u8,
    packets: u8,
    came: u8,
    trackers: Vec<Tracker>,
}

struct System {
    address: String,
    port: u16,
    name: String,
    names: BTreeMap<u16, String>,
    trackers: BTreeMap<u16, Held>,
    frame: Option<Frame>,
    /// Its last packet that said where somebody is.
    data: Option<u64>,
    at: u64,
}

/// A system as a person chooses it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Named {
    pub address: String,
    pub name: String,
}

impl Named {
    pub fn label(&self) -> String {
        match self.name.is_empty() {
            true => self.address.clone(),
            false => format!("{} ({})", self.name, self.address),
        }
    }

    /// What names it in a setting: its name, else its address.
    pub fn value(&self) -> &str {
        if self.name.is_empty() { &self.address } else { &self.name }
    }

    fn is(&self, source: &str) -> bool {
        source == self.name || source == self.address
    }
}

#[derive(Default)]
pub struct Table {
    systems: Vec<System>,
    /// The place in `systems` of the one that fills the rows.
    current: Option<(String, u16)>,
    rows: Vec<Option<u16>>,
    /// The system chosen by name or address; empty takes the first heard.
    source: String,
    timeout_ns: u64,
    counts: Counts,
    changed: bool,
}

impl Table {
    pub fn new() -> Self {
        Self { rows: vec![None; ROWS], timeout_ns: 500_000_000, ..Self::default() }
    }

    pub fn configure(&mut self, source: &str, timeout_ns: u64) {
        self.timeout_ns = timeout_ns;
        if self.source != source {
            self.source = source.to_string();
            self.leave();
        }
    }

    /// Forgets everyone: it listens elsewhere now.
    pub fn clear(&mut self) {
        self.leave();
        self.systems.clear();
    }

    /// Lets go of the current system: its rows are empty.
    fn leave(&mut self) {
        self.current = None;
        self.changed |= self.rows.iter().any(Option::is_some);
        self.rows.fill(None);
        for held in self.systems.iter_mut().flat_map(|system| system.trackers.values_mut()) {
            held.row = None;
        }
    }

    /// Takes one datagram that came at `at` from `address` and `port`.
    pub fn datagram(&mut self, at: u64, address: &str, port: u16, bytes: &[u8]) {
        self.counts.received += 1;
        let packet = match decode(bytes) {
            Ok(packet) => packet,
            Err(Fault::Version(version)) => {
                self.counts.other_version += 1;
                self.counts.version = version;
                return;
            }
            Err(_) => {
                self.counts.malformed += 1;
                return;
            }
        };
        let place = self.systems.iter().position(|system| system.address == address && system.port == port);
        let place = match place {
            Some(place) => place,
            None if self.systems.len() == SYSTEMS => return,
            None => {
                self.systems.push(System {
                    address: address.to_string(),
                    port,
                    name: String::new(),
                    names: BTreeMap::new(),
                    trackers: BTreeMap::new(),
                    frame: None,
                    data: None,
                    at,
                });
                self.systems.len() - 1
            }
        };
        let system = &mut self.systems[place];
        system.at = at;
        match packet {
            Packet::Info { system: name, names, .. } => {
                system.name = name;
                system.names.extend(names);
            }
            Packet::Data { header, trackers } => {
                system.data = Some(at);
                self.counts.incomplete += system.take(at, header, trackers);
            }
        }
        self.changed = true;
    }

    /// Forgets who fell silent, and gives rows to who has none.
    pub fn evaluate(&mut self, now: u64) {
        let silent = |at: u64, limit: u64| now.saturating_sub(at) > limit;
        for system in &mut self.systems {
            let timeout = self.timeout_ns;
            system.trackers.retain(|_, held| {
                let stays = !silent(held.at, timeout);
                self.changed |= !stays;
                stays
            });
        }
        let forget = FORGET_NS.max(self.timeout_ns);
        self.systems.retain(|system| !silent(system.at, forget));
        let timeout_ns = self.timeout_ns;
        let live = |system: &System| system.data.is_some_and(|at| !silent(at, timeout_ns));
        let still = self.current().is_some_and(live);
        if !still {
            self.leave();
            let wanted = |system: &&System| live(system) && (self.source.is_empty() || system.named().is(&self.source));
            self.current = self.systems.iter().find(wanted).map(|system| (system.address.clone(), system.port));
        }
        let Self { systems, rows, current, .. } = self;
        let Some(system) = systems.iter_mut().find(|system| system.is(current)) else { return };
        for row in rows.iter_mut() {
            if row.is_some_and(|id| !system.trackers.contains_key(&id)) {
                *row = None;
            }
        }
        for (id, held) in system.trackers.iter_mut().filter(|(_, held)| held.row.is_none()) {
            let Some(free) = rows.iter().position(Option::is_none) else { break };
            rows[free] = Some(*id);
            held.row = Some(free);
        }
    }

    fn current(&self) -> Option<&System> {
        self.systems.iter().find(|system| system.is(&self.current))
    }

    /// The system that fills the rows.
    pub fn system(&self) -> Option<Named> {
        self.current().map(System::named)
    }

    /// Every system heard, the current one among them.
    pub fn systems(&self) -> Vec<Named> {
        self.systems.iter().map(System::named).collect()
    }

    /// The systems that say where somebody is and don't fill the rows. One
    /// that fell silent is remembered a while and is none of them.
    pub fn passed_over(&self, now: u64) -> Vec<Named> {
        let sends = |system: &&System| system.data.is_some_and(|at| now.saturating_sub(at) <= self.timeout_ns);
        self.systems.iter().filter(sends).filter(|system| !system.is(&self.current)).map(System::named).collect()
    }

    /// Its trackers with no row: the table is full.
    pub fn left_out(&self) -> usize {
        self.current().map_or(0, |system| system.trackers.values().filter(|held| held.row.is_none()).count())
    }

    pub fn row(&self, row: usize, now: u64) -> Option<Row> {
        let id = (*self.rows.get(row)?)?;
        let system = self.current()?;
        let held = system.trackers.get(&id)?;
        let age = now.saturating_sub(held.at) as f64 / 1e9;
        let name = system.names.get(&id).cloned().unwrap_or_default();
        Some(Row { tracker: held.tracker, age: age as f32, name })
    }

    pub fn len(&self) -> usize {
        self.rows.iter().flatten().count()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Whether a row may read otherwise than at the last ask.
    pub fn take_changed(&mut self) -> bool {
        std::mem::take(&mut self.changed)
    }

    pub fn counts(&self) -> Counts {
        self.counts
    }
}

impl System {
    fn is(&self, key: &Option<(String, u16)>) -> bool {
        key.as_ref().is_some_and(|(address, port)| *address == self.address && *port == self.port)
    }

    fn named(&self) -> Named {
        Named { address: self.address.clone(), name: self.name.clone() }
    }

    /// Takes one packet of a frame. A frame is shown once all its packets
    /// came, or, for one that lost some, when the next begins. Answers how
    /// many frames were shown without all of theirs.
    fn take(&mut self, at: u64, header: Header, trackers: Vec<Tracker>) -> u64 {
        let mut incomplete = 0;
        if let Some(last) = self.frame.take_if(|frame| frame.number != header.frame || frame.packets != header.packets) {
            incomplete = 1;
            self.show(at, last.trackers);
        }
        let stamped = trackers.into_iter().map(|mut tracker| {
            if tracker.fields & crate::field::TIME == 0 {
                tracker.time = header.time;
            }
            tracker.sound()
        });
        let frame = self.frame.get_or_insert_with(|| Frame { number: header.frame, packets: header.packets, came: 0, trackers: Vec::new() });
        frame.trackers.extend(stamped);
        frame.came = frame.came.saturating_add(1);
        if frame.came >= frame.packets {
            if let Some(whole) = self.frame.take() {
                self.show(at, whole.trackers);
            }
        }
        incomplete
    }

    fn show(&mut self, at: u64, trackers: Vec<Tracker>) {
        for tracker in trackers {
            let row = self.trackers.get(&tracker.id).and_then(|held| held.row);
            self.trackers.insert(tracker.id, Held { tracker, at, row });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::packet::{encode_data, encode_info};
    use crate::{field, FARTHEST};

    const MS: u64 = 1_000_000;

    fn at(id: u16, x: f32) -> Tracker {
        Tracker { id, fields: field::POSITION, position: [x, 0.0, 0.0], ..Tracker::default() }
    }

    fn send(table: &mut Table, ms: u64, from: (&str, u16), trackers: &[Tracker], number: u8) {
        for packet in encode_data(trackers, ms * 1000, number) {
            table.datagram(ms * MS, from.0, from.1, &packet);
        }
        table.evaluate(ms * MS);
    }

    fn ids(table: &Table) -> Vec<(usize, u16)> {
        (0..ROWS).filter_map(|row| table.row(row, 0).map(|held| (row, held.tracker.id))).collect()
    }

    const ONE: (&str, u16) = ("10.0.0.1", 5000);
    const TWO: (&str, u16) = ("10.0.0.2", 5000);

    #[test]
    fn a_tracker_that_leaves_frees_its_row_and_no_other_moves() {
        let mut table = Table::new();
        send(&mut table, 0, ONE, &[at(7, 1.0), at(8, 2.0), at(9, 3.0)], 1);
        assert_eq!(ids(&table), [(0, 7), (1, 8), (2, 9)]);
        for (number, ms) in (100..=600).step_by(100).enumerate() {
            send(&mut table, ms, ONE, &[at(7, 1.0), at(9, 3.0)], number as u8 + 2);
        }
        assert_eq!(ids(&table), [(0, 7), (2, 9)], "8 was silent past the timeout");
        send(&mut table, 700, ONE, &[at(5, 0.0), at(7, 1.0), at(9, 3.0)], 9);
        assert_eq!(ids(&table), [(0, 7), (1, 5), (2, 9)], "the next to come takes the free row");
        table.evaluate(2000 * MS);
        assert_eq!((ids(&table), table.system()), (vec![], None), "nobody sends");
    }

    #[test]
    fn a_frame_in_several_packets_is_shown_once_whole() {
        let mut table = Table::new();
        let full = |id: u16| Tracker { id, fields: 0x7f, ..Tracker::default() };
        let packets = encode_data(&(0..40).map(full).collect::<Vec<_>>(), 0, 1);
        assert_eq!(packets.len(), 3);
        for packet in &packets[..2] {
            table.datagram(0, ONE.0, ONE.1, packet);
        }
        table.evaluate(0);
        assert_eq!(table.len(), 0);
        table.datagram(0, ONE.0, ONE.1, &packets[2]);
        table.evaluate(0);
        assert_eq!((table.len(), table.counts().incomplete), (40, 0));
        // The next loses its middle packet, and is shown as the one after it begins.
        let packets = encode_data(&(100..140).map(full).collect::<Vec<_>>(), 0, 2);
        table.datagram(MS, ONE.0, ONE.1, &packets[0]);
        table.datagram(MS, ONE.0, ONE.1, &packets[2]);
        table.evaluate(MS);
        assert_eq!(table.len(), 40);
        send(&mut table, 2, ONE, &[full(200)], 3);
        assert_eq!(table.counts().incomplete, 1);
        assert!(table.len() > 41 && table.len() < 81, "{}", table.len());
    }

    #[test]
    fn two_systems_never_mix() {
        let mut table = Table::new();
        send(&mut table, 0, ONE, &[at(1, 1.0)], 1);
        send(&mut table, 1, TWO, &[at(1, 2.0), at(2, 2.0)], 1);
        for packet in encode_info("Second", &[(1, "Anna")], 0, 1) {
            table.datagram(2 * MS, TWO.0, TWO.1, &packet);
        }
        table.evaluate(2 * MS);
        assert_eq!(table.row(0, 0).unwrap().tracker.position[0], 1.0, "the first heard");
        assert_eq!(table.row(0, 0).unwrap().name, "", "and none of the other's names");
        assert_eq!(table.len(), 1);
        assert_eq!(table.systems().iter().map(Named::label).collect::<Vec<_>>(), ["10.0.0.1", "Second (10.0.0.2)"]);
        assert_eq!(table.passed_over(2 * MS).iter().map(Named::label).collect::<Vec<_>>(), ["Second (10.0.0.2)"]);
        for source in ["Second", TWO.0] {
            table.configure("", 500 * MS);
            table.configure(source, 500 * MS);
            table.evaluate(3 * MS);
            let row = table.row(0, 0).unwrap();
            assert_eq!((row.tracker.position[0], row.name.as_str(), table.len()), (2.0, "Anna", 2), "{source}");
        }
        table.configure("Nobody", 500 * MS);
        table.evaluate(3 * MS);
        assert_eq!(table.len(), 0, "a system that isn't there gives nothing");
        // The first falls silent, and the second is taken.
        table.configure("", 500 * MS);
        table.evaluate(3 * MS);
        assert_eq!(table.system().unwrap().address, ONE.0);
        send(&mut table, 600, TWO, &[at(1, 2.0)], 2);
        assert_eq!(table.system().unwrap().address, TWO.0);
        assert_eq!((table.passed_over(600 * MS), table.systems().len()), (Vec::new(), 2), "who fell silent is remembered and not passed over");
        table.evaluate(1200 * MS);
        assert_eq!((table.system(), table.passed_over(1200 * MS)), (None, Vec::new()));
    }

    #[test]
    fn the_257th_is_counted_and_takes_a_row_that_comes_free() {
        let mut table = Table::new();
        let all: Vec<Tracker> = (0..260).map(|id| at(id, 0.0)).collect();
        send(&mut table, 0, ONE, &all, 1);
        assert_eq!((table.len(), table.left_out()), (ROWS, 4));
        send(&mut table, 400, ONE, &all[10..], 2);
        send(&mut table, 800, ONE, &all[10..], 3);
        assert_eq!((table.len(), table.left_out()), (250, 0));
        assert_eq!(table.row(0, 0).unwrap().tracker.id, 256);
        assert_eq!(table.row(10, 0).unwrap().tracker.id, 10);
    }

    #[test]
    fn a_place_absurdly_far_out_never_reaches_a_row() {
        let mut table = Table::new();
        for (number, bad) in [f32::NAN, f32::INFINITY, FARTHEST * 2.0].into_iter().enumerate() {
            let mut sent = at(1, bad);
            sent.fields |= field::VALIDITY;
            sent.validity = 1.0;
            send(&mut table, number as u64, ONE, &[sent], number as u8);
            let held = table.row(0, 0).unwrap().tracker;
            assert_eq!((held.fields, held.position, held.validity), (field::VALIDITY, [0.0; 3], 1.0), "{bad}");
        }
    }

    #[test]
    fn what_is_no_psn_is_counted_and_makes_no_system() {
        let mut table = Table::new();
        table.datagram(0, ONE.0, ONE.1, b"hello, is anyone there?");
        table.evaluate(0);
        assert_eq!((table.counts().malformed, table.systems().len()), (1, 0));
    }

    #[test]
    fn a_trackers_own_time_stands_else_its_packets() {
        let mut table = Table::new();
        let own = Tracker { id: 2, fields: field::POSITION | field::TIME, time: 77, ..Tracker::default() };
        send(&mut table, 5, ONE, &[at(1, 0.0), own], 1);
        assert_eq!([0, 1].map(|row| table.row(row, 0).unwrap().tracker.time), [5000, 77]);
    }
}
