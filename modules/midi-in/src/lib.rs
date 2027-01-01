#[allow(warnings)]
mod bindings;
mod mapping;
mod model;

use bindings::sentinel::{
    host0_4_0::{control_ports as ports, midi},
    host0_5_0::state_access,
    state::{params, types::Value as StateValue},
    view::adapter,
};
use mapping::{Encoding, Mapping, Message};
use model::Control;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    cell::RefCell,
    collections::{BTreeMap, VecDeque},
};

struct Component;
#[derive(Default)]
struct Runtime {
    controls: Vec<Control>,
    device: String,
    /// The device's name, read from the list as its port opened.
    device_name: String,
    handle: Option<u32>,
    device_error: Option<String>,
    /// Why its open port serves nothing now: its device is unplugged.
    away: Option<String>,
    /// The name its device was listed under as an open of it failed. When a
    /// list read since lacks it, that open raced its leaving and it is said
    /// missing (Windows answers such an open in its own words).
    failed_listed: Option<String>,
    /// When the devices were listed last, on the control clock.
    listed_ns: u64,
    /// When its device was last asked for.
    tried_ns: u64,
    /// The host refused the list: asked again at a refresh or a selection.
    list_refused: bool,
    refresh_generation: Option<i64>,
    injected: VecDeque<midi::Message>,
    injection_error: Option<String>,
    /// Messages its own queue dropped, full when fed past its bound.
    injected_dropped: u64,
    /// The drop count last reported at `status/event_drops`.
    reported_drops: Option<u64>,
    /// The record last written at `status/state` and `status/state_detail`.
    record_written: Option<(String, String)>,
    /// The panel record last set, kept or refused.
    panel_written: Option<String>,
    /// Each learned control's value last written at `status/ctl_<id>`.
    values_shown: BTreeMap<u32, f32>,
}
thread_local! { static RUNTIME: RefCell<Runtime> = RefCell::new(Runtime::default()); }

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct State {
    mappings: BTreeMap<u32, Mapping>,
    configured: BTreeMap<u32, Control>,
    activity: VecDeque<Value>,
    observed_values: String,
    written_values: String,
    learn_consumed: bool,
    sequence: u32,
    received: u64,
    dropped: u64,
    /// Messages dropped by the device's queue and this node's own.
    event_drops: u64,
    drops_per_second: f64,
    interval_ns: u64,
    error: Option<String>,
    devices: Vec<Value>,
    device_open: bool,
    device_generation: i64,
}

fn write(name: &str, value: Value) -> Result<(), String> {
    ports::parameter_write(name, &value.to_string(), ports::ControlSource::Midi)
        .map_err(|e| format!("{}: {}", e.code, e.message))
}

impl bindings::exports::sentinel::runtime::prepare::Guest for Component {
    fn prepare(
        ctx: bindings::sentinel::runtime::types::PrepareContext,
    ) -> Result<
        bindings::sentinel::runtime::types::ExecutionPlan,
        Vec<bindings::sentinel::graphics::types::Diagnostic>,
    > {
        use bindings::sentinel::{graphics::types as gpu, runtime::types as plan};
        let controls = params::get_text("controls_json")
            .and_then(|text| model::parse_controls(&text))
            .map_err(|message| {
                vec![gpu::Diagnostic {
                    stage: "prepare".into(),
                    code: "midi-controls-invalid".into(),
                    message,
                    source: None,
                    binding: Some("controls_json".into()),
                    revision: ctx.revision.clone(),
                    scope: gpu::DiagnosticScope::Candidate,
                    tick: None,
                }]
            })?;
        let mut output_ports = vec![plan::PortDecl {
            name: "events".into(),
            direction: plan::PortDirection::Output,
            value_type: "event".into(),
            required: false,
            extent: None,
            format: None,
        }];
        output_ports.extend(controls.iter().map(|control| plan::PortDecl {
            name: control.port(),
            direction: plan::PortDirection::Output,
            value_type: "signal".into(),
            required: false,
            extent: None,
            format: None,
        }));
        RUNTIME.with(|runtime| runtime.borrow_mut().controls = controls);
        // Initial ordinary preparation has no target. Typed params use no
        // uniform layout, matching component_prepare's shared manifest plan.
        let parameters = PARAMS
            .iter()
            .map(|(name, kind, default)| plan::ParameterLayout {
                name: (*name).into(),
                value_type: (*kind).into(),
                offset: 0,
                size: 0,
                alignment: 1,
                default_json: (*default).into(),
            })
            .collect();
        Ok(plan::ExecutionPlan {
            parameters,
            ports: output_ports,
            shaders: vec![],
            resources: vec![],
            source_map: vec![],
        })
    }
}

