//! Reading a cabled `trackers` buffer on the processor: a node asks the host
//! for its bytes and has them an evaluation or two later. What a node does
//! with the host is behind [`Transfer`], so its tests need none.

use crate::record::{read, Row, BYTES, ROWS};

/// The reads on their way at most.
const IN_FLIGHT: usize = 3;
/// The longest wait before a read that failed is asked for again, in
/// evaluations.
const LONGEST_WAIT: u64 = 64;

/// The host's calls on a linked buffer.
pub trait Transfer {
    /// Asks for the buffer's first `bytes`.
    fn request(&mut self, bytes: u64, generation: u64) -> Result<u32, String>;
    /// The bytes, or none while they are on their way.
    fn poll(&mut self, ticket: u32) -> Result<Option<Vec<u8>>, String>;
    fn release(&mut self, ticket: u32);
}

/// What the cable names now: how many rows and which generation of them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Linked {
    pub rows: u64,
    pub generation: u64,
}

struct Asked {
    ticket: u32,
    generation: u64,
    at: u64,
}

#[derive(Default)]
pub struct Link {
    asked: Vec<Asked>,
    rows: Option<(u64, Vec<Row>)>,
    evaluations: u64,
    /// Reads failed in a row, and the evaluation from which one is asked for
    /// again.
    failed: (u32, u64),
    failure: Option<String>,
    late: u64,
}

impl Link {
    /// This evaluation's step: takes what came and asks for what is new.
    pub fn step(&mut self, linked: Option<Linked>, host: &mut impl Transfer) {
        self.evaluations += 1;
        let Some(linked) = linked else {
            for asked in self.asked.drain(..) {
                host.release(asked.ticket);
            }
            *self = Self { evaluations: self.evaluations, ..Self::default() };
            return;
        };
        // A generation that went back is another producer's: a cable moved.
        if let Some((generation, _)) = self.rows.as_mut().filter(|(generation, _)| *generation > linked.generation) {
            *generation = 0;
        }
        let mut waiting = Vec::new();
        for asked in std::mem::take(&mut self.asked) {
            if asked.generation > linked.generation {
                host.release(asked.ticket);
                continue;
            }
            match host.poll(asked.ticket) {
                Ok(None) => {
                    waiting.push(asked);
                    continue;
                }
                Ok(Some(bytes)) => {
                    if self.rows.as_ref().is_none_or(|(generation, _)| asked.generation > *generation) {
                        let rows = bytes.chunks_exact(BYTES).filter_map(|row| read(row.try_into().ok()?)).collect();
                        self.rows = Some((asked.generation, rows));
                        self.late = self.evaluations - asked.at;
                    }
                    self.failed = (0, 0);
                    self.failure = None;
                }
                Err(why) => self.fail(why),
            }
            host.release(asked.ticket);
        }
        self.asked = waiting;
        let have = self.rows.as_ref().is_some_and(|(generation, _)| *generation >= linked.generation);
        let coming = self.asked.iter().any(|asked| asked.generation == linked.generation);
        if have || coming || self.asked.len() == IN_FLIGHT || self.evaluations < self.failed.1 {
            return;
        }
        let rows = linked.rows.min(ROWS as u64);
        if rows == 0 {
            self.rows = Some((linked.generation, Vec::new()));
            return;
        }
        match host.request(rows * BYTES as u64, linked.generation) {
            Ok(ticket) => self.asked.push(Asked { ticket, generation: linked.generation, at: self.evaluations }),
            Err(why) => self.fail(why),
        }
    }

    fn fail(&mut self, why: String) {
        let wait = 1_u64.checked_shl(self.failed.0).map_or(LONGEST_WAIT, |wait| wait.min(LONGEST_WAIT));
        self.failed = (self.failed.0.saturating_add(1), self.evaluations + wait);
        self.failure = Some(why);
    }

    /// The trackers the newest read held; none before the first.
    pub fn rows(&self) -> Option<&[Row]> {
        self.rows.as_ref().map(|(_, rows)| rows.as_slice())
    }

    /// The generation those rows are of.
    pub fn generation(&self) -> Option<u64> {
        self.rows.as_ref().map(|(generation, _)| *generation)
    }

