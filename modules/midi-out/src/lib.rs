#[allow(warnings)]
mod bindings;
mod model;

use bindings::sentinel::{
    host0_4_0::{control_ports as ports, midi},
    host0_5_0::state_access,
    state::{params, types::Value as StateValue},
};
use serde_json::{json, Value};
use std::{cell::RefCell, collections::BTreeMap};

struct Component;
#[derive(Default)]
struct Runtime {
    ccs: Vec<model::Cc>,
    handle: Option<u32>,
    selection: Option<(String, i64)>,
    device_error: Option<String>,
    /// The device's name, read from the list as its port opened.
    device_name: String,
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
    settings: Option<(u8, f64)>,
    suspended: bool,
    last_cc: BTreeMap<u32, u8>,
    /// Each control's newest value. One that found no room is sent from here
    /// at a later tick, whether or not its cable brings a new one by then.
    newest_cc: BTreeMap<u32, u8>,
    cable: model::Cable,
    /// The control that found no room, first at the next tick.
    next_cc: usize,
    devices: Vec<Value>,
    started_ns: u64,
    input_dropped: u64,
    submitted: u64,
    send_refused: u64,
    /// The record last written at `status/state` and `status/state_detail`.
    record_written: Option<(String, String)>,
}
thread_local! { static RUNTIME: RefCell<Runtime> = RefCell::new(Runtime::default()); }

const PARAMS: &[(&str, &str, &str)] = &[
    ("device_id", "text", "\"\""), ("refresh_generation", "int", "0"),
    ("ccs_json", "text", "\"[]\""), ("channel", "int", "1"),
    ("latency_ms", "float", "40.0"), ("hardware_late_ms", "float", "10.0"),
    ("enabled", "bool", "true"), ("mode", "text", "\"run\""),
];
const OUTPUTS: &[&str] = &["sent_per_second", "queue_depth", "late_ms", "dropped", "saturated"];

impl bindings::exports::sentinel::runtime::prepare::Guest for Component {
    fn prepare(ctx: bindings::sentinel::runtime::types::PrepareContext)
        -> Result<bindings::sentinel::runtime::types::ExecutionPlan,
                  Vec<bindings::sentinel::graphics::types::Diagnostic>> {
        use bindings::sentinel::{graphics::types as gpu, runtime::types as plan};
        let ccs = params::get_text("ccs_json").and_then(|text| model::parse_ccs(&text))
            .map_err(|message| vec![gpu::Diagnostic {
                stage: "prepare".into(), code: "midi-ccs-invalid".into(), message,
                source: None, binding: Some("ccs_json".into()), revision: ctx.revision.clone(),
                scope: gpu::DiagnosticScope::Candidate, tick: None,
            }])?;
        let port = |name: String, direction, kind: &str| plan::PortDecl {
            name, direction, value_type: kind.into(), required: false, extent: None, format: None,
        };
        let mut declarations = vec![port("events".into(), plan::PortDirection::Input, "event")];
        declarations.extend(ccs.iter().map(|cc| port(cc.port(), plan::PortDirection::Input, "signal")));
        declarations.extend(OUTPUTS.iter().map(|name| port((*name).into(), plan::PortDirection::Output, "signal")));
        RUNTIME.with(|runtime| runtime.borrow_mut().ccs = ccs);
        Ok(plan::ExecutionPlan {
            parameters: PARAMS.iter().map(|(name, kind, default)| plan::ParameterLayout {
                name: (*name).into(), value_type: (*kind).into(), offset: 0, size: 0,
                alignment: 1, default_json: (*default).into(),
            }).collect(),
            ports: declarations, shaders: vec![], resources: vec![], source_map: vec![],
        })
    }
}

impl bindings::exports::sentinel::lifecycle::lifecycle::Guest for Component {
    fn init() {}
    fn on_event(_: String, _: Vec<u8>) {}
    fn process(_: Vec<u8>) -> Vec<u8> {
        // Handles, cancellation state and counters are transient. Durable
        // configuration comes only from ordinary parameters after restoration.
        let state = RUNTIME.with(|runtime| {
            let mut runtime = runtime.borrow_mut();
            match tick(&mut runtime) {
                Ok(value) => value,
                Err(error) => json!({"error":error, "device_open":runtime.handle.is_some() && runtime.away.is_none()}),
            }
        });
        serde_json::to_vec(&state).expect("MIDI output state is JSON representable")
    }
}
bindings::export!(Component with_types_in bindings);

