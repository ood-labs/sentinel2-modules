//! OSC In on the public API: OSC 1.0 from a UDP port, through the host's `net.udp` receive
//! service, written to parameters with value source `osc`.
//!
//! The node binds the endpoint its `address` and `port` parameters name. The
//! host's receive service reads the socket on a thread of its own, stamps
//! each datagram with the monotonic clock as it arrives and keeps it in a
//! bounded ring; each evaluation drains the ring through `udp.recv`, which
//! reports what the ring dropped. A datagram that does not decode as one OSC
//! packet, or leaves bytes over after it, is counted as malformed and writes
//! nothing. Bundles are opened and their
//! messages taken in order; a bundle's time tag is not waited for.
//!
//! Each mapping in `mappings` (`{"id", "address", "target", "argument"}`)
//! writes argument `argument` (from 0) of every message whose address
//! pattern matches its OSC address to its target parameter, through the
//! control-ports `parameter-write` with source `osc`. A target is a full
//! parameter path or a bare name of this node's own parameter. Numbers,
//! booleans and strings are written as they arrive; a float argument is
//! written as its shortest decimal, so 0.73 sent is 0.73 read. A write the
//! host refuses (no approval for the path, a value out of the parameter's
//! range) is counted and leaves the rest of the evaluation going.
//!
//! Each message also leaves on the `events` output: an Event of kind
//! [`OSC_MESSAGE_EVENT`] stamped with its arrival, its first four arguments
//! in the payload (numbers as they are, anything else 0).
//!
//! Presets: a message no mapping
//! takes at `/sentinel/presets/recall` recalls the preset its string names
//! ("<name>" or "<name> <instance>", or the two as two strings), and one at
//! `/sentinel/presets/<name>/recall` recalls `<name>` when its first argument
//! reads 0.5 or more (a number, a true bool, or a string that is not a number
//! and not empty), so a button's release recalls nothing. A mapping whose
//! target is a preset's path (`/sentinel/presets/<scope>/<name>`) recalls it
//! the same way, on its `instance` (empty for the first node of the preset's
//! module) over its `morph` seconds. Each is the node's invoke of
//! `/sentinel/presets/actions/recall` or `morph` under its `[state] invoke`
//! grant: the host finds the preset by name or slug, Project then Library
//! then Bundled, and starts it on the morph engine a cue's recall runs on. A
//! refused recall is counted and named in `status/message`, and leaves the
//! rest of the evaluation going.
//!
//! Status leaves: `status/state` and `status/state_detail`, the record its
//! card and the Inspector read: `live` while it
//! listens; `blocked` while its approval does not name the endpoint or
//! another node or program holds the address; `unavailable` while the
//! address is not an IP address or the system cannot open a socket there;
//! the reason beside it. Then `status/message`, `status/listening`, `status/received`
//! (datagrams), `status/dropped` (datagrams the ring dropped),
//! `status/malformed`, `status/messages`, `status/written`,
//! `status/refused`, `status/unmapped` (messages no mapping took and no
//! preset address answered), `status/presets_recalled`,
//! `status/presets_refused`, `status/last_address` and
//! `status/last_arrival_ns`. A mapping that can't be read is left out alone:
//! why is in `status/message` and, by its `id`, in `status/records/mappings`,
//! which the Inspector shows under its name. One without a target waits.

#[allow(warnings)]
mod bindings;

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::net::IpAddr;

use bindings::exports::sentinel::lifecycle::lifecycle::Guest;
use bindings::sentinel::host0_4_0::{control_ports as ports, udp};
use bindings::sentinel::host0_11_0::state_invoke;
use bindings::sentinel::host0_5_0::state_access;
use bindings::sentinel::state::params;
use bindings::sentinel::state::types::Value;
use rosc::address::{Matcher, OscAddress};
use rosc::{OscMessage, OscPacket, OscType};
use serde::{Deserialize, Serialize};