    /// Why the last read failed, until one doesn't.
    pub fn failure(&self) -> Option<&str> {
        self.failure.as_deref()
    }

    /// How many evaluations the newest rows were on their way.
    pub fn late(&self) -> u64 {
        self.late
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::record::write;
    use crate::Tracker;

    #[derive(Default)]
    struct Host {
        next: u32,
        /// Each read on its way, what it answers and the polls until then.
        reads: Vec<(u32, Result<Vec<u8>, String>, u32)>,
        delay: u32,
        fails: bool,
        id: u16,
        requests: u32,
    }

    impl Transfer for Host {
        fn request(&mut self, bytes: u64, _: u64) -> Result<u32, String> {
            self.requests += 1;
            self.next += 1;
            let row = Row { tracker: Tracker { id: self.id, ..Tracker::default() }, age: 0.0, name: String::new() };
            let mut held = vec![0; bytes as usize];
            held[..BYTES].copy_from_slice(&write(Some(&row)));
            self.reads.push((self.next, if self.fails { Err("lost".into()) } else { Ok(held) }, self.delay));
            Ok(self.next)
        }

        fn poll(&mut self, ticket: u32) -> Result<Option<Vec<u8>>, String> {
            let read = self.reads.iter_mut().find(|read| read.0 == ticket).expect("a held ticket");
            if read.2 > 0 {
                read.2 -= 1;
                return Ok(None);
            }
            read.1.clone().map(Some)
        }

        fn release(&mut self, ticket: u32) {
            self.reads.retain(|read| read.0 != ticket);
        }
    }

    fn at(generation: u64) -> Option<Linked> {
        Some(Linked { rows: 256, generation })
    }

    #[test]
    fn a_new_generation_is_read_once_and_the_newest_stands() {
        let (mut link, mut host) = (Link::default(), Host { id: 1, delay: 1, ..Host::default() });
        link.step(at(1), &mut host);
        assert_eq!(link.rows(), None);
        for _ in 0..5 {
            link.step(at(1), &mut host);
        }
        assert_eq!((link.rows().unwrap()[0].tracker.id, host.requests, link.late()), (1, 1, 2));
        host.id = 2;
        for _ in 0..3 {
            link.step(at(2), &mut host);
        }
        assert_eq!((link.rows().unwrap()[0].tracker.id, link.generation(), host.reads.len()), (2, Some(2), 0));
    }

    #[test]
    fn a_failed_read_is_asked_for_ever_more_rarely_and_the_rows_stay() {
        let (mut link, mut host) = (Link::default(), Host { id: 1, ..Host::default() });
        link.step(at(1), &mut host);
        link.step(at(1), &mut host);
        host.fails = true;
        host.requests = 0;
        for _ in 0..200 {
            link.step(at(2), &mut host);
        }
        assert_eq!(link.rows().unwrap()[0].tracker.id, 1);
        assert_eq!(link.failure(), Some("lost"));
        assert!((6..14).contains(&host.requests), "{}", host.requests);
        host.fails = false;
        for _ in 0..70 {
            link.step(at(2), &mut host);
        }
        assert_eq!((link.failure(), link.generation()), (None, Some(2)));
    }

    #[test]
    fn a_cable_moved_to_another_producer_reads_that_one() {
        let (mut link, mut host) = (Link::default(), Host { id: 1, ..Host::default() });
        for generation in [900, 900, 901] {
            link.step(at(generation), &mut host);
        }
        host.id = 2;
        for _ in 0..3 {
            link.step(at(3), &mut host);
        }
        assert_eq!((link.rows().unwrap()[0].tracker.id, link.generation(), host.reads.len()), (2, Some(3), 0));
    }

    #[test]
    fn a_pulled_cable_gives_no_rows_and_leaves_no_read() {
        let (mut link, mut host) = (Link::default(), Host { delay: 9, ..Host::default() });
        for generation in 1..=5 {
            link.step(at(generation), &mut host);
        }
        assert_eq!(host.reads.len(), IN_FLIGHT);
        link.step(None, &mut host);
        assert_eq!((link.rows(), host.reads.len()), (None, 0));
    }
}