fn diagnostic(error: bindings::sentinel::graphics::types::Diagnostic) -> String {
    format!("{}: {}", error.code, error.message)
}

/// How often the devices are listed again, so one plugged in later is found.
const LIST_EVERY_NS: u64 = 1_000_000_000;

/// How long a device that is there and did not open waits before it is asked
/// for again: another program may let it go.
const RETRY_AFTER_NS: u64 = 2_000_000_000;

/// Whether the list last read holds an output whose `field` is `value`.
fn holds_output(devices: &[Value], field: &str, value: &str) -> bool {
    devices.iter().any(|device| device[field] == value && device["direction"] == "output")
}

fn connected(handle: Option<u32>) -> Result<bool, String> {
    match handle {
        Some(handle) => midi::state(handle).map(|port| port.connected).map_err(diagnostic),
        None => Ok(false),
    }
}

/// Why the port is not open, as the host says it: it knows the device's name also where only its id was picked.
fn why_away() -> Option<String> {
    match state_access::get("midi/why") {
        Ok(Some(state_access::StampedValue { value: StateValue::Text(why), .. })) if !why.is_empty() => Some(why),
        _ => None,
    }
}

/// Opens the device picked, and one that was not there then as it is plugged
/// in; says whether its port serves. The host opens an unplugged device again
/// under the same handle.
fn sync_device(runtime: &mut Runtime, device: &str, refresh: i64, now: u64) -> Result<(), String> {
    let selection = (device.to_string(), refresh);
    let picked = runtime.selection.as_ref() != Some(&selection);
    if picked {
        if let Some(handle) = runtime.handle.take() { midi::close(handle).map_err(diagnostic)?; }
        runtime.selection = Some(selection);
        runtime.last_cc.clear();
        runtime.device_error = None;
        runtime.away = None;
        runtime.failed_listed = None;
        runtime.list_refused = false;
        runtime.devices.clear();
    }
    let mut open = connected(runtime.handle)?;
    let lost = runtime.handle.is_some() && !open && runtime.away.is_none();
    if lost {
        // A send refused as it left is said as that, not as the port's error.
        runtime.device_error = None;
    }
    let due = now.saturating_sub(runtime.listed_ns) >= LIST_EVERY_NS;
    if picked || (!runtime.list_refused && (lost || due)) {
        runtime.listed_ns = now;
        let was_there = holds_output(&runtime.devices, "id", device);
        match midi::enumerate() {
            Ok(devices) => runtime.devices = devices.iter().map(|d| json!({"id":d.id,"name":d.name,
                "direction":if d.direction == midi::Direction::Input {"input"} else {"output"}})).collect(),
            Err(error) => {
                // Kept until another explicit refresh or selection.
                runtime.list_refused = true;
                if runtime.handle.is_none() { runtime.device_error = Some(diagnostic(error)); }
            }
        }
        let came = holds_output(&runtime.devices, "id", device) && !was_there;
        // One that did not open is asked for again now and then, unless a
        // grant refused it.
        let denied = runtime.device_error.as_deref().is_some_and(|error| error.starts_with("capability-denied"));
        let again = runtime.failed_listed.is_some()
            && holds_output(&runtime.devices, "id", device)
            && !denied
            && now.saturating_sub(runtime.tried_ns) >= RETRY_AFTER_NS;
        if runtime.handle.is_none() && !device.is_empty() && (picked || came || again) {
            runtime.tried_ns = now;
            runtime.failed_listed = None;
            let entry = runtime.devices.iter().find(|entry| entry["id"] == device);
            let name = entry.and_then(|entry| entry["name"].as_str()).map(str::to_string);
            match midi::open_output(device) {
                Ok(handle) => {
                    runtime.handle = Some(handle);
                    runtime.device_error = None;
                    runtime.device_name = name.unwrap_or_else(|| device.to_string());
                    open = connected(runtime.handle)?;
                }
                Err(error) => {
                    runtime.device_error = Some(diagnostic(error));
                    runtime.failed_listed = name;
                }
            }
        }
    }
    if runtime.handle.is_none() && !holds_output(&runtime.devices, "id", device) {
        if let Some(name) = runtime.failed_listed.take() {
            runtime.device_error = Some(format!("device missing: {name}"));
        }
    }
    let away = (runtime.handle.is_some() && !open).then(|| {
        let name = &runtime.device_name;
        if name == device {
            // Picked before now, under an id that is not listed.
            why_away().unwrap_or_else(|| format!("device missing: {name}"))
        } else if holds_output(&runtime.devices, "name", name) {
            format!("{name} is not open yet")
        } else {
            format!("device missing: {name}")
        }
    });
    if runtime.away.is_some() && away.is_none() {
        // Back: it is sent each control's value again.
        runtime.last_cc.clear();
    }
    runtime.away = away;
    Ok(())
}

