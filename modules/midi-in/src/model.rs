use crate::mapping::{Kind, Message, Mode};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::BTreeSet;

// The most controls a node learns, and the latest messages it shows.
pub const MAX_CONTROLS: usize = 64;
pub const ACTIVITY_ROWS: usize = 16;
pub const MAX_ID: u32 = i32::MAX as u32 - 17;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Control {
    pub id: u32,
    pub name: String,
    pub kind: Kind,
    pub mode: Mode,
    pub channel: u8,
    pub number: u8,
    #[serde(default)]
    pub target: String,
}
impl Control {
    pub fn port(&self) -> String {
        format!("ctl_{}", self.id)
    }
    pub fn matches(&self, message: Message) -> bool {
        self.kind == message.kind
            && self.channel == message.channel
            && self.number == message.number
    }
}

pub fn parse_controls(text: &str) -> Result<Vec<Control>, String> {
    let controls: Vec<Control> = serde_json::from_str(text).map_err(|e| e.to_string())?;
    if controls.len() > MAX_CONTROLS {
        return Err("64-control limit reached".into());
    }
    let mut ids = BTreeSet::new();
    for control in &controls {
        if control.id == 0 || control.id > MAX_ID || !ids.insert(control.id) {
            return Err("invalid or duplicate control id".into());
        }
        if control.name.is_empty()
            || !(1..=16).contains(&control.channel)
            || control.number > 127
            || (control.kind == Kind::PitchBend && control.number != 0)
        {
            return Err("invalid control name or MIDI address".into());
        }
        if !control.target.is_empty() {
            let valid = control
                .target
                .strip_prefix("/sentinel/modules/")
                .and_then(|p| p.split_once("/params/"))
                .is_some_and(|(node, leaf)| {
                    !node.is_empty() && !node.contains('/') && !leaf.is_empty()
                });
            if !valid {
                return Err("target must be an absolute module parameter path".into());
            }
        }
    }
    Ok(controls)
}

pub fn learn(
    controls: &mut Vec<Control>,
    next_id: u32,
    message: Message,
    pickup: bool,
) -> Result<u32, String> {
    // The durable high-water mark lives separately from the list so deletion
    // never reuses an identity that a saved cable may still reference.
    if controls.len() >= MAX_CONTROLS
        || next_id == 0
        || next_id > MAX_ID
        || controls.iter().any(|c| c.id >= next_id)
    {
        return Err("control capacity or identity space exhausted".into());
    }
    controls.push(Control {
        id: next_id,
        name: format!("{:?} {}", message.kind, message.number),
        kind: message.kind,
        mode: if pickup { Mode::Pickup } else { Mode::Absolute },
        channel: message.channel,
        number: message.number,
        target: String::new(),
    });
    Ok(next_id + 1)
}

/// The panel MIDI In sets for itself while it runs (through `sentinel:view@0.1.0`'s adapter): a Learn toggle bound to its
/// `learn` parameter over a row for each learned control, the control's name
/// and channel beside a meter bound to its `status/ctl_<id>` leaf, which the
/// module writes with the control's value. Its rows are the controls a
/// person learned, so its package declares no panel; the record changes only
/// when the controls do.
pub fn panel(controls: &[Control]) -> String {
    let mut rows = vec![json!({"kind": "toggle", "id": "learn", "label": "Learn", "bind": "params/learn"})];
    if controls.is_empty() {
        rows.push(json!({"kind": "text", "id": "none", "label": "No learned controls: press Learn, then move one."}));
    }
    for control in controls {
        let port = control.port();
        rows.push(json!({"kind": "row", "id": format!("{port}_row"), "children": [
            {"kind": "text", "id": format!("{port}_name"), "label": format!("{} (ch {})", control.name, control.channel)},
            {"kind": "meter", "id": port, "bind": format!("status/{port}"),
             "min": control.kind.minimum(), "max": 1.0},
        ]}));
    }
    json!({"schema": "sentinel.view", "version": 1, "root": {"kind": "column", "id": "midi_in", "children": rows}})
        .to_string()
}

