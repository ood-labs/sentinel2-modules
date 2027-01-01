//! The node: when it asks, what it gathers and what its card says.

use std::cell::RefCell;

use crate::answer::{find, Found};
use crate::bindings::{
    self,
    sentinel::{
        graphics::types::Diagnostic,
        host0_4_0::control_ports,
        host0_51_0::web,
        host0_5_0::state_access,
        host0_9_0::control_values,
        state::{params, types::Value},
    },
};

struct Component;

/// The longest answer it keeps. JSON is read whole, so it has an end.
const ANSWER_MAX: usize = 64 * 1024 * 1024;

/// What one call reads at most.
const READ: u32 = 64 * 1024;

/// A request that failed is sent again after this long at most.
const AGAIN_S: f64 = 30.0;

/// The letters its card has room for.
const SHOWN: usize = 18;

#[derive(Default)]
struct Node {
    /// The address, place and time between requests it last read.
    asked: Option<(String, String, f64)>,
    request: Option<web::Request>,
    gathered: Vec<u8>,
    /// When it last asked, and when it asks next.
    next_ns: u64,
    began_ns: u64,
    number: f64,
    /// Whether it has found anything since its address changed.
    found: bool,
    /// Its state, and why.
    state: (&'static str, String),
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
        if let Err(why) = self.follow() {
            self.state = ("unavailable", why);
        }
        let (state, why) = self.state.clone();
        self.say("status/state", state);
        self.say("status/state_detail", &why);
        let _ = control_values::write("number", &[self.number]);
    }

    fn follow(&mut self) -> Result<(), String> {
        let now = control_ports::clock().map_err(said)?.monotonic_ns;
        let set = (params::get_text("address")?.trim().to_string(), params::get_text("place")?, params::get_float("every")?);
        if self.asked.as_ref() != Some(&set) {
            let moved = self.asked.as_ref().is_none_or(|asked| asked.0 != set.0);
            self.stop();
            self.asked = Some(set.clone());
            self.next_ns = now;
            if moved {
                self.found = false;
                self.say("status/shown", "---");
                self.say("status/text", "");
            }
        }
        let (address, place, every) = set;
        if address.is_empty() {
            self.state = ("idle", "no address yet".into());
            return Ok(());
        }
        if self.request.is_none() && now >= self.next_ns {
            self.began_ns = now;
            self.next_ns = now + seconds(every);
            let ask = web::Ask {
                method: "GET".into(),
                address,
                headers: vec![web::Header { name: "Accept".into(), value: web::HeaderValue::Text("application/json, */*".into()) }],
                body: Vec::new(),
                wait_ms: None,
                certificates: Vec::new(),
            };
            if !self.found {
                self.state = ("connecting", "asking".into());
            }
            match web::send(&ask) {
                Ok(request) => self.request = Some(request),
                Err(why) => self.failed(every, why.message),
            }
        }
        let Some(request) = self.request else { return Ok(()) };
        match self.gather(request) {
            Ok(false) => {}
            Ok(true) => {
                let answer = std::mem::take(&mut self.gathered);
                self.stop();
                match find(&answer, &place) {
                    Ok(found) => self.show(found),
                    Err(why) => self.state = ("degraded", why),
                }
            }
            Err(why) => {
                self.stop();
                self.failed(every, why);
            }
        }
        Ok(())
    }

    /// Takes what has arrived; true once the whole answer has.
    fn gather(&mut self, request: web::Request) -> Result<bool, String> {
        let state = web::state(request).map_err(said)?;
        if state.phase == web::RequestPhase::Failed {
            return Err(state.words);
        }
        if state.phase == web::RequestPhase::Waiting {
            return Ok(false);
        }
        if !(200..300).contains(&state.status) {
            return Err(format!("the server answers {}", state.status));
        }
        loop {
            let piece = web::read(request, READ).map_err(said)?;
            self.gathered.extend_from_slice(&piece.bytes);
            if self.gathered.len() > ANSWER_MAX {
                return Err("the answer is longer than 64 MiB".into());
            }
            if piece.end || piece.bytes.is_empty() {
                return Ok(piece.end);
            }
        }
    }

    fn show(&mut self, found: Found) {
        self.found = true;
        self.state = ("live", String::new());
        self.say("status/text", &found.text);
        let mut shown: String = found.text.chars().take(SHOWN).collect();
        if shown.len() < found.text.len() {
            shown.push_str("...");
        }
        self.say("status/shown", &shown);
        if let Some(number) = found.number {
            self.number = number;
        }
    }

    /// Keeps what it last found, says why there is no newer, and asks again soon.
    fn failed(&mut self, every: f64, why: String) {
        self.next_ns = self.began_ns + seconds(every.min(AGAIN_S).max(1.0));
        self.state = (if self.found { "degraded" } else { "unavailable" }, why);
    }

    fn stop(&mut self) {
        if let Some(request) = self.request.take() {
            let _ = web::cancel(request);
        }
        self.gathered.clear();
    }

    fn say(&mut self, leaf: &'static str, words: &str) {
        if self.written.get(leaf).map(String::as_str) != Some(words) {
            let _ = state_access::set(leaf, &Value::Text(words.into()));
            self.written.insert(leaf, words.into());
        }
    }
}

fn seconds(every: f64) -> u64 {
    (every.max(0.1) * 1e9) as u64
}

fn said(why: Diagnostic) -> String {
    why.message
}