/// The Event kind of an OSC message on `events`.
pub const OSC_MESSAGE_EVENT: u16 = 16;
/// The most datagrams one evaluation drains; the host bounds it to the
/// Event capacity.
const RECV_LIMIT: u32 = 1024;
/// The most Events one evaluation stages on `events`.
const EVENT_LIMIT: usize = 1024;
/// The most mappings a node holds.
const MAX_MAPPINGS: usize = 64;
/// How long a socket the host could not open waits before it is asked for
/// again.
const RETRY_NS: u64 = 1_000_000_000;
/// The address that names a preset in its string.
const PRESET_RECALL_ADDRESS: &str = "/sentinel/presets/recall";
/// The address `/sentinel/presets/<name>/recall`, and a
/// preset's path `/sentinel/presets/<scope>/<name>`.
const PRESETS_ROOT: &str = "/sentinel/presets/";
const TRIGGER_SUFFIX: &str = "/recall";
/// The host's preset actions a node reaches.
const PRESET_RECALL: &str = "/sentinel/presets/actions/recall";
const PRESET_MORPH: &str = "/sentinel/presets/actions/morph";
/// The leaf that says, by record id, why a mapping is left out.
const LEFT_OUT: &str = "records/mappings";
/// The preset scopes a mapping's target may name.
const PRESET_SCOPES: [&str; 3] = ["project", "library", "bundled"];
/// The most preset recalls one evaluation asks for; the rest are refused
/// and counted.
const RECALL_LIMIT: u32 = 64;

/// The counters, kept by the host across a reload.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct State {
    received: u64,
    dropped: u64,
    malformed: u64,
    messages: u64,
    written: u64,
    refused: u64,
    unmapped: u64,
    events_dropped: u64,
    sequence: u32,
    last_address: String,
    last_arrival_ns: u64,
    presets_recalled: u64,
    presets_refused: u64,
    /// The last refused recall and why, until a recall lands.
    preset_refusal: String,
    /// The recalls asked for in this evaluation, against [`RECALL_LIMIT`].
    #[serde(skip)]
    recalls_now: u32,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    #[serde(default)]
    id: serde_json::Value,
    address: String,
    #[serde(default)]
    target: String,
    #[serde(default)]
    argument: u32,
    /// A preset target's node, empty for the first of its module.
    #[serde(default)]
    instance: String,
    /// A preset target's morph, in seconds; 0 recalls it at once.
    #[serde(default)]
    morph: f64,
}

struct Mapping {
    address: String,
    osc: OscAddress,
    target: String,
    argument: usize,
    instance: String,
    morph: f64,
}

/// The list as read: the mappings that work, and why each other is left out.
#[derive(Default)]
struct Mappings {
    work: Vec<Mapping>,
    left_out: Vec<String>,
    /// The same reasons by the record's id, for the Inspector.
    notes: serde_json::Map<String, serde_json::Value>,
}

/// Why no message can be sent to `address`, if none can.
fn address_fault(address: &str) -> Option<String> {
    if !address.starts_with('/') {
        return Some("an OSC address begins with /".into());
    }
    OscAddress::new(address.to_string()).err().map(|_| format!("{address:?} is not an OSC address"))
}

/// The list's mappings; an error only where the list itself doesn't read.
fn parse_mappings(text: &str) -> Result<Mappings, String> {
    let text = text.trim();
    let mut read = Mappings::default();
    if text.is_empty() {
        return Ok(read);
    }
    let records: Vec<Record> =
        serde_json::from_str(text).map_err(|error| format!("the mappings do not read: {error}"))?;
    if records.len() > MAX_MAPPINGS {
        return Err(format!("{} mappings; a node holds at most {MAX_MAPPINGS}", records.len()));
    }
    for record in records {
        let id = match &record.id {
            serde_json::Value::String(id) => id.clone(),
            id => id.to_string(),
        };
        let address = record.address.clone();
        match mapping(record) {
            Ok(Some(mapping)) => read.work.push(mapping),
            Ok(None) => {}
            Err(why) => {
                read.left_out.push(format!("{address:?} is left out: {why}"));
                read.notes.insert(id, why.into());
            }
        }
    }
    Ok(read)
}

