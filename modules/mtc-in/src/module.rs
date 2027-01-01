//! The node: its device, what it hands over and what its card says.

use std::cell::RefCell;

use crate::bindings::{
    self,
    sentinel::{
        host0_4_0::{control_ports as ports, midi},
        host0_46_0::timecode,
        host0_5_0::state_access,
        host0_9_0::control_values,
        state::{params, types::Value},
    },
};
use crate::mtc::{Decoder, Heard, Rate};

struct Component;

/// How often the devices are listed again, so one plugged in later is found.
const LIST_EVERY_NS: u64 = 1_000_000_000;

/// How long a device that is there and did not open waits before it is asked for again: another program may let it go.
const RETRY_AFTER_NS: u64 = 2_000_000_000;

#[derive(Default)]
struct Node {
    decoder: Decoder,
    device: Option<String>,
    /// The device's name as it was last listed, empty for one never listed.
    name: String,
    port: Option<u32>,
    /// Why its device serves nothing: what the host answered.
    refused: Option<String>,
    listed_ns: u64,
    /// When the device was last asked for.
    tried_ns: u64,
    /// The device was listed when last looked for.
    listed: bool,
    /// Each status leaf's words as last written.
    written: std::collections::BTreeMap<&'static str, String>,
}
thread_local! { static NODE: RefCell<Node> = RefCell::default(); }

impl bindings::exports::sentinel::lifecycle::lifecycle::Guest for Component {
    fn init() {}
    fn on_event(_: String, _: Vec<u8>) {}
    fn process(state: Vec<u8>) -> Vec<u8> {
        NODE.with(|node| node.borrow_mut().tick());
        state
    }
}
bindings::export!(Component with_types_in bindings);

impl Node {
    fn tick(&mut self) {
        // Listed, and picked, before the console sends anything; under a new name as soon as it has one.
        let _ = timecode::declare(timecode::Signal::Mtc);
        let state = self.follow_device().unwrap_or_else(|why| away(&why));
        if let Some(batch) = self.port.and_then(|port| midi::read(port, 1024).ok()) {
            let mut last = None;
            for message in batch.messages {
                if let Some(heard) = self.decoder.read(&message.bytes) {
                    // A refusal is the host's word that this one came out of its order; the next stands on its own.
                    let _ = timecode::publish(arrival(heard, message.timestamp_ns));
                    last = Some(heard);
                }
            }
            if let Some(heard) = last {
                self.say("status/timecode", &heard.label.text(heard.rate));
                self.say("status/rate", heard.rate.name());
            }
        }
        if !self.written.contains_key("status/timecode") {
            self.say("status/timecode", "--:--:--:--");
        }
        for (leaf, words) in ["status/state", "status/state_detail", "status/state_cause"].into_iter().zip(&state) {
            self.say(leaf, words);
        }
        give_time();
    }

    /// Opens the device a person picked, again under the same pick once it is plugged in, and says how it stands.
    fn follow_device(&mut self) -> Result<[String; 3], String> {
        let device = params::get_text("device_id")?;
        let now = ports::clock().map_err(said)?.monotonic_ns;
        let picked = self.device.as_deref() != Some(device.as_str());
        if picked {
            if let Some(port) = self.port.take() {
                let _ = midi::close(port);
            }
            *self = Self { device: Some(device.clone()), written: std::mem::take(&mut self.written), ..Self::default() };
        }
        if device.is_empty() {
            return Ok(["idle", "no MIDI device picked", "no MIDI device picked on this computer"].map(String::from));
        }
        if picked || now.saturating_sub(self.listed_ns) >= LIST_EVERY_NS {
            self.listed_ns = now;
            let listed = midi::enumerate().map_err(said);
            let input = |it: &&midi::Device| it.id == device && it.direction == midi::Direction::Input;
            let found = listed.as_ref().ok().and_then(|devices| devices.iter().find(input));
            let came = found.is_some() && !self.listed;
            self.listed = found.is_some();
            if let Some(found) = found {
                self.name = found.name.clone();
            }
            // Opened as it is picked and as it is plugged in, and one that did not open now and then again, unless a
            // grant refused it. The host itself opens an unplugged device again under the port it gave.
            let refused = self.refused.as_deref().is_some_and(|why| !why.starts_with("capability-denied"));
            let again = refused && self.listed && now.saturating_sub(self.tried_ns) >= RETRY_AFTER_NS;
            if self.port.is_none() && (picked || came || again) {
                self.tried_ns = now;
                match midi::open_input(&device) {
                    Ok(port) => (self.port, self.refused) = (Some(port), None),
                    Err(why) => self.refused = Some(said(why)),
                }
            }
        }
        let open = match self.port {
            Some(port) => midi::state(port).map_err(said)?.connected,
            None => false,
        };
        match &self.refused {
            _ if open => Ok(["live", "", ""].map(String::from)),
            _ if !self.listed && !self.name.is_empty() => Err(format!("device missing: {}", self.name)),
            Some(why) => Err(why.clone()),
            // Picked before now, under an id that is not listed.
            None if self.name.is_empty() => Err(why_away().unwrap_or_else(|| format!("device missing: {device}"))),
            None => Err(format!("{} is not open yet", self.name)),
        }
    }

    fn say(&mut self, leaf: &'static str, words: &str) {
        if self.written.get(leaf).map(String::as_str) != Some(words) {
            let _ = state_access::set(leaf, &Value::Text(words.into()));
            self.written.insert(leaf, words.into());
        }
    }
}

/// The record of a device that does not serve.
fn away(why: &str) -> [String; 3] {
    let word = if why.starts_with("capability-denied") { "blocked" } else { "unavailable" };
    [word.into(), why.strip_prefix("midi-io: ").unwrap_or(why).into(), String::new()]
}

fn said(why: bindings::sentinel::graphics::types::Diagnostic) -> String {
    format!("{}: {}", why.code, why.message)
}

/// Why the port is not open, as the host says it: it knows the device's name also where only its id was picked.
fn why_away() -> Option<String> {
    match state_access::get("midi/why") {
        Ok(Some(state_access::StampedValue { value: Value::Text(why), .. })) if !why.is_empty() => Some(why),
        _ => None,
    }
}

/// Gives out the time it is by the timecode, which the host keeps running between the messages.
fn give_time() {
    if let Ok(Some(stored)) = state_access::get("timecode/time") {
        if let Value::Float(seconds) = stored.value {
            let _ = control_values::write("timecode", &[seconds]);
        }
    }
}

fn arrival(heard: Heard, received_ns: u64) -> timecode::Arrival {
    let crate::mtc::Label { hours, minutes, seconds, frames } = heard.label;
    timecode::Arrival {
        label: timecode::Label { hours, minutes, seconds, frames },
        rate: match heard.rate {
            Rate::Fps24 => timecode::Rate::Fps24,
            Rate::Fps25 => timecode::Rate::Fps25,
            Rate::Fps2997Drop => timecode::Rate::Fps2997Drop,
            Rate::Fps30 => timecode::Rate::Fps30,
        },
        subframe: heard.subframe,
        received_ns,
        locate: heard.locate,
    }
}
