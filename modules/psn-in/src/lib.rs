//! PSN In on the public API: performers' positions from
//! a tracking system, by PosiStageNet 2, through the host's `net.udp`
//! receive service.
//!
//! The node binds its port and joins its group on the interface Listen On
//! names. The host reads the socket on a thread of its own and keeps each
//! datagram, stamped as it arrived, in a bounded ring; each evaluation
//! drains it into the table (`sentinel_psn::receive`), which holds one
//! system's trackers, a row each. The rows are written into the `trackers`
//! buffer and published under a new generation when they changed.
//!
//! What this app itself sent is left out unless Hear This App is on: it is
//! known by the host's list of the app's UDP ports (`own`).

#[allow(warnings)]
mod bindings;
mod own;
mod plan;

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::net::Ipv4Addr;

use bindings::exports::sentinel::lifecycle::lifecycle::Guest;
use bindings::sentinel::buffers::buffers;
use bindings::sentinel::host0_13_0::network_interfaces::{self, NetworkInterface};
use bindings::sentinel::host0_4_0::{buffer_transfer, control_ports as ports, udp};
use bindings::sentinel::host0_5_0::state_access;
use bindings::sentinel::host0_6_0::parameter_options;
use bindings::sentinel::state::params;
use bindings::sentinel::state::types::Value;
use own::Own;
use sentinel_psn::receive::{Named, Table};
use sentinel_psn::record;

/// The most datagrams one read takes; the host bounds it to its own.
const RECV_LIMIT: u32 = 1024;
/// The reads one evaluation makes at most: the whole of the host's ring.
const RECV_READS: usize = 4;
const SECOND_NS: u64 = 1_000_000_000;
/// How long a group the system refused waits before it is asked for again.
const JOIN_RETRY_NS: u64 = 10 * SECOND_NS;
/// How often the rows go out while nothing comes, for their ages.
const AGES_NS: u64 = 100_000_000;
/// How long the card says this app's own packets are left out.
const OWN_SAID_NS: u64 = 2_500_000_000;
/// How often the list of trackers and the counts are written.
const LEAVES_NS: u64 = 250_000_000;
const ANY: &str = "any";
const FIRST: &str = "first";
const HERE: &str = "127.0.0.1";
/// The host's list of this app's UDP ports.
const PORTS_PATH: &str = "/sentinel/stats/udp/ports";

/// Why it does not listen: the record's word and the reason.
type Stopped = (&'static str, String);
type Options = Vec<(String, String)>;

/// This app's UDP ports, as the host lists them.
fn app_ports() -> Result<own::Listed, String> {
    match state_access::get(PORTS_PATH) {
        Ok(Some(state_access::StampedValue { value: Value::JsonEncoded(json), .. })) => own::listed(&json),
        Ok(_) => Err(String::from("the host has no list")),
        Err(error) => Err(error.message),
    }
}

/// Where it listens. A socket bound to an interface's address hears no group
/// on Linux and macOS, so it binds every address and joins its group on the
/// interface. The loopback is bound itself: nothing outside the machine
/// reaches it, and it joins no group.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Endpoint {
    local: String,
    port: u16,
    /// The group and the interface it is joined on; an empty interface is
    /// the system's choice.
    group: Option<(String, String)>,
}

impl Endpoint {
    fn new(address: &str, port: u16, group: &str) -> Result<Self, String> {
        if address == HERE {
            return Ok(Self { local: HERE.into(), port, group: None });
        }
        let on = if address == "0.0.0.0" { String::new() } else { address.to_string() };
        let group = match group {
            "" => None,
            group if group.parse::<Ipv4Addr>().is_ok_and(|ip| ip.is_multicast()) => Some((group.to_string(), on)),
            other => return Err(format!("Group {other} is no multicast address; PosiStageNet's own is {}", sentinel_psn::GROUP)),
        };
        Ok(Self { local: "0.0.0.0".into(), port, group })
    }
}

struct Socket {
    handle: u32,
    at: Endpoint,
    joined: bool,
    /// Why the group could not be joined, and when it is asked for again.
    refused: Option<(String, u64)>,
}

/// Who holds `port`, from the host's words `why`: a node of this app that
/// asked for other options is named there; anyone else is another program.
fn held(port: u16, why: &str) -> String {
    if why.contains("holds the port with other options") {
        return format!("UDP {port} is held in this project: {why}");
    }
    format!("UDP {port} is held by another program on this computer. Close it, or choose another port.")
}