/// One record as a mapping, or why it is left out; none for a record just
/// added, its target still to be typed.
fn mapping(record: Record) -> Result<Option<Mapping>, String> {
    if let Some(why) = address_fault(&record.address) {
        return Err(why);
    }
    let osc = OscAddress::new(record.address.clone()).map_err(|_| format!("{:?} is not an OSC address", record.address))?;
    if record.argument > 15 {
        return Err(format!("argument {} is past 15", record.argument));
    }
    if !(record.morph.is_finite() && (0.0..=600.0).contains(&record.morph)) {
        return Err(format!("a morph of {} s is not 0 to 600", record.morph));
    }
    let target = record.target.trim().to_string();
    if target.is_empty() {
        return Ok(None);
    }
    Ok(Some(Mapping {
        address: record.address,
        osc,
        target,
        argument: record.argument as usize,
        instance: record.instance.trim().to_string(),
        morph: record.morph,
    }))
}

/// An argument as the JSON a parameter write takes, or none for a kind no
/// parameter holds.
fn json_of(argument: &OscType) -> Option<String> {
    match argument {
        OscType::Int(value) => Some(value.to_string()),
        OscType::Long(value) => Some(value.to_string()),
        OscType::Float(value) if value.is_finite() => serde_json::to_string(value).ok(),
        OscType::Double(value) if value.is_finite() => serde_json::to_string(value).ok(),
        OscType::Bool(value) => Some(value.to_string()),
        OscType::String(value) => serde_json::to_string(value).ok(),
        _ => None,
    }
}

/// An argument as an Event payload lane.
fn lane(argument: &OscType) -> f32 {
    let value = match argument {
        OscType::Int(value) => *value as f32,
        OscType::Long(value) => *value as f32,
        OscType::Float(value) => *value,
        OscType::Double(value) => *value as f32,
        OscType::Bool(value) => f32::from(u8::from(*value)),
        _ => 0.0,
    };
    if value.is_finite() { value } else { 0.0 }
}

fn flatten(packet: OscPacket, out: &mut Vec<OscMessage>) {
    match packet {
        OscPacket::Message(message) => out.push(message),
        OscPacket::Bundle(bundle) => bundle.content.into_iter().for_each(|packet| flatten(packet, out)),
    }
}

/// A preset recall a message asks for.
#[derive(Debug, PartialEq)]
struct PresetRecall {
    /// None finds the preset by name in Project, then Library, then Bundled.
    scope: Option<String>,
    name: String,
    /// None recalls a node preset on the first node of its module.
    instance: Option<String>,
    /// A morph's time; 0 recalls at once.
    seconds: f64,
}

impl PresetRecall {
    /// The host's preset action this recall is, and its arguments.
    fn action(&self) -> (&'static str, serde_json::Value) {
        let mut args = serde_json::Map::new();
        if let Some(scope) = &self.scope {
            args.insert("scope".into(), scope.as_str().into());
        }
        args.insert("name".into(), self.name.as_str().into());
        if let Some(instance) = &self.instance {
            args.insert("instance_id".into(), instance.as_str().into());
        }
        if self.seconds > 0.0 {
            args.insert("seconds".into(), self.seconds.into());
            return (PRESET_MORPH, args.into());
        }
        (PRESET_RECALL, args.into())
    }
}

/// Whether an argument recalls a preset: a number of 0.5 or more, a true bool, or a
/// string that reads so or is not a number and not empty. No argument, a
/// button's release, recalls nothing.
fn triggers(argument: Option<&OscType>) -> bool {
    match argument {
        Some(OscType::Int(value)) => *value >= 1,
        Some(OscType::Long(value)) => *value >= 1,
        Some(OscType::Float(value)) => *value >= 0.5,
        Some(OscType::Double(value)) => *value >= 0.5,
        Some(OscType::Bool(value)) => *value,
        Some(OscType::String(text)) => text.trim().parse::<f64>().map_or(!text.is_empty(), |value| value >= 0.5),
        _ => false,
    }
}

