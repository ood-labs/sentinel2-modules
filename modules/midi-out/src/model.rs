use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

// A control change's id stays its own; the label a person sees may change.
pub const MAX_CCS: usize = 64;
pub const MAX_ID: u32 = i32::MAX as u32 - 17;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Cc {
    pub id: u32,
    pub name: String,
    pub number: u8,
}
impl Cc {
    pub fn port(&self) -> String { format!("cc_{}", self.id) }
}

pub fn parse_ccs(text: &str) -> Result<Vec<Cc>, String> {
    let ccs: Vec<Cc> = serde_json::from_str(text).map_err(|error| error.to_string())?;
    if ccs.len() > MAX_CCS { return Err("midi-cc-capacity: at most 64 bindings".into()); }
    let mut ids = BTreeSet::new();
    let mut names = BTreeSet::new();
    for cc in &ccs {
        if cc.id == 0 || cc.id > MAX_ID || !ids.insert(cc.id) || !names.insert(&cc.name)
            || cc.number > 127 || cc.name.is_empty() || cc.name.len() > 100
            || cc.name == "events" || !cc.name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-')
        { return Err("midi-cc-invalid: identity, label or address".into()); }
    }
    Ok(ccs)
}

/// How long one message holds a MIDI cable, as the host's sender spaces them.
pub const MESSAGE_NS: u64 = 960_000;
/// The longest gap between two ticks that is filled ahead.
const LONGEST_TICK_NS: u64 = 20_000_000;

/// How much of the cable's time is taken. A cable carries about 1,040 messages
/// a second; what is handed over beyond that waits, and everything after it,
/// a note too. So controls are handed over only as far as the cable is free
/// until the next tick, and the rest then, each with its newest value.
#[derive(Default)]
pub struct Cable { taken_until: u64, next_tick: u64, last_tick: u64 }
impl Cable {
    /// A tick, taken to last as long as the one before it.
    pub fn tick(&mut self, now: u64) {
        let lasts = now.saturating_sub(self.last_tick).clamp(MESSAGE_NS, LONGEST_TICK_NS);
        *self = Self { taken_until: self.taken_until.max(now), next_tick: now + lasts, last_tick: now };
    }
    pub fn took_one(&mut self) { self.taken_until += MESSAGE_NS; }
    pub fn has_room(&self) -> bool { self.taken_until < self.next_tick }
    /// The port still has `messages`. They leave one after another, so the cable
    /// is taken at least that long, less the latency they all wait for. A driver
    /// that takes longer over a message than [`MESSAGE_NS`] would else fall
    /// behind a little more with each tick, for as long as the controls move.
    pub fn port_has(&mut self, now: u64, messages: u32, latency_ns: u64) {
        let until = (now + u64::from(messages) * MESSAGE_NS).saturating_sub(latency_ns);
        self.taken_until = self.taken_until.max(until);
    }
    /// What was handed over is taken back.
    pub fn cleared(&mut self) { self.taken_until = 0; }
}

pub fn cc_value(value: f32) -> Option<u8> {
    value.is_finite().then(|| (value.clamp(0.0, 1.0) * 127.0).round() as u8)
}

/// Set in an event's kind when its sender marked it as a release, as Touch
/// Keys, a Script and an agent do; MIDI In's note ends come without it.
const RELEASE_CLASS: u16 = 0x8000;

pub fn event_bytes(kind: u16, length: u16, payload: [f32; 4], channel: u8) -> Result<Option<[u8; 3]>, String> {
    if !(1..=16).contains(&channel) || payload.iter().any(|v| !v.is_finite()) {
        return Err("midi-event-invalid: channel or nonfinite payload".into());
    }
    let status = match (kind & !RELEASE_CLASS, kind & RELEASE_CLASS != 0) {
        (2, false) => 0x90,
        (2, true) | (3, _) => 0x80,
        (4, _) => 0xb0,
        _ => return Ok(None),
    };
    if length < 2 || !(0.0..=127.0).contains(&payload[0]) || !(0.0..=127.0).contains(&payload[1]) {
        return Err("midi-event-invalid: expected number and raw value in 0..127".into());
    }
    Ok(Some([status | (channel - 1), payload[0] as u8, payload[1] as u8]))
}

