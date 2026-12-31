//! PSN Out on the public API: the trackers of a cabled
//! buffer as PosiStageNet 2, to a receiver's address or a group. The buffer
//! is read back through the host's buffer transfer (`sentinel_psn::link`).

#[allow(warnings)]
mod bindings;
mod plan;

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::net::Ipv4Addr;

use bindings::exports::sentinel::lifecycle::lifecycle::Guest;
use bindings::sentinel::buffers::buffers;
use bindings::sentinel::graphics::types::Buffer;
use bindings::sentinel::host0_13_0::network_interfaces::{self, NetworkInterface};
use bindings::sentinel::host0_4_0::{buffer_transfer, control_ports as ports, udp};
use bindings::sentinel::host0_5_0::state_access;
use bindings::sentinel::host0_6_0::parameter_options;
use bindings::sentinel::state::params;
use bindings::sentinel::state::types::Value;
use sentinel_psn::link::{Link, Linked, Transfer};
use sentinel_psn::packet::{encode_data, encode_info};
use sentinel_psn::record::Row;
use sentinel_psn::Tracker;

pub(crate) const INPUT: &str = "trackers";
const SECOND_NS: u64 = 1_000_000_000;
const ANY: &str = "any";
const HERE: &str = "127.0.0.1";

/// Why it does not send: the record's word and the reason.
type Stopped = (&'static str, String);

/// The host's transfer of one linked buffer.
struct Host(Buffer);

impl Transfer for Host {
    fn request(&mut self, bytes: u64, generation: u64) -> Result<u32, String> {
        buffer_transfer::read_request(self.0, 0, bytes, generation).map_err(|error| error.message)
    }

    fn poll(&mut self, ticket: u32) -> Result<Option<Vec<u8>>, String> {
        buffer_transfer::read_poll(ticket).map(|read| read.map(|read| read.bytes)).map_err(|error| error.message)
    }

    fn release(&mut self, ticket: u32) {
        let _ = buffer_transfer::read_release(ticket);
    }
}

fn text(name: &str) -> String {
    params::get_text(name).unwrap_or_default().trim().to_string()
}

fn count_of(count: usize) -> String {
    format!("{count} {}", if count == 1 { "tracker" } else { "trackers" })
}

/// One row a tracker: of two rows with one id the first is sent.
fn once(rows: &[Row]) -> Vec<&Row> {
    let mut seen = BTreeSet::new();
    rows.iter().filter(|row| seen.insert(row.tracker.id)).collect()
}

/// When frames are due: at the rate, never two at once after a pause.
#[derive(Default)]
struct Beat(Option<u64>);

impl Beat {
    fn due(&mut self, now: u64, period: u64) -> bool {
        let next = self.0.unwrap_or(now);
        if now < next {
            return false;
        }
        // Late by less than a period, the next keeps the beat.
        self.0 = Some(if now - next < period { next + period } else { now + period });
        true
    }
}

struct Socket {
    handle: u32,
    from: String,
}

#[derive(Default)]
struct Runtime {
    link: Link,
    socket: Option<Socket>,
    /// The address the host refused, why, and when it is asked for again.
    refused: Option<(String, Stopped, Option<u64>)>,
    interfaces: Option<(u64, Result<Vec<NetworkInterface>, String>)>,
    options: Vec<(String, String)>,
    started: Option<u64>,
    frames: Beat,
    names: Beat,
    frame: u8,
    sent: u64,
    failed: u64,
    /// Why the last packet was refused, until one goes.
    failure: Option<String>,
    statuses: BTreeMap<&'static str, String>,
}

impl Runtime {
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

    /// The address Interface names, or why there is none.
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
            return Err(stopped(format!("Interface {interface} is not on the machine; it sends again when it returns")));
        };
        if !chosen.up {
            return Err(stopped(format!("Interface {interface} is down; it sends again when it is up")));
        }
        if chosen.name != interface {
            return Ok(interface.to_string());
        }
        let first = chosen.ipv4.first().map(|address| address.address.clone());
        first.ok_or_else(|| stopped(format!("Interface {interface} has no IPv4 address")))
    }

    /// Interface's options; one no longer on the machine stays among them.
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
        if self.options == entries {
            return;
        }
        let wit: Vec<parameter_options::OptionEntry> = entries
            .iter()
            .map(|(value, label)| parameter_options::OptionEntry { value: value.clone(), label: label.clone() })
            .collect();
        if parameter_options::set_options("interface_address", &wit).is_ok() {
            self.options = entries;
        }
    }

    fn close(&mut self) {
        if let Some(socket) = self.socket.take() {
            let _ = udp::close(socket.handle);
        }
    }

    /// A socket that sends from `from`, opened when it is not yet.
    fn open(&mut self, from: &str, now: u64) -> Result<u32, Stopped> {
        if let Some(socket) = self.socket.as_ref().filter(|socket| socket.from == from) {
            return Ok(socket.handle);
        }
        self.close();
        if let Some((at, stopped, retry)) = &self.refused {
            if at == from && retry.is_none_or(|retry| now < retry) {
                return Err(stopped.clone());
            }
        }
        self.refused = None;
        let options = udp::BindOptions {
            local: udp::Endpoint { address: from.to_string(), port: 0 },
            reuse_address: false,
            broadcast: false,
            multicast_interface: if from == "0.0.0.0" { String::new() } else { from.to_string() },
            multicast_ttl: 1,
            multicast_loopback: true,
        };
        match udp::bind(&options) {
            Ok(handle) => {
                self.socket = Some(Socket { handle, from: from.to_string() });
                Ok(handle)
            }
            Err(error) => {
                let (word, retry) = if error.code == "capability-denied" { ("blocked", None) } else { ("unavailable", Some(now + SECOND_NS)) };
                let stopped = (word, format!("Cannot open a UDP socket: {}", error.message));
                self.refused = Some((from.to_string(), stopped.clone(), retry));
                Err(stopped)
            }
        }
    }

    fn send(&mut self, socket: u32, to: &udp::Endpoint, packets: &[Vec<u8>]) {
        for packet in packets {
            match udp::send(socket, to, packet) {
                Ok(()) => {
                    self.sent += 1;
                    self.failure = None;
                }
                Err(error) => {
                    self.failed += 1;
                    self.failure = Some(error.message);
                }
            }
        }
    }

    /// Sends what is due, and says what it does.
    fn step(&mut self, now: u64) -> Result<String, Stopped> {
        if !params::get_bool("transmit").unwrap_or(true) {
            self.close();
            return Ok(String::from("Send is off"));
        }
        let address = text("address");
        let Ok(ip) = address.parse::<Ipv4Addr>() else {
            self.close();
            return Err(("blocked", format!("Destination {address:?} is no IP address; this computer is 127.0.0.1")));
        };
        let from = self.address_of(&text("interface_address")).inspect_err(|_| self.close())?;
        let socket = self.open(&from, now)?;
        let port = params::get_int("port").unwrap_or(i64::from(sentinel_psn::PORT)).clamp(1, 65535) as u16;
        let to = udp::Endpoint { address, port };
        let place = format!("{}{}:{port}", if ip.is_multicast() { "group " } else { "" }, to.address);
        let Some(rows) = self.link.rows() else {
            return Ok(match self.link.failure() {
                Some(why) => format!("The trackers could not be read ({why})"),
                None => format!("Cable trackers here to send them to {place}"),
            });
        };
        let rows: Vec<Row> = once(rows).into_iter().cloned().collect();
        self.count("trackers", rows.len() as u64);
        if rows.is_empty() {
            return Ok(format!("Nobody to send to {place}"));
        }
        let rate = params::get_float("rate_hz").unwrap_or(60.0).clamp(1.0, 120.0);
        // A receiver counts its time from this node's start.
        let time = now.saturating_sub(*self.started.get_or_insert(now)) / 1000;
        if self.names.due(now, SECOND_NS) {
            let names: Vec<(u16, &str)> = rows.iter().map(|row| (row.tracker.id, row.name.as_str())).collect();
            self.send(socket, &to, &encode_info(&text("system_name"), &names, time, self.frame));
        }
        if self.frames.due(now, (SECOND_NS as f64 / rate) as u64) {
            self.frame = self.frame.wrapping_add(1);
            let trackers: Vec<Tracker> = rows.iter().map(|row| row.tracker).collect();
            self.send(socket, &to, &encode_data(&trackers, time, self.frame));
        }
        match &self.failure {
            Some(why) => Err(("unavailable", format!("Cannot send to {place}: {why}"))),
            None => Ok(format!("Sending {} to {place}", count_of(rows.len()))),
        }
    }

    fn evaluate(&mut self) {
        let linked = buffers::input(INPUT).ok().flatten();
        match &linked {
            Some(linked) => {
                let now = Linked { rows: linked.count, generation: linked.generation };
                self.link.step(Some(now), &mut Host(linked.handle));
            }
            // A pulled cable names no buffer; what is given back needs none.
            None => self.link.step(None, &mut Host(0)),
        }
        let said = match ports::clock() {
            Ok(clock) => {
                self.refresh_interfaces(clock.monotonic_ns);
                self.interface_options(&text("interface_address"));
                self.step(clock.monotonic_ns)
            }
            Err(error) => Err(("unavailable", format!("No clock ({})", error.message))),
        };
        let (word, message) = match said {
            Ok(message) => ("live", message),
            Err((word, why)) => (word, why),
        };
        // The host draws a refusal and its cause on the card itself, so the card's body speaks while it sends alone.
        self.status("card", if word == "live" { message.clone() } else { String::new() });
        self.status("message", message.clone());
        self.status("state", word.into());
        self.status("state_detail", message);
        self.count("sent", self.sent);
        self.count("failed", self.failed);
    }
}

thread_local! {
    static RUNTIME: RefCell<Runtime> = RefCell::new(Runtime::default());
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
    fn the_beat_holds_its_rate_and_never_catches_up() {
        const MS: u64 = 1_000_000;
        let mut beat = Beat::default();
        // Asked 120 times a second for 60: every other time.
        let sent = (0..120).filter(|at| beat.due(at * 8_333_333, 16_666_666)).count();
        assert!((59..=61).contains(&sent), "{sent}");
        assert!(beat.due(5_000 * MS, 16 * MS), "after a pause");
        assert!(!beat.due(5_001 * MS, 16 * MS), "and only once");
    }

    #[test]
    fn one_id_is_sent_once() {
        let row = |id: u16, name: &str| Row { tracker: Tracker { id, ..Tracker::default() }, age: 0.0, name: name.into() };
        let rows = [row(1, "first"), row(2, "other"), row(1, "again")];
        assert_eq!(once(&rows).iter().map(|row| row.name.as_str()).collect::<Vec<_>>(), ["first", "other"]);
    }
}