/// A mapping's target as a preset's scope and name, when it is a preset's
/// path.
fn preset_target(target: &str) -> Option<(&str, &str)> {
    let (scope, name) = target.strip_prefix(PRESETS_ROOT)?.split_once('/')?;
    (PRESET_SCOPES.contains(&scope) && !name.is_empty() && !name.contains('/')).then_some((scope, name))
}

/// The two preset addresses: what a
/// message asks at one, a recall or none (a trigger below 0.5), or why it
/// cannot; none when its address is neither.
fn preset_address(address: &str, args: &[OscType]) -> Option<Result<Option<PresetRecall>, String>> {
    if address == PRESET_RECALL_ADDRESS {
        // "<name>" or "<name> <instance>", split at the first space, or the
        // two as two strings.
        let text = |index: usize| match args.get(index) {
            Some(OscType::String(text)) => Some(text.trim()),
            _ => None,
        };
        let Some(first) = text(0).filter(|text| !text.is_empty()) else {
            return Some(Err(format!("{PRESET_RECALL_ADDRESS} takes a preset's name as a string")));
        };
        let (name, instance) = match text(1) {
            Some(instance) => (first, instance),
            None => first.split_once(' ').map_or((first, ""), |(name, instance)| (name, instance.trim())),
        };
        let instance = (!instance.is_empty()).then(|| instance.to_string());
        return Some(Ok(Some(PresetRecall { scope: None, name: name.to_string(), instance, seconds: 0.0 })));
    }
    let name = address.strip_prefix(PRESETS_ROOT)?.strip_suffix(TRIGGER_SUFFIX)?;
    if name.is_empty() {
        return None;
    }
    Some(Ok(triggers(args.first()).then(|| PresetRecall {
        scope: None,
        name: name.to_string(),
        instance: None,
        seconds: 0.0,
    })))
}

/// The node's invoke of a recall: counted, and a refusal kept with its
/// reason until a recall lands.
fn recall(state: &mut State, asked: Result<PresetRecall, String>) {
    let answer = match asked {
        Ok(_) if state.recalls_now >= RECALL_LIMIT => {
            Err(format!("more than {RECALL_LIMIT} preset recalls in one evaluation"))
        }
        Ok(recall) => {
            state.recalls_now += 1;
            let (path, args) = recall.action();
            state_invoke::invoke(path, &args.to_string()).map_err(|why| format!("preset {}: {why}", recall.name))
        }
        Err(why) => Err(why),
    };
    match answer {
        Ok(_) => {
            state.presets_recalled = state.presets_recalled.saturating_add(1);
            state.preset_refusal.clear();
        }
        Err(why) => {
            state.presets_refused = state.presets_refused.saturating_add(1);
            state.preset_refusal = why;
        }
    }
}

/// Whether an incoming address pattern names a mapping's address (OSC 1.0
/// dispatch: the message carries the pattern, the receiver the address).
fn names(pattern: &str, matcher: Option<&Matcher>, mapping: &Mapping) -> bool {
    pattern == mapping.address || matcher.is_some_and(|matcher| matcher.match_address(&mapping.osc))
}

#[derive(Clone, Debug, PartialEq)]
enum Status {
    Text(String),
    Integer(i64),
}

#[derive(Clone, PartialEq)]
struct Endpoint {
    address: String,
    port: u16,
}

impl Endpoint {
    fn label(&self) -> String {
        format!("{}:{}", self.address, self.port)
    }
}

struct Socket {
    handle: u32,
    endpoint: Endpoint,
}