// Kept in parity with sentinel.toml by the loaded-component preparation test.
const PARAMS: &[(&str, &str, &str)] = &[
    ("device_id", "text", "\"\""),
    ("refresh_generation", "int", "0"),
    ("controls_json", "text", "\"[]\""),
    ("values_json", "text", "\"{}\""),
    ("next_control_id", "int", "1"),
    ("learn", "bool", "false"),
    ("pickup", "bool", "true"),
    ("channel", "int", "0"),
    ("relative_encoding", "text", "\"twos_complement\""),
    ("relative_sensitivity", "float", "1.0"),
    ("notes", "bool", "true"),
    ("cc", "bool", "true"),
    ("pitch_bend", "bool", "true"),
    ("aftertouch", "bool", "true"),
    ("sysex", "bool", "false"),
];

impl bindings::exports::sentinel::lifecycle::lifecycle::Guest for Component {
    fn init() {}
    fn on_event(name: String, payload: Vec<u8>) {
        if name != "inject" { return; }
        RUNTIME.with(|runtime| {
            let mut runtime = runtime.borrow_mut();
            let result = serde_json::from_slice::<model::Injection>(&payload)
                .map_err(|e| format!("midi-inject-invalid: {e}"))
                .and_then(|input| Ok(midi::Message {
                    bytes: input.bytes()?.to_vec(), timestamp_ns: input.timestamp_ns,
                }));
            match result {
                Ok(input) if runtime.injected.len() < 1024 => runtime.injected.push_back(input),
                // Past its bound the queue drops the message and counts it;
                // the node is marked.
                Ok(_) => runtime.injected_dropped = runtime.injected_dropped.saturating_add(1),
                Err(error) => runtime.injection_error = Some(error),
            }
        });
    }
    fn process(bytes: Vec<u8>) -> Vec<u8> {
        let mut state: State = serde_json::from_slice(&bytes).unwrap_or_default();
        state.error = None;
        let result = RUNTIME.with(|runtime| tick(&mut runtime.borrow_mut(), &mut state));
        if let Err(error) = result {
            state.error = Some(error);
        }
        serde_json::to_vec(&state).expect("MIDI state is JSON representable")
    }
}
bindings::export!(Component with_types_in bindings);