/// A message given to the node by its inject action, stamped by the host.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Injection {
    pub channel: u8,
    pub number: u8,
    pub value: u16,
    #[serde(rename = "type")]
    pub kind: String,
    pub timestamp_ns: u64,
}
impl Injection {
    pub fn bytes(&self) -> Result<[u8; 3], String> {
        if !(1..=16).contains(&self.channel) || self.number > 127
            || self.value > if self.kind == "pitch_bend" { 16383 } else { 127 }
        { return Err("midi-inject-address-invalid".into()); }
        let status = match self.kind.as_str() {
            "cc" => 0xb0, "note" | "note_on" => 0x90, "note_off" => 0x80,
            "pitch_bend" => 0xe0, "aftertouch" => 0xa0,
            _ => return Err("midi-inject-type-invalid".into()),
        };
        Ok([status | (self.channel - 1),
            if status == 0xe0 { (self.value & 127) as u8 } else { self.number },
            if status == 0xe0 { (self.value >> 7) as u8 } else { self.value as u8 }])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn learned_identity_survives_descriptor_roundtrip_rename_reorder_and_removal() {
        let mut controls = vec![];
        let mut next = 1;
        for number in [7, 8] {
            next = learn(
                &mut controls,
                next,
                Message::parse(&[0xb0, number, 10], 77).unwrap(),
                false,
            )
            .unwrap();
        }
        assert_eq!(controls[0].port(), "ctl_1");
        controls[0].name = "Renamed".into();
        controls.reverse();
        let restored = parse_controls(&serde_json::to_string(&controls).unwrap()).unwrap();
        assert_eq!(controls, restored);
        assert_eq!(restored[1].port(), "ctl_1");
        controls.clear();
        learn(
            &mut controls,
            next,
            Message::parse(&[0xb0, 9, 10], 0).unwrap(),
            true,
        )
        .unwrap();
        assert_eq!(controls[0].port(), "ctl_3");
        assert_eq!(controls[0].mode, Mode::Pickup);
    }
    /// The panel holds the Learn toggle, then one row per learned
    /// control in the list's order, its meter bound to the control's status
    /// leaf over the control's range; the same controls give the same record.
    #[test]
    fn the_panel_lists_each_learned_control_beside_its_meter() {
        let empty: serde_json::Value = serde_json::from_str(&panel(&[])).unwrap();
        let rows = empty["root"]["children"].as_array().unwrap();
        assert_eq!(rows[0]["bind"], "params/learn");
        assert_eq!(rows.len(), 2, "the Learn toggle and a line saying none is learned");
        let mut controls = vec![];
        let mut next = 1;
        for bytes in [[0xb0, 7, 10], [0xe1, 0, 64]] {
            next = learn(&mut controls, next, Message::parse(&bytes, 0).unwrap(), false).unwrap();
        }
        let record = panel(&controls);
        assert_eq!(record, panel(&controls), "the same controls, the same record");
        let shown: serde_json::Value = serde_json::from_str(&record).unwrap();
        let rows = shown["root"]["children"].as_array().unwrap();
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[1]["children"][0]["label"], "Cc 7 (ch 1)");
        assert_eq!(rows[1]["children"][1]["bind"], "status/ctl_1");
        assert_eq!(rows[1]["children"][1]["min"], 0.0);
        assert_eq!(rows[2]["children"][0]["label"], "PitchBend 0 (ch 2)");
        assert_eq!(rows[2]["children"][1]["bind"], "status/ctl_2");
        assert_eq!(rows[2]["children"][1]["min"], -1.0, "a pitch bend's meter runs from -1");
        controls[0].name = "Fader".into();
        assert!(panel(&controls).contains("Fader (ch 1)"), "a renamed control renames its row");
    }
    #[test]
    fn descriptor_validation_rejects_whole_invalid_configuration() {
        let valid = r#"[{"id":1,"name":"x","kind":"cc","mode":"pickup","channel":1,"number":7}]"#;
        for invalid in [
            valid.replace("\"id\":1", "\"id\":0"),
            valid.replace("\"channel\":1", "\"channel\":17"),
            valid.replace("\"number\":7", "\"number\":128"),
            valid.replace("\"cc\"", "\"pitch_bend\""),
            valid.replace("\"pickup\"", "\"unknown\""),
        ] {
            assert!(parse_controls(&invalid).is_err(), "{invalid}");
        }
        let one = parse_controls(valid).unwrap().remove(0);
        assert!(parse_controls(&serde_json::to_string(&vec![one; 2]).unwrap()).is_err());
        let too_many: Vec<_> = (1..=65)
            .map(|id| Control {
                id,
                name: "x".into(),
                kind: Kind::Cc,
                mode: Mode::Absolute,
                channel: 1,
                number: 7,
                target: String::new(),
            })
            .collect();
        assert!(parse_controls(&serde_json::to_string(&too_many).unwrap()).is_err());
    }
}