fn text(name: &str) -> String {
    params::get_text(name).unwrap_or_default().trim().to_string()
}

fn trackers(count: usize) -> String {
    format!("{count} {}", if count == 1 { "tracker" } else { "trackers" })
}

struct Runtime {
    table: Table,
    socket: Option<Socket>,
    /// An endpoint the host refused, why, and when it is asked for again.
    refused: Option<(Endpoint, Stopped, Option<u64>)>,
    interfaces: Option<(u64, Result<Vec<NetworkInterface>, String>)>,
    options: BTreeMap<&'static str, Options>,
    own: Own,
    own_count: u64,
    /// When it last left out a packet of this app's own.
    own_at: Option<u64>,
    dropped: u64,
    generation: u64,
    /// When the rows were last given out.
    published: Option<u64>,
    leaves: Option<u64>,
    statuses: BTreeMap<&'static str, String>,
}

impl Runtime {
    fn new() -> Self {
        Self {
            table: Table::new(),
            socket: None,
            refused: None,
            interfaces: None,
            options: BTreeMap::new(),
            own: Own::default(),
            own_count: 0,
            own_at: None,
            dropped: 0,
            generation: 0,
            published: None,
            leaves: None,
            statuses: BTreeMap::new(),
        }
    }

    fn status(&mut self, leaf: &'static str, text: String) {
        if self.statuses.get(leaf) != Some(&text) && state_access::set(&format!("status/{leaf}"), &Value::Text(text.clone())).is_ok() {
            self.statuses.insert(leaf, text);
        }
    }

    fn count(&mut self, leaf: &'static str, value: u64) {
        let text = value.to_string();
        let number = Value::Integer(value.min(i64::MAX as u64) as i64);
        if self.statuses.get(leaf) != Some(&text) && state_access::set(&format!("status/{leaf}"), &number).is_ok() {
            self.statuses.insert(leaf, text);
        }
    }

    fn refresh_interfaces(&mut self, now: u64) {
        if self.interfaces.as_ref().is_some_and(|(at, _)| now.saturating_sub(*at) < SECOND_NS) {
            return;
        }
        let read = network_interfaces::local_interfaces().map_err(|error| error.message);
        self.interfaces = Some((now, read));
    }

    fn listed(&self) -> &[NetworkInterface] {
        match &self.interfaces {
            Some((_, Ok(list))) => list,
            _ => &[],
        }
    }

    /// The address Listen On names, or why there is none.
    fn address_of(&self, interface: &str) -> Result<String, Stopped> {
        if interface.is_empty() || interface == ANY {
            return Ok("0.0.0.0".into());
        }
        if interface == HERE {
            return Ok(HERE.into());
        }
        let stopped = |why: String| ("unavailable", why);
        if let Some((_, Err(error))) = &self.interfaces {
            return Err(stopped(format!("The machine's interfaces cannot be read ({error})")));
        }
        let list = self.listed();
        let holds = |candidate: &&NetworkInterface| candidate.ipv4.iter().any(|address| address.address == interface);
        let by_address = list.iter().find(holds);
        let Some(chosen) = list.iter().find(|candidate| candidate.name == interface).or(by_address) else {
            return Err(stopped(format!("Interface {interface} is not on the machine; it listens again when it returns")));
        };
        if !chosen.up {
            return Err(stopped(format!("Interface {interface} is down; it listens again when it is up")));
        }
        if chosen.name != interface {
            return Ok(interface.to_string());
        }
        let first = chosen.ipv4.first().map(|address| address.address.clone());
        first.ok_or_else(|| stopped(format!("Interface {interface} has no IPv4 address")))
    }

    fn publish_options(&mut self, parameter: &'static str, entries: Options) {
        if self.options.get(parameter) == Some(&entries) {
            return;
        }
        let wit: Vec<parameter_options::OptionEntry> = entries
            .iter()
            .map(|(value, label)| parameter_options::OptionEntry { value: value.clone(), label: label.clone() })
            .collect();
        if parameter_options::set_options(parameter, &wit).is_ok() {
            self.options.insert(parameter, entries);
        }
    }