fn tick(runtime: &mut Runtime, state: &mut State) -> Result<(), String> {
    let values_text = params::get_text("values_json")?;
    let configuration_changed = runtime
        .controls
        .iter()
        .any(|control| state.configured.get(&control.id) != Some(control));
    if values_text != state.observed_values || configuration_changed {
        let values: BTreeMap<u32, f32> =
            serde_json::from_str(&values_text).map_err(|e| e.to_string())?;
        for control in &runtime.controls {
            let value = values.get(&control.id).copied().unwrap_or(0.0);
            if !value.is_finite() || !(control.kind.minimum()..=1.0).contains(&value) {
                return Err("midi-held-value-invalid".into());
            }
        }
        for control in &runtime.controls {
            if values_text != state.written_values
                || state.configured.get(&control.id) != Some(control)
            {
                state
                    .mappings
                    .entry(control.id)
                    .or_default()
                    .reset(values.get(&control.id).copied().unwrap_or(0.0));
            }
        }
        state.configured = runtime
            .controls
            .iter()
            .map(|control| (control.id, control.clone()))
            .collect();
        state.observed_values = values_text;
    }
    state
        .mappings
        .retain(|id, _| runtime.controls.iter().any(|c| c.id == *id));
    for control in &runtime.controls {
        state.mappings.entry(control.id).or_default();
    }
    // Missing devices retain held outputs. The host opens an unplugged device
    // again under the same handle; one that was not there when it was picked
    // is opened once it is listed.
    let device_result = sync_device(runtime, state);
    publish_record(runtime);
    let learning = params::get_bool("learn")?;
    if !learning {
        state.learn_consumed = false;
    }
    let channel = params::get_int("channel")?;
    if !(0..=16).contains(&channel) {
        return Err("midi-channel-invalid".into());
    }
    let encoding: Encoding = serde_json::from_value(json!(params::get_text("relative_encoding")?))
        .map_err(|e| e.to_string())?;
    let sensitivity = params::get_float("relative_sensitivity")? as f32;
    if !sensitivity.is_finite() || !(0.1..=10.0).contains(&sensitivity) {
        return Err("midi-sensitivity-invalid".into());
    }
    let filters = [
        params::get_bool("cc")?,
        params::get_bool("notes")?,
        params::get_bool("pitch_bend")?,
        params::get_bool("aftertouch")?,
    ];
    let sysex = params::get_bool("sysex")?;
    let mut events = Vec::new();
    let mut changed = false;
    let mut incoming = Vec::new();
    if let Some(handle) = runtime.handle {
        let batch = midi::read(handle, 1024).map_err(|e| e.code)?;
        state.dropped = batch.dropped;
        state.drops_per_second = batch.drops_per_second;
        state.interval_ns = batch.interval_ns;
        incoming = batch.messages;
    }
    // Every message dropped, by the device's queue or this node's own, is
    // reported once it changes: the host marks the node with the count.
    let drops = state.dropped.saturating_add(runtime.injected_dropped);
    state.event_drops = drops;
    if runtime.reported_drops != Some(drops) {
        let _ = state_access::set("status/event_drops", &StateValue::Integer(drops.min(i64::MAX as u64) as i64));
        runtime.reported_drops = Some(drops);
    }
    let room = 1024usize.saturating_sub(incoming.len());
    let take = room.min(runtime.injected.len());
    incoming.extend(runtime.injected.drain(..take));
    let mut first_write_error: Option<String> = None;
    {
        for input in incoming {
            let parsed = Message::parse(&input.bytes, input.timestamp_ns);
            let accepted = parsed.is_some_and(|m| {
                filters.get(m.kind as usize).copied().unwrap_or(false)
                    && (channel == 0 || channel == m.channel as i64)
            });
            if !accepted && !(sysex && input.bytes.first() == Some(&0xf0)) {
                continue;
            }
            state.received = state.received.saturating_add(1);
            state
                .activity
                .push_front(json!({"bytes":input.bytes,"timestamp_ns":input.timestamp_ns}));
            state.activity.truncate(model::ACTIVITY_ROWS);
            let Some(message) = parsed else {
                continue;
            };
            if learning && !state.learn_consumed {
                let learned = (|| -> Result<(), String> {
                let mut controls = runtime.controls.clone();
                let id = u32::try_from(params::get_int("next_control_id")?)
                    .map_err(|_| "midi-id-invalid")?;
                let next = model::learn(&mut controls, id, message, params::get_bool("pickup")?)?;
                // Reserve identity before publishing a structural change. A
                // refused config write can leave a gap, never a reused ID.
                write("next_control_id", json!(next))?;
                write(
                    "controls_json",
                    json!(serde_json::to_string(&controls).unwrap()),
                )?;
                state.learn_consumed = true;
                write("learn", json!(false))?;
                Ok(())
                })();
                if let Err(error) = learned {
                    first_write_error.get_or_insert(error);
                }
            }
            for control in &runtime.controls {
                if !control.matches(message) {
                    continue;
                }
                let Some(mapping) = state.mappings.get_mut(&control.id) else {
                    continue;
                };
                let value = mapping.apply(
                    message,
                    control.mode,
                    encoding,
                    sensitivity,
                );
                if !control.target.is_empty() {
                    if let Err(error) = write(&control.target, json!(value)) {
                        first_write_error.get_or_insert(error);
                    }
                }
                changed = true;
            }
            events.push(ports::EventRecord {
                source_id: 0,
                sequence: state.sequence,
                timestamp_ns: message.timestamp_ns,
                intra_frame_offset: 0.0,
                event_type: message.event_type(),
                payload_len: 4,
                payload: (
                    message.number as f32,
                    message.raw as f32,
                    message.channel as f32,
                    message.status as f32,
                ),
            });
            state.sequence = state.sequence.wrapping_add(1);
        }
    }
    if changed {
        let values: BTreeMap<_, _> = state
            .mappings
            .iter()
            .map(|(id, mapping)| (*id, mapping.value))
            .collect();
        let text = serde_json::to_string(&values).unwrap();
        match write("values_json", json!(text)) {
            Ok(()) => state.written_values = text,
            Err(error) => { first_write_error.get_or_insert(error); }
        }
    }
    if !events.is_empty() {
        ports::event_write("events", &events).map_err(|e| e.code)?;
    }
    for control in &runtime.controls {
        if let Some(mapping) = state.mappings.get(&control.id) {
            ports::signal_write(&control.port(), mapping.value)
                .map_err(|e| e.code)?;
        }
    }
    show_panel(runtime, state);
    if let Some(error) = runtime.injection_error.take() { return Err(error); }
    // Host parameter refusals are already recorded as attributed recoverable
    // diagnostics. Keep the cook committed so unrelated controls and output
    // ports survive the refused target.
    let _ = first_write_error;
    device_result
}

