//! When each value leaves: what changed since it was last sent, how often,
//! and the rise a trigger waits for. Nothing here asks the host.

use rosc::OscType;
use std::collections::{BTreeMap, BTreeSet};

/// A message whose value can be sent now.
#[derive(Clone, Debug, PartialEq)]
pub struct Ready {
    pub id: u32,
    pub address: String,
    pub args: Vec<OscType>,
}

#[derive(Default)]
pub struct Pace {
    /// What each message last sent, its address beside its arguments, so a
    /// message given another address is sent there though its value stands.
    sent: BTreeMap<u32, (String, Vec<OscType>)>,
    /// Whether each trigger's value stood above a half.
    high: BTreeMap<u32, bool>,
    next_ns: u64,
}

impl Pace {
    /// Lets go of what was sent, so every value leaves again; a trigger's
    /// place stays, since a press already sent isn't pressed again.
    pub fn again(&mut self) {
        self.sent.clear();
        self.next_ns = 0;
    }

    /// Keeps what belongs to the messages `ids` alone.
    pub fn keep(&mut self, ids: &BTreeSet<u32>) {
        self.sent.retain(|id, _| ids.contains(id));
        self.high.retain(|id, _| ids.contains(id));
    }

    /// Lets go of what was sent for each message not among `ready`.
    pub fn sendable(&mut self, ready: &[Ready]) {
        self.sent.retain(|id, _| ready.iter().any(|one| one.id == *id));
    }

    /// Trigger `id` has no cable: one drawn into it later starts anew, so
    /// drawing it presses nothing.
    pub fn loose(&mut self, id: u32) {
        self.high.remove(&id);
    }

    /// Whether trigger `id` rose past a half: not on the first value read, so
    /// a project opened with one held high presses nothing.
    pub fn rises(&mut self, id: u32, value: f64) -> bool {
        let high = value > 0.5;
        self.high.insert(id, high).is_some_and(|was| high && !was)
    }

    /// Those of `ready` that changed, once `period_ns` has passed since the
    /// last that left; none before. [`Self::left`] says they went.
    pub fn due(&self, ready: &[Ready], now: u64) -> Vec<Ready> {
        if now < self.next_ns {
            return Vec::new();
        }
        let same = |one: &Ready| self.sent.get(&one.id).is_some_and(|(address, args)| *address == one.address && *args == one.args);
        ready.iter().filter(|one| !same(one)).cloned().collect()
    }

    /// `gone` left at `now`: the next may a period later, counted from when
    /// this one was due, so an evaluation that comes late costs no send.
    pub fn left(&mut self, gone: Vec<Ready>, now: u64, period_ns: u64) {
        let on_time = now.saturating_sub(self.next_ns) < period_ns;
        self.next_ns = if on_time { self.next_ns } else { now }.saturating_add(period_ns);
        self.sent.extend(gone.into_iter().map(|one| (one.id, (one.address, one.args))));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: u64 = 1_000_000;

    fn ready(id: u32, value: f32) -> Ready {
        Ready { id, address: format!("/{id}"), args: vec![OscType::Float(value)] }
    }

    fn ids(ready: &[Ready]) -> Vec<u32> {
        ready.iter().map(|one| one.id).collect()
    }

    /// Everything leaves once, then what changed alone, a changed address
    /// too, and everything again when asked.
    #[test]
    fn a_value_leaves_as_it_changes() {
        let mut pace = Pace::default();
        let mut all = vec![ready(1, 0.0), ready(2, 0.0)];
        let gone = pace.due(&all, 1_000 * MS);
        assert_eq!(ids(&gone), [1, 2]);
        pace.left(gone, 1_000 * MS, 10 * MS);
        assert!(pace.due(&all, 2_000 * MS).is_empty());
        all[1] = ready(2, 0.5);
        assert_eq!(ids(&pace.due(&all, 2_000 * MS)), [2]);
        assert_eq!(ids(&pace.due(&all, 2_001 * MS)), [2], "a send that failed is due still");
        all[0].address = "/elsewhere".into();
        assert_eq!(ids(&pace.due(&all, 2_002 * MS)), [1, 2]);
        pace.left(all.clone(), 2_002 * MS, 10 * MS);
        assert!(pace.due(&all, 3_000 * MS).is_empty());
        pace.sendable(&all[..1]);
        assert_eq!(ids(&pace.due(&all, 3_000 * MS)), [2], "one switched off and on again");
        pace.again();
        assert_eq!(ids(&pace.due(&all, 3_000 * MS)), [1, 2]);
    }

    /// A value that changes in every evaluation of a 250 Hz clock leaves 30
    /// times a second, and the last one always leaves.
    #[test]
    fn a_moving_value_leaves_at_the_rate() {
        let (mut pace, period) = (Pace::default(), 1_000 * MS / 30);
        let (mut sends, mut last) = (0, 0.0);
        for tick in 0..2_500_u64 {
            let now = 1_000 * MS + tick * 4 * MS;
            let value = tick.min(2_400) as f32;
            let gone = pace.due(&[ready(1, value)], now);
            if !gone.is_empty() {
                sends += 1;
                last = value;
                pace.left(gone, now, period);
            }
        }
        assert!((286..=290).contains(&sends), "{sends} in 9.6 s at 30 a second");
        assert_eq!(last, 2_400.0);
    }

    #[test]
    fn a_trigger_is_pressed_as_it_rises() {
        let mut pace = Pace::default();
        let read: Vec<bool> = [1.0, 1.0, 0.0, 0.5, 0.51, 0.9, 0.2, 1.0, f64::NAN, 1.0].map(|v| pace.rises(7, v)).to_vec();
        assert_eq!(read, [false, false, false, false, true, false, false, true, false, true]);
        pace.again();
        assert!(!pace.rises(7, 1.0), "sending all again presses nothing");
        pace.rises(7, 0.0);
        pace.loose(7);
        assert!(!pace.rises(7, 1.0), "a cable drawn in with its value high presses nothing");
        pace.rises(7, 0.0);
        pace.keep(&BTreeSet::new());
        assert!(!pace.rises(7, 1.0), "a message taken away and put back starts anew");
    }
}