    /// Listen On's options; one no longer on the machine stays among them.
    fn interface_options(&mut self, chosen: &str) {
        if !matches!(self.interfaces, Some((_, Ok(_)))) {
            return;
        }
        let mut entries = vec![(ANY.to_string(), "Any".to_string())];
        for candidate in self.listed().iter().filter(|candidate| !candidate.ipv4.is_empty()) {
            let addresses: Vec<&str> = candidate.ipv4.iter().map(|address| address.address.as_str()).collect();
            entries.push((candidate.name.clone(), format!("{} ({})", candidate.name, addresses.join(", "))));
        }
        if !chosen.is_empty() && !entries.iter().any(|(value, _)| value == chosen) {
            let label = if chosen == HERE { String::from("This computer alone (127.0.0.1)") } else { format!("{chosen} (not on the machine)") };
            entries.push((chosen.to_string(), label));
        }
        self.publish_options("interface_address", entries);
    }

    /// Source's options: the systems heard, and the one chosen.
    fn source_options(&mut self, chosen: &str) {
        let mut entries = vec![(FIRST.to_string(), "First heard".to_string())];
        for system in self.table.systems() {
            if !entries.iter().any(|(value, _)| value == system.value()) {
                entries.push((system.value().to_string(), system.label()));
            }
        }
        if !chosen.is_empty() && !entries.iter().any(|(value, _)| value == chosen) {
            entries.push((chosen.to_string(), format!("{chosen} (not heard)")));
        }
        self.publish_options("source", entries);
    }

    fn close(&mut self) {
        if let Some(socket) = self.socket.take() {
            let _ = udp::close(socket.handle);
        }
    }

    /// The socket at `wanted`, opened when it is not yet.
    fn listen(&mut self, wanted: &Endpoint, now: u64) -> Result<u32, Stopped> {
        if let Some(socket) = self.socket.as_ref().filter(|socket| socket.at == *wanted) {
            return Ok(socket.handle);
        }
        if self.socket.is_some() {
            self.close();
            self.table.clear();
        }
        if let Some((at, stopped, retry)) = &self.refused {
            if at == wanted && retry.is_none_or(|retry| now < retry) {
                return Err(stopped.clone());
            }
        }
        self.refused = None;
        // It hears a group, this machine's senders among them, and shares the
        // port with other programs that do: each gets a group's datagram.
        let options = udp::BindOptions {
            local: udp::Endpoint { address: wanted.local.clone(), port: wanted.port },
            reuse_address: true,
            broadcast: false,
            multicast_interface: String::new(),
            multicast_ttl: 1,
            multicast_loopback: true,
        };
        match udp::bind(&options) {
            Ok(handle) => {
                self.socket = Some(Socket { handle, at: wanted.clone(), joined: false, refused: None });
                Ok(handle)
            }
            Err(error) => {
                // Another holder and the system's own failure are asked
                // again; a refused permission stands until something changes.
                let place = format!("{}:{}", wanted.local, wanted.port);
                let (word, why, retry) = match error.code.as_str() {
                    "udp-address-in-use" => ("blocked", held(wanted.port, &error.message), Some(now + SECOND_NS)),
                    "udp-io" => ("unavailable", format!("Cannot listen on {place}: {}", error.message), Some(now + SECOND_NS)),
                    _ => ("blocked", format!("Not permitted to listen on {place}: {}", error.message), None),
                };
                self.refused = Some((wanted.clone(), (word, why.clone()), retry));
                Err((word, why))
            }
        }
    }

    fn join(&mut self, now: u64) {
        let Some(socket) = &mut self.socket else { return };
        let Some((group, on)) = &socket.at.group else { return };
        if socket.joined || socket.refused.as_ref().is_some_and(|(_, retry)| now < *retry) {
            return;
        }
        match udp::join_multicast(socket.handle, group, on) {
            Ok(()) => (socket.joined, socket.refused) = (true, None),
            Err(error) => socket.refused = Some((error.message, now + JOIN_RETRY_NS)),
        }
    }