/// Its panel: each learned control's value written
/// at `status/ctl_<id>` when it changes, which the panel's meter for it
/// reads, and the panel itself ([`model::panel`]) set through
/// `sentinel:view@0.1.0`'s adapter when the controls change. A record equal
/// to the one held writes nothing on the host, so a reopened project's saved
/// panel stays as saved. A refusal is said at `status/panel_refused`, which a
/// record the host keeps clears, and the same record is not tried again. A
/// control learned prepares a new revision, so what is said there is read
/// from the leaf, not held: an earlier revision may have said it.
fn show_panel(runtime: &mut Runtime, state: &State) {
    for control in &runtime.controls {
        let Some(mapping) = state.mappings.get(&control.id) else {
            continue;
        };
        if runtime.values_shown.get(&control.id) != Some(&mapping.value) {
            let leaf = format!("status/{}", control.port());
            let _ = state_access::set(&leaf, &StateValue::Float(mapping.value as f64));
            runtime.values_shown.insert(control.id, mapping.value);
        }
    }
    let controls = &runtime.controls;
    runtime.values_shown.retain(|id, _| controls.iter().any(|control| control.id == *id));
    let record = model::panel(&runtime.controls);
    if runtime.panel_written.as_deref() == Some(record.as_str()) {
        return;
    }
    let refused = match adapter::replace("panel", record.as_bytes()) {
        Ok(_) => String::new(),
        Err(refusal) => format!("{}: {}", refusal.code, refusal.message),
    };
    let said = match state_access::get("status/panel_refused") {
        Ok(Some(state_access::StampedValue { value: StateValue::Text(said), .. })) => said,
        _ => String::new(),
    };
    if refused != said {
        let _ = state_access::set("status/panel_refused", &StateValue::Text(refused));
    }
    runtime.panel_written = Some(record);
}

/// Its record at `status/state` and `status/state_detail`, which its card
/// and the Inspector read: `live` while its port is open, `idle`
/// with no device picked, `blocked` when a grant refuses MIDI, `unavailable`
/// when its port is not there or does not open. With no device picked,
/// `status/state_cause` says so and the card reads Not Set Up.
/// Each leaf is written when it changes.
fn publish_record(runtime: &mut Runtime) {
    let (word, detail) = endpoint_record(
        runtime.handle.is_some(),
        &runtime.device,
        runtime.device_error.as_deref().or(runtime.away.as_deref()),
    );
    if runtime
        .record_written
        .as_ref()
        .is_none_or(|(written, said)| written != word || *said != detail)
    {
        let _ = state_access::set("status/state", &StateValue::Text(word.into()));
        let _ = state_access::set("status/state_detail", &StateValue::Text(detail.clone()));
        let cause = if detail == NO_DEVICE { "no MIDI device picked on this computer" } else { "" };
        let _ = state_access::set("status/state_cause", &StateValue::Text(cause.into()));
        runtime.record_written = Some((word.to_string(), detail));
    }
}

/// What its record says with no device picked.
const NO_DEVICE: &str = "no MIDI device picked";

/// The record's word and detail: a refused capability is `blocked`, any
/// other listing or open failure `unavailable` in the port's own words.
fn endpoint_record(open: bool, device: &str, error: Option<&str>) -> (&'static str, String) {
    match error {
        Some(error) if error.starts_with("capability-denied") => ("blocked", error.to_string()),
        Some(error) => (
            "unavailable",
            error.strip_prefix("midi-io: ").unwrap_or(error).to_string(),
        ),
        None if open => ("live", String::new()),
        None if device.is_empty() => ("idle", NO_DEVICE.into()),
        None => ("idle", String::new()),
    }
}

/// How often the devices are listed again, so one plugged in later is found.
const LIST_EVERY_NS: u64 = 1_000_000_000;

/// How long a device that is there and did not open waits before it is asked
/// for again: another program may let it go.
const RETRY_AFTER_NS: u64 = 2_000_000_000;

fn said(error: bindings::sentinel::graphics::types::Diagnostic) -> String {
    format!("{}: {}", error.code, error.message)
}

/// Whether the list last read holds an input whose `field` is `value`.
fn holds_input(devices: &[Value], field: &str, value: &str) -> bool {
    devices.iter().any(|device| device[field] == value && device["direction"] == "input")
}