/// What a node keeps between evaluations. Sockets belong to one WASM
/// instance, so a new instance binds afresh.
struct Runtime {
    socket: Option<Socket>,
    /// An endpoint the host refused, the record's word and why; a refused
    /// permission is not asked again until the endpoint changes, an address
    /// another program holds or a socket the system could not open is asked
    /// again after [`RETRY_NS`].
    refused: Option<(Endpoint, &'static str, String, Option<u64>)>,
    mappings_text: Option<String>,
    mappings: Result<Mappings, String>,
    written: BTreeMap<String, Status>,
}

impl Default for Runtime {
    fn default() -> Self {
        Self { socket: None, refused: None, mappings_text: None, mappings: Ok(Mappings::default()), written: BTreeMap::new() }
    }
}

impl Runtime {
    fn status(&mut self, leaf: &str, status: Status) {
        if self.written.get(leaf) == Some(&status) {
            return;
        }
        let value = match &status {
            Status::Text(text) => Value::Text(text.clone()),
            Status::Integer(number) => Value::Integer(*number),
        };
        if state_access::set(&format!("status/{leaf}"), &value).is_ok() {
            self.written.insert(leaf.to_string(), status);
        }
    }

    fn close(&mut self) {
        if let Some(socket) = self.socket.take() {
            let _ = udp::close(socket.handle);
        }
    }

    /// The socket on `endpoint`, opened when it is not yet, or why not: the
    /// word its card shows and the reason.
    fn listen(&mut self, endpoint: &Endpoint, now: u64) -> Result<u32, (&'static str, String)> {
        if self.socket.as_ref().is_some_and(|socket| &socket.endpoint != endpoint) {
            self.close();
        }
        if let Some(socket) = &self.socket {
            return Ok(socket.handle);
        }
        if let Some((refused, word, why, retry)) = &self.refused {
            if refused == endpoint && retry.is_none_or(|at| now < at) {
                return Err((*word, why.clone()));
            }
        }
        self.refused = None;
        if endpoint.address.parse::<IpAddr>().is_err() {
            return Err(("unavailable", format!("{:?} is not an IP address", endpoint.address)));
        }
        let options = udp::BindOptions {
            local: udp::Endpoint { address: endpoint.address.clone(), port: endpoint.port },
            reuse_address: false,
            broadcast: false,
            multicast_interface: String::new(),
            multicast_ttl: 1,
            multicast_loopback: false,
        };
        match udp::bind(&options) {
            Ok(handle) => {
                self.socket = Some(Socket { handle, endpoint: endpoint.clone() });
                Ok(handle)
            }
            Err(error) => {
                // A refused permission stands until the endpoint changes; an
                // address another program holds (the host's recoverable
                // udp-address-in-use) and the system's own failure are asked
                // again.
                let (word, why, retry) = match error.code.as_str() {
                    "udp-address-in-use" => (
                        "blocked",
                        format!("cannot listen on {}: another node or program holds it", endpoint.label()),
                        Some(now + RETRY_NS),
                    ),
                    "udp-io" => (
                        "unavailable",
                        format!("cannot listen on {}: {}", endpoint.label(), error.message),
                        Some(now + RETRY_NS),
                    ),
                    _ => (
                        "blocked",
                        format!("not permitted to listen on {}; the installed approval does not name it", endpoint.label()),
                        None,
                    ),
                };
                self.refused = Some((endpoint.clone(), word, why.clone(), retry));
                Err((word, why))
            }
        }
    }