    /// Drains the socket into the table.
    fn hear(&mut self, handle: u32, now: u64) -> Result<(), Stopped> {
        let hear_own = params::get_bool("hear_this_app").unwrap_or(false);
        let here: Vec<String> =
            self.listed().iter().flat_map(|interface| interface.ipv4.iter().map(|address| address.address.clone())).collect();
        for _ in 0..RECV_READS {
            let batch = udp::recv(handle, RECV_LIMIT).map_err(|error| ("unavailable", format!("Cannot receive: {}", error.message)))?;
            self.dropped = self.dropped.saturating_add(batch.dropped);
            let last = batch.datagrams.len() < RECV_LIMIT as usize;
            for datagram in batch.datagrams {
                let udp::Endpoint { address, port } = &datagram.peer;
                let of_here = address.starts_with("127.") || here.contains(address);
                if !hear_own && of_here && self.own.sent(address, *port, datagram.timestamp_ns, now, &app_ports) != Some(false) {
                    self.own_count += 1;
                    self.own_at = Some(now);
                    continue;
                }
                self.table.datagram(datagram.timestamp_ns, address, *port, &datagram.bytes);
            }
            if last {
                break;
            }
        }
        Ok(())
    }

    /// Gives the rows out, when they changed or their ages have moved on.
    fn publish(&mut self, now: u64) -> Result<(), String> {
        let changed = self.table.take_changed();
        let since = self.published.map(|at| now.saturating_sub(at));
        let ages = !self.table.is_empty() && since.is_none_or(|since| since >= AGES_NS);
        if !changed && !ages && since.is_some() {
            return Ok(());
        }
        let fail = |error: bindings::sentinel::graphics::types::Diagnostic| error.message;
        let handle = buffers::persistent(plan::OUTPUT, plan::BYTES).map_err(fail)?;
        let bytes: Vec<u8> = (0..record::ROWS).flat_map(|row| record::write(self.table.row(row, now).as_ref())).collect();
        buffer_transfer::write(handle, 0, &bytes).map_err(fail)?;
        self.generation += 1;
        buffers::bind_output(plan::OUTPUT, handle, self.generation).map_err(fail)?;
        self.published = Some(now);
        Ok(())
    }

    fn evaluate(&mut self) {
        let now = match ports::clock() {
            Ok(clock) => clock.monotonic_ns,
            Err(error) => {
                self.say(0, &Err(("unavailable", format!("No clock ({})", error.message))), "", Vec::new());
                return;
            }
        };
        let interface = text("interface_address");
        self.refresh_interfaces(now);
        self.interface_options(&interface);
        let source = text("source");
        let timeout = params::get_float("timeout").unwrap_or(0.5).clamp(0.05, 60.0);
        self.table.configure(if source == FIRST { "" } else { &source }, (timeout * SECOND_NS as f64) as u64);

        let port = params::get_int("port").unwrap_or(i64::from(sentinel_psn::PORT)).clamp(1, 65535) as u16;
        let listening = self
            .address_of(&interface)
            .and_then(|address| Endpoint::new(&address, port, &text("group")).map_err(|why| ("blocked", why)))
            .and_then(|wanted| {
                let handle = self.listen(&wanted, now)?;
                self.join(now);
                self.hear(handle, now)?;
                Ok(wanted)
            });
        if listening.is_err() {
            // It opens again on the next evaluation, or when it may.
            self.close();
        }
        self.table.evaluate(now);
        self.source_options(&source);
        let mut notes = Vec::new();
        if let Err(error) = self.publish(now) {
            self.published = None;
            notes.push(format!("its trackers could not be given out: {error}"));
        }
        self.say(now, &listening, &source, notes);
        if self.leaves.is_none_or(|at| now.saturating_sub(at) >= LEAVES_NS) {
            self.leaves = Some(now);
            self.leaves(now);
        }
    }

    /// Every tracker by its row, and the counts.
    fn leaves(&mut self, now: u64) {
        let rows: Vec<serde_json::Value> = (0..record::ROWS)
            .filter_map(|at| self.table.row(at, now).map(|row| serde_json::json!({"row": at, "id": row.tracker.id, "name": row.name})))
            .collect();
        self.status("trackers", serde_json::Value::from(rows).to_string());
        let counts = self.table.counts();
        for (leaf, value) in [
            ("received", counts.received + self.own_count),
            ("dropped", self.dropped),
            ("malformed", counts.malformed),
            ("other_version", counts.other_version),
            ("incomplete", counts.incomplete),
            ("own", self.own_count),
        ] {
            self.count(leaf, value);
        }
    }

