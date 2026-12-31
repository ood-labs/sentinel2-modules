//! OSC Out on the public API: a list of messages,
//! each with an OSC address, a type and a value, sent as OSC 1.0 to one IP
//! address and UDP port through the host's `net.udp`.
//!
//! The list is structural: `prepare` declares the input `message_<id>` for
//! each of the first 64 messages a cable can feed, so an input stays its
//! message's when the list's order or an address changes. A message's value
//! is its cable's, else the Value typed beside it.
//!
//! On Change sends the values that changed, together, at most `rate` times a
//! second ([`pace`]). Always gives them to the host's timed sender, whose
//! thread keeps the rate while evaluations come late; the host stops it while
//! the node is held or bypassed. A trigger and an event leave in the
//! evaluation that reads them. An edit of the list prepares the node anew, so
//! every value leaves once more after it; a trigger doesn't.
//!
//! What is wrong with one message stands beside it in the list
//! (`status/records/messages`) and holds up no other. `status/state` and
//! `status/state_detail` are the record its card and the Inspector read:
//! `live`, `idle` while it is off or its list empty, `blocked` and
//! `unavailable` with the reason. Then `status/message`, `status/sent`
//! (messages), `status/packets`, `status/refused` and
//! `status/events_dropped`.

#[allow(warnings)]
mod bindings;
mod message;
mod pace;

use bindings::sentinel::{
    host0_4_0::{control_ports as ports, udp},
    host0_5_0::state_access,
    host0_9_0::control_values,
    state::{params, types::Value},
};
use message::{Kind, Message};
use pace::{Pace, Ready};
use rosc::{OscMessage, OscType};
use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    net::IpAddr,
};

/// The most events one evaluation reads.
const EVENT_LIMIT: u32 = 1_024;
/// How long a socket the system could not open waits before it is asked for
/// again.
const RETRY_NS: u64 = 1_000_000_000;

const PARAMS: &[(&str, &str, &str)] = &[
    ("address", "text", "\"127.0.0.1\""),
    ("port", "int", "9010"),
    ("enabled", "bool", "true"),
    ("send", "enum", "\"on_change\""),
    ("rate", "float", "30.0"),
    ("bundle", "bool", "true"),
    ("messages", "text", "\"[]\""),
    ("events_address", "text", "\"\""),
];