fn tick(runtime: &mut Runtime) -> Result<Value, String> {
    let now = ports::clock().map_err(diagnostic)?.monotonic_ns;
    if runtime.started_ns == 0 { runtime.started_ns = now; }
    let device = params::get_text("device_id")?;
    let refresh = params::get_int("refresh_generation")?;
    let channel = params::get_int("channel")?;
    let latency = params::get_float("latency_ms")?;
    let late_limit = params::get_float("hardware_late_ms")?;
    let enabled = params::get_bool("enabled")?;
    let mode = params::get_text("mode")?;
    if refresh < 0 || !(1..=16).contains(&channel) || !latency.is_finite()
        || !(0.0..=2000.0).contains(&latency) || !late_limit.is_finite()
        || !(0.0..=1000.0).contains(&late_limit) || !matches!(mode.as_str(), "run" | "freeze" | "bypass") {
        // Invalid settings cannot leave an earlier note generation sounding.
        if let Some(handle) = runtime.handle { midi::cancel(handle).map_err(diagnostic)?; }
        runtime.last_cc.clear();
        runtime.cable.cleared();
        return Err("midi-output-settings-invalid".into());
    }
    sync_device(runtime, &device, refresh, now)?;
    publish_record(runtime, &device);
    let settings = (channel as u8, latency);
    let suspended = !enabled || mode == "bypass";
    if runtime.settings != Some(settings) || (suspended && !runtime.suspended) {
        if let Some(handle) = runtime.handle { midi::cancel(handle).map_err(diagnostic)?; }
        runtime.last_cc.clear();
        runtime.cable.cleared();
    }
    runtime.settings = Some(settings);
    runtime.suspended = suspended;
    runtime.cable.tick(now);
    if mode != "freeze" {
        let batch = ports::event_read("events", 1024).map_err(diagnostic)?;
        if batch.overflow_per_second != 0.0 || batch.missed_per_second != 0.0 {
            runtime.device_error = Some("midi-event-input-overflow".into());
        }
        if !suspended {
            for event in batch.records {
                let payload = [event.payload.0, event.payload.1, event.payload.2, event.payload.3];
                match model::event_bytes(event.event_type, event.payload_len, payload, channel as u8) {
                    Ok(Some(bytes)) => {
                        let origin = if event.timestamp_ns == 0 { now } else { event.timestamp_ns };
                        let deadline = origin.checked_add((latency * 1e6).round() as u64);
                        if deadline.is_none() || (!model::is_release(&bytes)
                            && now.saturating_sub(deadline.unwrap()) > (late_limit * 1e6).round() as u64) {
                            runtime.input_dropped += 1;
                        } else { send(runtime, origin, latency, bytes); }
                    }
                    Ok(None) => (),
                    Err(_) => runtime.input_dropped += 1,
                }
            }
            let ccs = runtime.ccs.clone();
            for cc in &ccs {
                let Some(sample) = ports::signal_read(&cc.port()).map_err(diagnostic)? else {
                    runtime.newest_cc.remove(&cc.id);
                    continue;
                };
                // A sender on a slower clock than this one reads stale at the
                // ticks between; one that was never fresh is no value.
                if sample.stale && !runtime.newest_cc.contains_key(&cc.id) { continue; }
                if let Some(value) = model::cc_value(sample.value) { runtime.newest_cc.insert(cc.id, value); }
            }
            let first = runtime.next_cc;
            for place in (0..ccs.len()).map(|step| (first + step) % ccs.len()) {
                let cc = &ccs[place];
                let Some(value) = runtime.newest_cc.get(&cc.id).copied() else { continue };
                if runtime.last_cc.get(&cc.id) == Some(&value) { continue; }
                runtime.next_cc = place;
                if !runtime.cable.has_room() { break; }
                if send(runtime, now, latency, [0xb0 | (channel as u8 - 1), cc.number, value]) {
                    runtime.last_cc.insert(cc.id, value);
                }
                runtime.next_cc = place + 1;
            }
        }
    }
    let stats = runtime.handle.map(midi::state).transpose().map_err(diagnostic)?;
    if let Some(port) = &stats { runtime.cable.port_has(now, port.queued, (latency * 1e6).round() as u64); }
    let elapsed = now.saturating_sub(runtime.started_ns).max(1) as f64 / 1e9;
    let (sent, queued, dropped, saturated, rate, late, saturation_rate, drop_rate) = match &stats {
        Some(s) => (s.sent, s.queued, s.dropped, s.saturated, s.sent as f64 * 1e9 / s.interval_ns.max(1) as f64,
            s.last_sent_ns.zip(s.last_scheduled_ns).map(|(actual, target)| actual.saturating_sub(target) as f64 / 1e6).unwrap_or(0.0),
            s.saturation_per_second, s.drops_per_second),
        None => (0,0,0,0,0.0,0.0,0.0,0.0),
    };
    for (name, value) in [("sent_per_second",rate),("queue_depth",queued as f64),("late_ms",late),
        ("dropped",dropped as f64 + runtime.input_dropped as f64),("saturated",saturated as f64)] {
        ports::signal_write(name, value as f32).map_err(diagnostic)?;
    }
    Ok(json!({"devices":runtime.devices,"device_open":runtime.handle.is_some() && runtime.away.is_none(),
        "error":runtime.device_error.as_ref().or(runtime.away.as_ref()),
        "sent":sent,"queued":queued,"dropped":dropped,"saturated":saturated,
        "drops_per_second":drop_rate,"saturation_per_second":saturation_rate,
        "input_dropped":runtime.input_dropped,"input_drops_per_second":runtime.input_dropped as f64 / elapsed,
        "submitted":runtime.submitted,"send_refused":runtime.send_refused,
        "send_refusals_per_second":runtime.send_refused as f64 / elapsed,
        "interval_seconds":elapsed,"mode":mode,"enabled":enabled}))
}

/// Its record at `status/state` and `status/state_detail`, which its card
/// and the Inspector read: `live` while its port is open, `idle`
/// with no device picked, `blocked` when a grant refuses MIDI, `unavailable`
/// when its port is not there or does not open. With no device picked,
/// `status/state_cause` says so and the card reads Not Set Up.
/// Each leaf is written when it changes.
fn publish_record(runtime: &mut Runtime, device: &str) {
    let (word, detail) = endpoint_record(
        runtime.handle.is_some(),
        device,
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

fn send(runtime: &mut Runtime, origin: u64, latency: f64, bytes: [u8; 3]) -> bool {
    let Some(handle) = runtime.handle else { runtime.send_refused += 1; return false; };
    match midi::send_at(handle, &midi::Message { timestamp_ns: origin, bytes: bytes.to_vec() }, latency) {
        Ok(()) => { runtime.submitted += 1; runtime.cable.took_one(); true }
        Err(error) => {
            runtime.send_refused += 1;
            // A device that is away is said as that, and not once it is back.
            if runtime.away.is_none() { runtime.device_error = Some(diagnostic(error)); }
            false
        }
    }
}