    /// Its status in words.
    fn say(&mut self, now: u64, listening: &Result<Endpoint, Stopped>, source: &str, mut notes: Vec<String>) {
        let system = self.table.system();
        let others: Vec<String> = self.table.passed_over(now).iter().map(Named::label).collect();
        let mut message = match (listening, &system) {
            (Err((_, why)), _) => why.clone(),
            (Ok(_), Some(system)) => format!("Hearing {} from {}", trackers(self.table.len()), system.label()),
            (Ok(_), None) if !source.is_empty() && source != FIRST => format!("Listening for {source}, which nobody sends as now"),
            (Ok(_), None) => String::from("Listening; nobody sends to it now"),
        };
        if listening.is_ok() {
            let left_out = self.table.left_out();
            if left_out != 0 {
                notes.push(format!("{} more left out: it holds {}", left_out, record::ROWS));
            }
            if !others.is_empty() {
                notes.push(format!("not taken: {}", others.join(", ")));
            }
            if self.own_at.is_some_and(|at| now.saturating_sub(at) < OWN_SAID_NS) {
                notes.push(String::from("not heard: this app's own PSN Out"));
            }
            if let Some(why) = self.own.unread() {
                notes.push(format!("nothing of this computer is heard: this app's own ports could not be read ({why})"));
            }
            let counts = self.table.counts();
            if system.is_none() && counts.other_version != 0 {
                notes.push(format!("somebody sent version {} of the protocol; it reads version 2", counts.version));
            }
            if let Some((why, _)) = self.socket.as_ref().and_then(|socket| socket.refused.as_ref()) {
                notes.push(format!("its group could not be joined, so it hears only what is sent to this computer's address ({why})"));
            }
        }
        for note in &notes {
            message.push_str("; ");
            message.push_str(note);
        }
        let endpoint = match listening {
            Ok(Endpoint { local, port, group: Some((group, _)) }) => format!("{local}:{port}, group {group}"),
            Ok(Endpoint { local, port, group: None }) => format!("{local}:{port}"),
            Err(_) => String::new(),
        };
        let (word, detail) = match listening {
            Err((word, why)) => (*word, why.clone()),
            Ok(_) => ("live", message.clone()),
        };
        // The host draws a refusal and its cause on the card itself, so the card's body speaks while it listens alone.
        self.status("card", if word == "live" { message.clone() } else { String::new() });
        self.status("message", message);
        self.status("state", word.into());
        self.status("state_detail", detail);
        self.status("listening", endpoint);
        self.status("system", system.as_ref().map(Named::label).unwrap_or_default());
        self.count("heard", self.table.len() as u64);
        self.count("left_out", self.table.left_out() as u64);
    }
}

thread_local! {
    static RUNTIME: RefCell<Runtime> = RefCell::new(Runtime::new());
}

struct Component;

impl Guest for Component {
    fn init() {}

    fn process(bytes: Vec<u8>) -> Vec<u8> {
        RUNTIME.with(|runtime| runtime.borrow_mut().evaluate());
        bytes
    }

    fn on_event(_name: String, _payload: Vec<u8>) {}
}

bindings::export!(Component with_types_in bindings);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn on_this_computer_alone_it_joins_no_group() {
        let here = Endpoint::new(HERE, 56565, "236.10.10.10").unwrap();
        assert_eq!((here.local.as_str(), here.group), (HERE, None));
        let any = Endpoint::new("0.0.0.0", 56565, "236.10.10.10").unwrap();
        assert_eq!((any.local.as_str(), any.group), ("0.0.0.0", Some(("236.10.10.10".into(), String::new()))));
        let named = Endpoint::new("192.0.2.7", 1, "236.10.10.10").unwrap();
        assert_eq!((named.local.as_str(), named.group), ("0.0.0.0", Some(("236.10.10.10".into(), "192.0.2.7".into()))));
        assert_eq!(Endpoint::new("0.0.0.0", 1, "").unwrap().group, None);
        assert!(Endpoint::new("0.0.0.0", 1, "10.0.0.1").unwrap_err().contains("no multicast address"));
    }

    #[test]
    fn a_held_port_names_who_holds_it() {
        assert!(held(56565, "Address already in use (os error 48)").contains("another program"));
        assert!(held(56565, "in holds the port with other options").contains("in this project"));
    }
}