pub fn is_release(bytes: &[u8; 3]) -> bool {
    bytes[0] & 0xf0 == 0x80 || (bytes[0] & 0xf0 == 0x90 && bytes[2] == 0)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cc_identity_survives_label_order_and_removal() {
        let original = parse_ccs(r#"[{"id":7,"name":"one","number":1},{"id":42,"name":"two","number":2}]"#).unwrap();
        let changed = parse_ccs(r#"[{"id":42,"name":"renamed","number":2}]"#).unwrap();
        assert_eq!(original[1].port(), changed[0].port());
        for text in [r#"[{"id":0,"name":"one","number":1}]"#,
            r#"[{"id":1,"name":"events","number":1}]"#,
            r#"[{"id":1,"name":"one","number":1},{"id":1,"name":"two","number":2}]"#,
            r#"[{"id":1,"name":"one","number":128}]"#] { assert!(parse_ccs(text).is_err()); }
    }
    #[test]
    fn event_conversion_uses_raw_values_and_selected_channel() {
        assert_eq!(event_bytes(2, 2, [60.0, 100.0, 1.0, 0.0], 16).unwrap(), Some([0x9f,60,100]));
        assert_eq!(event_bytes(3, 2, [60.0, 0.0, 0.0, 0.0], 1).unwrap(), Some([0x80,60,0]));
        assert_eq!(event_bytes(0x8003, 4, [60.0, 0.0, 1.0, 128.0], 2).unwrap(), Some([0x81,60,0]));
        assert_eq!(event_bytes(0x8002, 2, [60.0, 100.0, 0.0, 0.0], 2).unwrap(), Some([0x81,60,100]));
        assert_eq!(event_bytes(4, 2, [7.0, 64.0, 0.0, 0.0], 2).unwrap(), Some([0xb1,7,64]));
        assert!(is_release(&[0x90,60,0]));
        assert!(is_release(&[0x8f,60,100]));
        assert!(!is_release(&[0x90,60,1]));
        assert!(event_bytes(2, 1, [60.0,100.0,0.0,0.0], 1).is_err());
        assert!(event_bytes(4, 2, [7.0,128.0,0.0,0.0], 1).is_err());
        assert!(event_bytes(4, 2, [7.0,64.0,f32::NAN,0.0], 1).is_err());
        assert_eq!(event_bytes(5, 2, [1.0;4], 1).unwrap(), None);
    }
    #[test]
    fn the_cable_is_filled_to_the_next_tick_and_no_further() {
        for (hz, least) in [(30_u64, 6_000), (60, 10_300), (120, 10_300), (240, 10_300), (1000, 9_900)] {
            let (mut cable, tick, mut sent) = (Cable::default(), 1_000_000_000 / hz, 0);
            for now in (1..=hz * 10).map(|n| n * tick) {
                cable.tick(now);
                while cable.has_room() { cable.took_one(); sent += 1; }
                // A note of the next tick waits for one message at the most.
                assert!(cable.taken_until < now + tick + MESSAGE_NS, "{hz}");
            }
            assert!(sent >= least, "{hz} ticks a second carried {sent} in 10 s");
        }
        // Notes come first and take the controls' time.
        let mut cable = Cable::default();
        cable.tick(1_000_000_000);
        for _ in 0..40 { cable.took_one(); }
        cable.tick(1_010_000_000);
        assert!(!cable.has_room());
        cable.cleared();
        cable.tick(1_020_000_000);
        assert!(cable.has_room());
    }
    #[test]
    fn a_driver_slower_than_the_cable_falls_no_further_behind() {
        const LATENCY: u64 = 40_000_000;
        let tick = 1_000_000_000 / 120;
        // What a driver takes over a message beyond the cable's own time.
        for more in [0, 2_000, 100_000] {
            let (mut cable, mut waits, mut free) = (Cable::default(), std::collections::VecDeque::new(), 0);
            let (mut worst, mut sent) = (0, 0_u64);
            for now in (1..=120 * 60).map(|n| n * tick) {
                while let Some(due) = waits.front().copied().filter(|due: &u64| free.max(*due) <= now) {
                    let leaves = free.max(due);
                    (worst, sent, free) = (worst.max(leaves - due), sent + 1, leaves + MESSAGE_NS + more);
                    waits.pop_front();
                }
                cable.tick(now);
                while cable.has_room() { cable.took_one(); waits.push_back(now + LATENCY); }
                cable.port_has(now, waits.len() as u32, LATENCY);
            }
            assert!(worst < tick + LATENCY / 5, "{more} ns more a message: {} ms behind after a minute", worst / 1_000_000);
            assert!(sent * (MESSAGE_NS + more) > 58_000_000_000, "{more} ns more a message: {sent} sent");
        }
    }
    #[test]
    fn signal_cc_clamps_rounds_and_refuses_nonfinite() {
        assert_eq!(cc_value(-1.0), Some(0));
        assert_eq!(cc_value(0.5), Some(64));
        assert_eq!(cc_value(2.0), Some(127));
        assert_eq!(cc_value(f32::NAN), None);
    }
}
