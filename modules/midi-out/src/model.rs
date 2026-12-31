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

pub fn cc_value(value: f32) -> Option<u8> {
    value.is_finite().then(|| (value.clamp(0.0, 1.0) * 127.0).round() as u8)
}

pub fn event_bytes(kind: u16, length: u16, payload: [f32; 4], channel: u8) -> Result<Option<[u8; 3]>, String> {
    if !(1..=16).contains(&channel) || payload.iter().any(|v| !v.is_finite()) {
        return Err("midi-event-invalid: channel or nonfinite payload".into());
    }
    let status = match kind { 2 => 0x90, 3 => 0x80, 4 => 0xb0, _ => return Ok(None) };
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
    fn signal_cc_clamps_rounds_and_refuses_nonfinite() {
        assert_eq!(cc_value(-1.0), Some(0));
        assert_eq!(cc_value(0.5), Some(64));
        assert_eq!(cc_value(2.0), Some(127));
        assert_eq!(cc_value(f32::NAN), None);
    }
}
