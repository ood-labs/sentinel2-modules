//! Whether this app sent a packet of this computer's: its port is one the
//! app's nodes hold, by the host's list (`/sentinel/stats/udp/ports`). The
//! list is read four times a second at most. Until a new sender is judged
//! its packets are left out; a tracking system's next frame is never far.

use std::collections::BTreeMap;

const READ_EVERY_NS: u64 = 250_000_000;
/// How long a verdict stands. A port that left the list stays this app's for
/// as long again: its last packets are read after its socket closed.
const STANDS_NS: u64 = 1_000_000_000;
/// The senders remembered at most.
const SENDERS: usize = 64;

/// The app's UDP ports: the address each is bound to, and its number.
pub type Listed = Vec<(String, u16)>;

/// The rows of the host's list, as JSON.
pub fn listed(json: &str) -> Result<Listed, String> {
    let rows: serde_json::Value = serde_json::from_str(json).map_err(|error| error.to_string())?;
    let rows = rows.as_array().ok_or("it is no list")?;
    let row = |row: &serde_json::Value| Some((row["address"].as_str()?.to_string(), u16::try_from(row["port"].as_u64()?).ok()?));
    rows.iter().map(|at| row(at).ok_or_else(|| format!("a row names no address and port: {at}"))).collect()
}

struct Verdict {
    ours: bool,
    /// The list held it no more, and it stays ours once again.
    left: bool,
    at: u64,
}

#[derive(Default)]
pub struct Own {
    /// When the list was last read, and what it held or why it could not be.
    read: Option<(u64, Result<Listed, String>)>,
    senders: BTreeMap<(String, u16), Verdict>,
}

impl Own {
    /// Whether this app sent what came at `at` from `address` and `port`;
    /// none while that isn't known. `list` reads the host's list.
    pub fn sent(&mut self, address: &str, port: u16, at: u64, now: u64, list: &dyn Fn() -> Result<Listed, String>) -> Option<bool> {
        let key = (address.to_string(), port);
        let old = self.senders.get(&key).map(|verdict| (verdict.ours, verdict.left, verdict.at));
        if let Some((ours, ..)) = old.filter(|(.., judged)| now.saturating_sub(*judged) < STANDS_NS) {
            return Some(ours);
        }
        let may_read = self.read.as_ref().is_none_or(|(read, _)| now.saturating_sub(*read) >= READ_EVERY_NS);
        if may_read {
            self.read = Some((now, list()));
        } else if self.read.as_ref().is_some_and(|(read, _)| at > *read) {
            return old.map(|(ours, ..)| ours);
        }
        let found = self.holds(&key);
        let left = !found && old.is_some_and(|(ours, left, _)| ours && !left);
        let ours = found || left;
        if self.senders.len() >= SENDERS {
            self.senders.retain(|_, verdict| now.saturating_sub(verdict.at) < STANDS_NS);
            self.senders.remove(&key);
        }
        if self.senders.len() < SENDERS {
            self.senders.insert(key, Verdict { ours, left, at: now });
        }
        Some(ours)
    }

    /// Why the last read could not be made.
    pub fn unread(&self) -> Option<&str> {
        self.read.as_ref()?.1.as_ref().err().map(String::as_str)
    }

    /// Whether the last read held a port. Where none could be made every
    /// port of this computer counts as this app's: its own trackers taken
    /// for a system's would never go.
    fn holds(&self, (address, port): &(String, u16)) -> bool {
        match &self.read {
            Some((_, Ok(rows))) => rows.iter().any(|(at, number)| number == port && (at == address || at == "0.0.0.0")),
            _ => true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: u64 = 1_000_000;
    const HERE: &str = "127.0.0.1";

    fn ports(rows: &[(&str, u16)]) -> Result<Listed, String> {
        Ok(rows.iter().map(|(at, port)| (at.to_string(), *port)).collect())
    }

    fn at(own: &mut Own, port: u16, ms: u64, rows: &[(&str, u16)]) -> Option<bool> {
        own.sent(HERE, port, ms * MS, ms * MS, &|| ports(rows))
    }

    #[test]
    fn a_port_is_the_apps_on_its_address_or_on_every_one() {
        let rows = [(HERE, 5000), ("0.0.0.0", 5001), ("192.0.2.8", 5002)];
        for (port, expected) in [(5000, true), (5001, true), (5002, false), (5003, false)] {
            assert_eq!(at(&mut Own::default(), port, 0, &rows), Some(expected), "{port}");
        }
        assert_eq!(Own::default().sent(HERE, 5003, 0, 0, &|| Err("gone".into())), Some(true), "no list: none of this computer's");
    }

    #[test]
    fn a_new_sender_waits_for_the_next_read_and_is_never_taken_for_anothers() {
        let mut own = Own::default();
        assert_eq!(at(&mut own, 5000, 0, &[]), Some(false));
        // Port 6000 is the app's, opened after that read.
        for ms in [16, 100, 249] {
            assert_eq!(at(&mut own, 6000, ms, &[(HERE, 6000)]), None, "{ms}");
        }
        assert_eq!(at(&mut own, 6000, 250, &[(HERE, 6000)]), Some(true));
    }

    #[test]
    fn a_port_that_left_stays_the_apps_for_a_second_more() {
        let mut own = Own::default();
        assert_eq!(at(&mut own, 5000, 0, &[(HERE, 5000)]), Some(true));
        assert_eq!(at(&mut own, 5000, 1000, &[]), Some(true), "just gone");
        assert_eq!(at(&mut own, 5000, 1999, &[]), Some(true));
        assert_eq!(at(&mut own, 5000, 2000, &[]), Some(false), "another program has it now");
    }

    #[test]
    fn the_list_is_read_four_times_a_second_at_most() {
        let reads = std::cell::Cell::new(0);
        let list = || {
            reads.set(reads.get() + 1);
            ports(&[])
        };
        let mut own = Own::default();
        for ms in 0..1000 {
            own.sent(HERE, 1000 + ms as u16, ms * MS, ms * MS, &list);
        }
        assert_eq!(reads.get(), 4);
        for port in 0..1000 {
            own.sent(HERE, port, 0, 1000 * MS, &list);
        }
        assert!(own.senders.len() <= SENDERS, "{}", own.senders.len());
    }
}