    fn evaluate(&mut self, state: &mut State) {
        let now = ports::clock().map(|clock| clock.monotonic_ns).unwrap_or(0);
        let mut notes = Vec::new();
        state.recalls_now = 0;
        let text = params::get_text("mappings").unwrap_or_default();
        if self.mappings_text.as_deref() != Some(text.as_str()) {
            self.mappings = parse_mappings(&text);
            self.mappings_text = Some(text);
            let notes = self.mappings.as_ref().map(|read| read.notes.clone()).unwrap_or_default();
            // Nothing is written for a list that never had one left out.
            if !notes.is_empty() || self.written.contains_key(LEFT_OUT) {
                self.status(LEFT_OUT, Status::Text(serde_json::Value::Object(notes).to_string()));
            }
        }
        match &self.mappings {
            Ok(read) => notes.extend(read.left_out.iter().cloned()),
            Err(error) => notes.push(error.clone()),
        }
        let address = params::get_text("address")
            .ok()
            .map(|text| text.trim().to_string())
            .filter(|text| !text.is_empty())
            .unwrap_or_else(|| "0.0.0.0".into());
        let port = params::get_int("port").unwrap_or(9000).clamp(1, 65_535) as u16;
        let endpoint = Endpoint { address, port };

        let mut events = Vec::new();
        // What keeps it from listening, for its record.
        let mut stopped: Option<(&'static str, String)> = None;
        let listening = match self.listen(&endpoint, now) {
            Ok(handle) => match udp::recv(handle, RECV_LIMIT) {
                Ok(batch) => {
                    state.dropped = state.dropped.saturating_add(batch.dropped);
                    for datagram in batch.datagrams {
                        state.received = state.received.saturating_add(1);
                        // A datagram is one OSC packet: bytes left over
                        // after it are malformed too.
                        let packet = match rosc::decoder::decode_udp(&datagram.bytes) {
                            Ok(([], packet)) => packet,
                            _ => {
                                state.malformed = state.malformed.saturating_add(1);
                                continue;
                            }
                        };
                        let mut messages = Vec::new();
                        flatten(packet, &mut messages);
                        for message in messages {
                            self.take(state, &message, datagram.timestamp_ns, &mut events);
                        }
                    }
                    true
                }
                Err(error) => {
                    let why = format!("cannot receive: {}", error.message);
                    notes.push(why.clone());
                    stopped = Some(("unavailable", why));
                    false
                }
            },
            Err((word, why)) => {
                notes.push(why.clone());
                stopped = Some((word, why));
                false
            }
        };
        if events.len() > EVENT_LIMIT {
            state.events_dropped = state.events_dropped.saturating_add((events.len() - EVENT_LIMIT) as u64);
            events.truncate(EVENT_LIMIT);
        }
        if !events.is_empty() && ports::event_write("events", &events).is_err() {
            state.events_dropped = state.events_dropped.saturating_add(events.len() as u64);
        }
        if !state.preset_refusal.is_empty() {
            notes.push(state.preset_refusal.clone());
        }

        let mut message = if listening {
            format!("Listening on {}", endpoint.label())
        } else {
            String::from("Not listening")
        };
        if let Ok(mappings) = &self.mappings {
            message.push_str(&match mappings.work.len() {
                0 => String::from(", no mappings"),
                1 => String::from(", 1 mapping"),
                count => format!(", {count} mappings"),
            });
        }
        for note in &notes {
            message.push_str("; ");
            message.push_str(note);
        }
        let count = |value: u64| Status::Integer(value.min(i64::MAX as u64) as i64);
        self.status("message", Status::Text(message));
        self.status("listening", Status::Text(if listening { endpoint.label() } else { String::new() }));
        // The record its card and the Inspector read.
        let (word, detail) = stopped.unwrap_or_else(|| ("live", format!("listening on {}", endpoint.label())));
        self.status("state", Status::Text(word.into()));
        self.status("state_detail", Status::Text(detail));
        self.status("received", count(state.received));
        self.status("dropped", count(state.dropped));
        self.status("malformed", count(state.malformed));
        self.status("messages", count(state.messages));
        self.status("written", count(state.written));
        self.status("refused", count(state.refused));
        self.status("unmapped", count(state.unmapped));
        self.status("presets_recalled", count(state.presets_recalled));
        self.status("presets_refused", count(state.presets_refused));
        self.status("events_dropped", count(state.events_dropped));
        self.status("last_address", Status::Text(state.last_address.clone()));
        self.status("last_arrival_ns", count(state.last_arrival_ns));
    }

    /// One message: its Event, a write or a preset's recall for each mapping
    /// that takes it, else the answer of the two preset addresses.
    fn take(&mut self, state: &mut State, message: &OscMessage, arrival_ns: u64, events: &mut Vec<ports::EventRecord>) {
        state.messages = state.messages.saturating_add(1);
        state.last_address.clone_from(&message.addr);
        state.last_arrival_ns = arrival_ns;
        let lanes: Vec<f32> = (0..4).map(|i| message.args.get(i).map_or(0.0, lane)).collect();
        events.push(ports::EventRecord {
            source_id: 0,
            sequence: state.sequence,
            timestamp_ns: arrival_ns,
            intra_frame_offset: 0.0,
            event_type: OSC_MESSAGE_EVENT,
            payload_len: message.args.len().min(4) as u16,
            payload: (lanes[0], lanes[1], lanes[2], lanes[3]),
        });
        state.sequence = state.sequence.wrapping_add(1);
        let mappings = self.mappings.as_ref().map(|read| read.work.as_slice()).unwrap_or_default();
        let pattern = message.addr.as_str();
        let matcher = if pattern.contains(['?', '*', '[', ']', '{', '}']) { Matcher::new(pattern).ok() } else { None };
        let mut taken = false;
        for mapping in mappings.iter().filter(|mapping| names(pattern, matcher.as_ref(), mapping)) {
            taken = true;
            if let Some((scope, name)) = preset_target(&mapping.target) {
                if triggers(message.args.get(mapping.argument)) {
                    let instance = (!mapping.instance.is_empty()).then(|| mapping.instance.clone());
                    let asked = PresetRecall {
                        scope: Some(scope.to_string()),
                        name: name.to_string(),
                        instance,
                        seconds: mapping.morph,
                    };
                    recall(state, Ok(asked));
                }
                continue;
            }
            let value = message.args.get(mapping.argument).and_then(json_of);
            let written = value.is_some_and(|value| {
                ports::parameter_write(&mapping.target, &value, ports::ControlSource::Osc).is_ok()
            });
            if written {
                state.written = state.written.saturating_add(1);
            } else {
                state.refused = state.refused.saturating_add(1);
            }
        }
        // The two preset addresses answer what no mapping took.
        if !taken {
            match preset_address(pattern, &message.args) {
                Some(Ok(Some(asked))) => recall(state, Ok(asked)),
                Some(Ok(None)) => {}
                Some(Err(why)) => recall(state, Err(why)),
                None => state.unmapped = state.unmapped.saturating_add(1),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(value: &str) -> OscType {
        OscType::String(value.into())
    }

    fn asked(name: &str, instance: Option<&str>) -> PresetRecall {
        PresetRecall { scope: None, name: name.into(), instance: instance.map(str::to_string), seconds: 0.0 }
    }

    /// `/sentinel/presets/recall`: the name and its node in one
    /// string split at the first space, or in two strings.
    #[test]
    fn the_recall_address_reads_a_name_and_an_instance() {
        let read = |args: Vec<OscType>| preset_address(PRESET_RECALL_ADDRESS, &args).unwrap();
        assert_eq!(read(vec![text("proof-calm")]), Ok(Some(asked("proof-calm", None))));
        assert_eq!(read(vec![text("proof-calm  look_b")]), Ok(Some(asked("proof-calm", Some("look_b")))));
        assert_eq!(read(vec![text("Proof Calm"), text("look_a")]), Ok(Some(asked("Proof Calm", Some("look_a")))));
        assert!(read(vec![]).is_err());
        assert!(read(vec![OscType::Float(1.0)]).is_err());
        assert!(read(vec![text("  ")]).is_err());
    }

    /// `/sentinel/presets/<name>/recall` recalls when its argument reads 0.5
    /// or more, as a button's press; its release and no argument recall
    /// nothing; another address is none of these.
    #[test]
    fn the_trigger_address_recalls_on_a_press_alone() {
        let read = |address: &str, args: Vec<OscType>| preset_address(address, &args);
        let address = "/sentinel/presets/proof-calm/recall";
        for press in [OscType::Float(1.0), OscType::Float(0.5), OscType::Int(1), OscType::Bool(true), text("go"), text("0.7")] {
            assert_eq!(read(address, vec![press.clone()]), Some(Ok(Some(asked("proof-calm", None)))), "{press:?}");
        }
        for release in [OscType::Float(0.0), OscType::Float(0.49), OscType::Int(0), OscType::Bool(false), text(""), text("0.2")]
        {
            assert_eq!(read(address, vec![release.clone()]), Some(Ok(None)), "{release:?}");
        }
        assert_eq!(read(address, vec![]), Some(Ok(None)));
        for other in ["/sentinel/presets//recall", "/sentinel/presets/proof-calm", "/show/proof-calm/recall"] {
            assert_eq!(read(other, vec![OscType::Float(1.0)]), None, "{other}");
        }
    }

    /// A record that can't be a mapping is left out with its reason and the
    /// rest work; one without a target waits; a text that is no list says so.
    #[test]
    fn a_record_that_cannot_be_a_mapping_is_left_out_alone() {
        let read = parse_mappings(
            r#"[{"id": 1, "address": "/a", "target": "/x"}, {"id": 2, "address": "fader", "target": "/x"},
                {"id": "3", "address": "/a b", "target": "/x"}, {"id": 4, "address": "/c", "target": "/x", "argument": 16},
                {"id": 5, "address": "/d", "target": "/x", "morph": 601}, {"id": 6, "address": "/e", "target": "/x", "morph": -1},
                {"id": 7, "address": "/f", "target": " "}, {"id": 8, "address": "/g", "target": "/x"}]"#,
        )
        .unwrap();
        assert_eq!(read.work.iter().map(|one| one.address.as_str()).collect::<Vec<_>>(), ["/a", "/g"]);
        assert_eq!(read.notes.keys().collect::<Vec<_>>(), ["2", "3", "4", "5", "6"]);
        assert_eq!(read.notes["2"], "an OSC address begins with /");
        assert_eq!(read.left_out.len(), 5);
        assert_eq!(read.left_out[0], "\"fader\" is left out: an OSC address begins with /");
        assert!(parse_mappings("[{").is_err());
        assert!(parse_mappings("").unwrap().work.is_empty());
    }

    /// A mapping's preset target names a scope and a name; its morph is 0
    /// to 600 seconds; the host's action is a recall at 0 s, else a morph.
    #[test]
    fn a_mapping_targets_a_preset_by_its_path() {
        assert_eq!(preset_target("/sentinel/presets/project/proof-calm"), Some(("project", "proof-calm")));
        assert_eq!(preset_target("/sentinel/presets/bundled/factory-wide"), Some(("bundled", "factory-wide")));
        for other in ["/sentinel/presets/actions/recall", "/sentinel/presets/project/", "/sentinel/modules/a/params/size"] {
            assert_eq!(preset_target(other), None, "{other}");
        }
        let mappings = parse_mappings(
            r#"[{"id": 1, "address": "/show/calm", "target": "/sentinel/presets/project/proof-calm", "instance": " look_b ", "morph": 1.5}]"#,
        )
        .unwrap()
        .work;
        assert_eq!((mappings[0].instance.as_str(), mappings[0].morph), ("look_b", 1.5));
        let morph = PresetRecall { scope: Some("project".into()), seconds: 1.5, ..asked("proof-calm", Some("look_b")) };
        assert_eq!(
            morph.action(),
            (
                PRESET_MORPH,
                serde_json::json!({"scope": "project", "name": "proof-calm", "instance_id": "look_b", "seconds": 1.5})
            )
        );
        assert_eq!(asked("proof-calm", None).action(), (PRESET_RECALL, serde_json::json!({"name": "proof-calm"})));
    }
}

thread_local! {
    static RUNTIME: RefCell<Runtime> = RefCell::new(Runtime::default());
}

struct Component;

impl Guest for Component {
    fn init() {}

    fn process(bytes: Vec<u8>) -> Vec<u8> {
        let mut state: State = serde_json::from_slice(&bytes).unwrap_or_default();
        RUNTIME.with(|runtime| runtime.borrow_mut().evaluate(&mut state));
        serde_json::to_vec(&state).expect("the counters are JSON")
    }

    fn on_event(_name: String, _payload: Vec<u8>) {}
}

bindings::export!(Component with_types_in bindings);