/// Lists the devices again. Enumeration is a real host call, scoped like
/// opening; a refused one is kept until another explicit refresh or selection.
fn list_devices(runtime: &mut Runtime, state: &mut State) {
    match midi::enumerate() {
        Ok(devices) => state.devices = devices
            .into_iter()
            .map(|device| {
                json!({
                    "id":device.id,"name":device.name,"direction":match device.direction {
                        midi::Direction::Input => "input", midi::Direction::Output => "output"
                    }
                })
            })
            .collect(),
        Err(error) => {
            runtime.list_refused = true;
            if runtime.handle.is_none() {
                runtime.device_error = Some(said(error));
            }
        }
    }
}

/// Why the port is not open, as the host says it: it knows the device's name also where only its id was picked.
fn why_away() -> Option<String> {
    match state_access::get("midi/why") {
        Ok(Some(state_access::StampedValue { value: StateValue::Text(why), .. })) if !why.is_empty() => Some(why),
        _ => None,
    }
}

fn sync_device(runtime: &mut Runtime, state: &mut State) -> Result<(), String> {
    let device = params::get_text("device_id")?;
    let generation = params::get_int("refresh_generation")?;
    if generation < 0 {
        return Err("midi-refresh-generation-invalid".into());
    }
    let now = ports::clock().map_err(said)?.monotonic_ns;
    let picked = device != runtime.device || runtime.refresh_generation != Some(generation);
    if picked {
        state.device_open = false;
        if let Some(handle) = runtime.handle.take() {
            midi::close(handle).map_err(said)?;
        }
        runtime.device = device.clone();
        runtime.refresh_generation = Some(generation);
        runtime.device_error = None;
        runtime.away = None;
        runtime.failed_listed = None;
        runtime.list_refused = false;
        state.device_generation = generation;
        state.devices.clear();
    }
    let connected = |handle: Option<u32>| match handle {
        Some(handle) => midi::state(handle).map(|port| port.connected).map_err(said),
        None => Ok(false),
    };
    let mut open = connected(runtime.handle)?;
    let lost = runtime.handle.is_some() && !open && runtime.away.is_none();
    let due = now.saturating_sub(runtime.listed_ns) >= LIST_EVERY_NS;
    if picked || (!runtime.list_refused && (lost || due)) {
        runtime.listed_ns = now;
        let was_there = holds_input(&state.devices, "id", &device);
        list_devices(runtime, state);
        // Opened as it is picked, and, when it was not there then, as it is
        // plugged in: never again and again at control rate. One that did not
        // open is asked for again now and then, unless a grant refused it.
        let came = holds_input(&state.devices, "id", &device) && !was_there;
        let denied = runtime.device_error.as_deref().is_some_and(|error| error.starts_with("capability-denied"));
        let again = runtime.failed_listed.is_some()
            && holds_input(&state.devices, "id", &device)
            && !denied
            && now.saturating_sub(runtime.tried_ns) >= RETRY_AFTER_NS;
        if runtime.handle.is_none() && !runtime.list_refused && !device.is_empty() && (picked || came || again) {
            runtime.tried_ns = now;
            runtime.device_error = None;
            runtime.failed_listed = None;
            let entry = state.devices.iter().find(|entry| entry["id"] == device);
            let name = entry.and_then(|entry| entry["name"].as_str()).map(str::to_string);
            match midi::open_input(&device) {
                Ok(handle) => {
                    runtime.handle = Some(handle);
                    runtime.device_name = name.unwrap_or_else(|| device.clone());
                    open = connected(runtime.handle)?;
                }
                Err(error) => {
                    runtime.device_error = Some(said(error));
                    runtime.failed_listed = name;
                }
            }
        }
    }
    if runtime.handle.is_none() && !holds_input(&state.devices, "id", &device) {
        if let Some(name) = runtime.failed_listed.take() {
            runtime.device_error = Some(format!("device missing: {name}"));
        }
    }
    // The host opens an unplugged device again under the same handle; the
    // node's diagnostics hold its own reason while it has not.
    runtime.away = (runtime.handle.is_some() && !open).then(|| {
        let name = &runtime.device_name;
        if *name == device {
            // Picked before now, under an id that is not listed.
            why_away().unwrap_or_else(|| format!("device missing: {name}"))
        } else if holds_input(&state.devices, "name", name) {
            format!("{name} is not open yet")
        } else {
            format!("device missing: {name}")
        }
    });
    state.device_open = open;
    runtime.device_error.clone().or_else(|| runtime.away.clone()).map_or(Ok(()), Err)
}