/// Why it can't send: the record's word and the reason.
type Stopped = (&'static str, String);

struct Socket {
    handle: u32,
    /// The host's timed sender on it, once Always asked for one.
    schedule: Option<u32>,
    to: (IpAddr, u16),
}

#[derive(Default)]
struct Runtime {
    text: Option<String>,
    messages: Vec<Message>,
    /// The messages with an input, by their numbers.
    inputs: BTreeSet<u32>,
    unread: Option<String>,
    socket: Option<Socket>,
    /// The destination no socket could be had for, why, and when to ask
    /// again.
    refused: Option<((IpAddr, u16), Stopped, u64)>,
    pace: Pace,
    /// The datagrams the timed sender holds, and their period.
    plan: Option<(Vec<Vec<u8>>, u64)>,
    /// What the timed sender had sent as it was last asked, by its keys.
    planned_sent: BTreeMap<String, u64>,
    send_all: bool,
    sent: u64,
    packets: u64,
    refusals: u64,
    events_dropped: u64,
    written: BTreeMap<&'static str, Value>,
}

thread_local! { static RUNTIME: RefCell<Runtime> = RefCell::new(Runtime::default()); }

struct Component;

impl bindings::exports::sentinel::runtime::prepare::Guest for Component {
    fn prepare(
        ctx: bindings::sentinel::runtime::types::PrepareContext,
    ) -> Result<bindings::sentinel::runtime::types::ExecutionPlan, Vec<bindings::sentinel::graphics::types::Diagnostic>> {
        use bindings::sentinel::{graphics::types as gpu, runtime::types as plan};
        let messages = params::get_text("messages").and_then(|text| message::parse(&text)).map_err(|message| {
            vec![gpu::Diagnostic {
                stage: "prepare".into(),
                code: "osc-messages-invalid".into(),
                message,
                source: None,
                binding: Some("messages".into()),
                revision: ctx.revision.clone(),
                scope: gpu::DiagnosticScope::Candidate,
                tick: None,
            }]
        })?;
        let input = |name: String, kind: &str| plan::PortDecl {
            name,
            direction: plan::PortDirection::Input,
            value_type: kind.into(),
            required: false,
            extent: None,
            format: None,
        };
        let mut declared = vec![input("events".into(), "event")];
        declared.extend(message::with_inputs(&messages).into_iter().map(|id| input(message::port(id), "signal")));
        Ok(plan::ExecutionPlan {
            parameters: PARAMS
                .iter()
                .map(|(name, kind, default)| plan::ParameterLayout {
                    name: (*name).into(),
                    value_type: (*kind).into(),
                    offset: 0,
                    size: 0,
                    alignment: 1,
                    default_json: (*default).into(),
                })
                .collect(),
            ports: declared,
            shaders: vec![],
            resources: vec![],
            source_map: vec![],
        })
    }
}

impl bindings::exports::sentinel::lifecycle::lifecycle::Guest for Component {
    fn init() {}

    fn process(state: Vec<u8>) -> Vec<u8> {
        RUNTIME.with(|runtime| runtime.borrow_mut().evaluate());
        state
    }

    fn on_event(name: String, _payload: Vec<u8>) {
        if name == "action:send_all" {
            RUNTIME.with(|runtime| runtime.borrow_mut().send_all = true);
        }
    }
}

bindings::export!(Component with_types_in bindings);

/// The record's word for a host answer that stops a send: a permission or an
/// address another program holds refuses it, anything else isn't to be had.
fn stopped(code: &str, message: String) -> Stopped {
    (if matches!(code, "udp-io" | "invalid-value") { "unavailable" } else { "blocked" }, message)
}

impl Runtime {
    fn status(&mut self, leaf: &'static str, value: Value) {
        let same = match (self.written.get(leaf), &value) {
            (Some(Value::Text(was)), Value::Text(now)) => was == now,
            (Some(Value::Integer(was)), Value::Integer(now)) => was == now,
            _ => false,
        };
        if !same && state_access::set(&format!("status/{leaf}"), &value).is_ok() {
            self.written.insert(leaf, value);
        }
    }

    fn close(&mut self) {
        if let Some(socket) = self.socket.take() {
            // The socket's timed sender ends with it.
            let _ = udp::close(socket.handle);
        }
        self.plan = None;
        self.planned_sent.clear();
    }

    /// A socket for `to`, on this computer's own address where that is all it
    /// reaches, so no firewall asks about it.
    fn open(&mut self, to: (IpAddr, u16), now: u64) -> Result<u32, Stopped> {
        if self.socket.as_ref().is_some_and(|socket| socket.to != to) {
            self.close();
            // Another receiver has heard nothing yet.
            self.pace.again();
        }
        if let Some(socket) = &self.socket {
            return Ok(socket.handle);
        }
        if let Some((_, why, _)) = self.refused.as_ref().filter(|(of, _, until)| *of == to && now < *until) {
            return Err(why.clone());
        }
        let local = match (to.0, to.0.is_loopback()) {
            (IpAddr::V4(_), true) => "127.0.0.1",
            (IpAddr::V4(_), false) => "0.0.0.0",
            (IpAddr::V6(_), true) => "::1",
            (IpAddr::V6(_), false) => "::",
        };
        let options = udp::BindOptions {
            local: udp::Endpoint { address: local.into(), port: 0 },
            reuse_address: false,
            broadcast: false,
            multicast_interface: String::new(),
            multicast_ttl: 1,
            multicast_loopback: false,
        };
        match udp::bind(&options) {
            Ok(handle) => {
                self.refused = None;
                self.socket = Some(Socket { handle, schedule: None, to });
                Ok(handle)
            }
            Err(error) => {
                let why = stopped(&error.code, format!("cannot open a UDP socket: {}", error.message));
                self.refused = Some((to, why.clone(), now.saturating_add(RETRY_NS)));
                Err(why)
            }
        }
    }

    /// `messages` sent now; the first refusal ends it.
    fn send(&mut self, handle: u32, to: (IpAddr, u16), messages: Vec<OscMessage>, bundle: bool) -> Result<(), Stopped> {
        let count = messages.len() as u64;
        let (datagrams, left_out) = message::datagrams(messages, bundle);
        let destination = udp::Endpoint { address: to.0.to_string(), port: to.1 };
        for bytes in datagrams {
            if let Err(error) = udp::send(handle, &destination, &bytes) {
                self.refusals += 1;
                return Err(stopped(&error.code, format!("cannot send to {}:{}: {}", to.0, to.1, error.message)));
            }
            self.packets += 1;
        }
        self.sent += count - left_out.len() as u64;
        Ok(())
    }

    /// Gives the timed sender `ready` at `period_ns`, or takes back what it
    /// holds with none, and counts what it sent.
    fn hand_over(&mut self, to: (IpAddr, u16), ready: Option<(&[Ready], bool)>, period_ns: u64) -> Result<(), Stopped> {
        let Some(socket) = &mut self.socket else { return Ok(()) };
        let plan = ready.map(|(ready, bundle)| {
            let messages = ready.iter().map(|one| OscMessage { addr: one.address.clone(), args: one.args.clone() }).collect();
            (message::datagrams(messages, bundle).0, period_ns)
        });
        if plan.is_none() && self.plan.is_none() {
            return Ok(());
        }
        let failed = |code: &str, message: String| stopped(code, format!("cannot send to {}:{}: {message}", to.0, to.1));
        let schedule = match socket.schedule {
            Some(schedule) => schedule,
            None => *socket.schedule.insert(udp::schedule_open(socket.handle).map_err(|error| failed(&error.code, error.message))?),
        };
        // A destination closed since (a laser answered there) is this
        // question's answer, and the plan is given again to hear why.
        match udp::schedule_state(schedule) {
            Ok(stats) => {
                for stat in stats {
                    let before = self.planned_sent.insert(stat.key, stat.sent).unwrap_or(0);
                    self.packets += stat.sent.saturating_sub(before);
                }
            }
            Err(_) => self.plan = None,
        }
        if self.plan == plan && plan.is_some() {
            return Ok(());
        }
        let destination = udp::Endpoint { address: to.0.to_string(), port: to.1 };
        let packets: Vec<udp::ScheduledDatagram> = plan
            .iter()
            .flat_map(|(datagrams, period_ns)| datagrams.iter().map(move |bytes| (bytes, *period_ns)))
            .enumerate()
            .map(|(at, (bytes, period_ns))| udp::ScheduledDatagram {
                key: at.to_string(),
                destination: destination.clone(),
                bytes: bytes.clone(),
                period_ns,
                first_deadline_ns: 0,
                sequence: None,
            })
            .collect();
        udp::schedule_replace(schedule, &packets).map_err(|error| failed(&error.code, error.message))?;
        self.plan = plan;
        Ok(())
    }

    /// The events that reached it, as messages to `address`; read and let go
    /// while none is typed.
    fn events(&mut self, address: Option<&str>) -> Vec<OscMessage> {
        let Ok(batch) = ports::event_read("events", EVENT_LIMIT) else { return Vec::new() };
        let Some(address) = address else { return Vec::new() };
        batch
            .records
            .iter()
            .map(|event| {
                let lanes = [event.payload.0, event.payload.1, event.payload.2, event.payload.3];
                let args = lanes.iter().take(usize::from(event.payload_len)).map(|value| OscType::Float(*value)).collect();
                OscMessage { addr: address.to_string(), args }
            })
            .collect()
    }

    /// Every message that can be sent now, the triggers that rose, and what is
    /// wrong with each that can't.
    fn read(&mut self) -> (Vec<Ready>, Vec<OscMessage>, BTreeMap<u32, String>) {
        let (mut ready, mut pressed, mut faults) = (Vec::new(), Vec::new(), BTreeMap::new());
        for message in &self.messages {
            let cable = self.inputs.contains(&message.id).then(|| control_values::read(&message::port(message.id)));
            // Only what comes by a cable presses a trigger, never an edit of
            // the list. One that is off is still read, so switching it on with
            // its value high presses nothing.
            let trigger = message.kind == Kind::Trigger;
            let values = match cable {
                Some(Ok(Some(value))) => Ok(value.components),
                _ if trigger => {
                    self.pace.loose(message.id);
                    Ok(Vec::new())
                }
                _ => message::typed(message),
            };
            let result = values.and_then(|values| {
                let rose = trigger && values.first().is_some_and(|value| self.pace.rises(message.id, *value));
                match message::address_fault(&message.address) {
                    Some(fault) => Err(fault),
                    None => message::arguments(message, &values).map(|args| (rose, args)),
                }
            });
            match result {
                Ok((rose, args)) if message.on => {
                    let address = message.address.clone();
                    if !trigger {
                        ready.push(Ready { id: message.id, address, args });
                    } else if rose {
                        pressed.push(OscMessage { addr: address, args });
                    }
                }
                Ok(_) => {}
                Err(fault) => {
                    faults.insert(message.id, fault);
                }
            }
            if message.kind != Kind::Text && !self.inputs.contains(&message.id) {
                let limit = message::MAX_INPUTS;
                let rest = if trigger { "nothing presses it" } else { "it sends its Value" };
                let note = format!("no input for a cable: a node has {limit} at most, so {rest}");
                faults.entry(message.id).or_insert(note);
            }
        }
        (ready, pressed, faults)
    }

    fn evaluate(&mut self) {
        let now = ports::clock().map(|clock| clock.monotonic_ns).unwrap_or(0);
        let text = params::get_text("messages").unwrap_or_default();
        if self.text.as_ref() != Some(&text) {
            match message::parse(&text) {
                Ok(messages) => {
                    self.inputs = message::with_inputs(&messages).into_iter().collect();
                    self.pace.keep(&messages.iter().map(|message| message.id).collect());
                    self.messages = messages;
                    self.unread = None;
                }
                // The list that ran goes on, as its inputs do.
                Err(why) => self.unread = Some(why),
            }
            self.text = Some(text);
        }
        let enabled = params::get_bool("enabled").unwrap_or(true);
        let always = params::get_text("send").is_ok_and(|send| send == "always");
        let bundle = params::get_bool("bundle").unwrap_or(true);
        let rate = params::get_float("rate").ok().filter(|rate| rate.is_finite()).unwrap_or(30.0).clamp(1.0, 200.0);
        let period_ns = (1e9 / rate) as u64;
        let events_address = params::get_text("events_address").unwrap_or_default();
        let events_address = events_address.trim();
        let events_fault = (!events_address.is_empty()).then(|| message::address_fault(events_address)).flatten();

        let (ready, mut now_or_never, faults) = self.read();
        // One switched off is sent afresh when it is on again.
        self.pace.sendable(&ready);
        let hears = enabled && !events_address.is_empty() && events_fault.is_none();
        now_or_never.extend(self.events(hears.then_some(events_address)));
        if std::mem::take(&mut self.send_all) || !enabled {
            self.pace.again();
        }

        let address = params::get_text("address").unwrap_or_default();
        let port = params::get_int("port").unwrap_or(9010).clamp(1, 65_535) as u16;
        let to = address.trim().parse::<IpAddr>().map(|ip| (ip, port));
        let result = match (&to, enabled) {
            (_, false) => {
                self.close();
                Err(("idle", "switched off".to_string()))
            }
            (Err(_), _) => {
                self.close();
                Err(("unavailable", format!("{:?} is not an IP address", address.trim())))
            }
            (Ok(to), true) => self.leave(*to, &ready, now_or_never, always, bundle, period_ns, now),
        };
        let empty = self.messages.is_empty() && events_address.is_empty();
        self.say(result, to.ok(), ready.len(), empty, faults, events_fault);
    }

    /// What is due leaves: the triggers and events at once, one by one in
    /// their order, then the values by the way Send names.
    #[allow(clippy::too_many_arguments)]
    fn leave(
        &mut self,
        to: (IpAddr, u16),
        ready: &[Ready],
        now_or_never: Vec<OscMessage>,
        always: bool,
        bundle: bool,
        period_ns: u64,
        now: u64,
    ) -> Result<(), Stopped> {
        let handle = self.open(to, now)?;
        if !now_or_never.is_empty() {
            let count = now_or_never.len() as u64;
            if let Err(why) = self.send(handle, to, now_or_never, bundle) {
                self.events_dropped += count;
                return Err(why);
            }
        }
        self.hand_over(to, always.then_some((ready, bundle)), period_ns)?;
        if always {
            return Ok(());
        }
        let due = self.pace.due(ready, now);
        if due.is_empty() {
            return Ok(());
        }
        let messages = due.iter().map(|one| OscMessage { addr: one.address.clone(), args: one.args.clone() }).collect();
        // A send that fails is tried again a period later, not at once.
        let sent = self.send(handle, to, messages, bundle);
        self.pace.left(if sent.is_ok() { due } else { Vec::new() }, now, period_ns);
        sent
    }

    fn say(
        &mut self,
        result: Result<(), Stopped>,
        to: Option<(IpAddr, u16)>,
        count: usize,
        empty: bool,
        faults: BTreeMap<u32, String>,
        events_fault: Option<String>,
    ) {
        let faulty = faults.values().filter(|fault| !fault.starts_with("no input")).count();
        let mut line = match (&result, to) {
            (Err((_, why)), _) => why.clone(),
            (Ok(()), Some((ip, port))) => {
                format!("{count} {} to {ip}:{port}", if count == 1 { "value" } else { "values" })
            }
            (Ok(()), None) => String::new(),
        };
        if faulty > 0 {
            line.push_str(&format!("; {faulty} {} can't be sent, each says why", if faulty == 1 { "message" } else { "messages" }));
        }
        for fault in self.unread.iter().chain(&events_fault) {
            line.push_str("; ");
            line.push_str(fault);
        }
        let (word, detail) = match result {
            Err(stopped) => stopped,
            Ok(()) if empty => ("idle", "no messages yet".into()),
            Ok(()) => ("live", line.clone()),
        };
        let notes: serde_json::Map<String, serde_json::Value> =
            faults.into_iter().map(|(id, fault)| (id.to_string(), fault.into())).collect();
        let count = |value: u64| Value::Integer(value.min(i64::MAX as u64) as i64);
        self.status("message", Value::Text(line));
        self.status("state", Value::Text(word.into()));
        self.status("state_detail", Value::Text(detail));
        self.status("records/messages", Value::Text(serde_json::Value::Object(notes).to_string()));
        self.status("sent", count(self.sent));
        self.status("packets", count(self.packets));
        self.status("refused", count(self.refusals));
        self.status("events_dropped", count(self.events_dropped));
    }
}
