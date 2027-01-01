//! The node: the sound it reads, what it hands over and what its card says.

use std::cell::RefCell;

use crate::bindings::{
    self,
    sentinel::{
        host0_46_0::timecode,
        host0_47_0::audio_input,
        host0_4_0::control_ports as ports,
        host0_5_0::state_access,
        host0_9_0::control_values,
        state::{params, types::Value},
    },
};
use crate::ltc::{Decoder, Heard, Rate, Waiting};

struct Component;

/// The most a read may answer.
const MAX_FRAMES: u32 = 16_384;
/// Sound without a word for this long is no timecode.
const WORDLESS_NS: u64 = 500_000_000;

#[derive(Default)]
struct Node {
    decoder: Decoder,
    channel: String,
    heard: Vec<Heard>,
    waiting: Waiting,
    /// When a word last came, and when sound last did.
    word_ns: Option<u64>,
    sound_ns: Option<u64>,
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
        let _ = timecode::declare(timecode::Signal::Ltc);
        let now = ports::clock().map_or(0, |clock| clock.monotonic_ns);
        let state = self.listen(now).unwrap_or_else(|why| ["unavailable".into(), why, String::new()]);
        if !self.written.contains_key("status/timecode") {
            self.say("status/timecode", "--:--:--:--");
        }
        for (leaf, words) in ["status/state", "status/state_detail", "status/state_cause"].into_iter().zip(&state) {
            self.say(leaf, words);
        }
        give_time();
    }

    /// Reads the sound since the last evaluation, hands each word over with the moment it ended, and says how it stands.
    fn listen(&mut self, now: u64) -> Result<[String; 3], String> {
        let channel = params::get_text("channel")?;
        if channel != self.channel {
            (self.channel, self.decoder, self.waiting) = (channel, Decoder::default(), Waiting::default());
        }
        let window = audio_input::read("audio", MAX_FRAMES).map_err(|why| format!("{}: {}", why.code, why.message))?;
        let Some(window) = window.filter(|window| window.sample_rate > 0 && window.channels > 0) else {
            self.waiting = Waiting::default();
            return Ok(["idle", "no sound arrives", "no sound arrives at its input"].map(String::from));
        };
        let channels = usize::from(window.channels);
        let frames = window.samples.chunks_exact(channels);
        let end = window.start_frame + frames.len() as u64;
        if frames.len() > 0 {
            self.sound_ns = Some(now);
        }
        let right = 1.min(channels - 1);
        let one = |frame: &[f32]| match self.channel.as_str() {
            "Left" => frame[0],
            "Right" => frame[right],
            _ => (frame[0] + frame[right]) * 0.5,
        };
        // When the window's end was heard: a capture says so; what a node here renders is heard as its stream plays it.
        let ahead = window.played_frame.map_or(0.0, |played| (end as f64 - played as f64) / f64::from(window.sample_rate));
        let ended = window.captured_ns.unwrap_or(now.saturating_add_signed((ahead * 1e9) as i64));
        self.heard.clear();
        self.decoder.read(frames.map(one), window.start_frame, window.sample_rate, &mut self.heard);
        for heard in &self.heard {
            // How long before the window's end the word ended.
            let since = (end as f64 - heard.ended).max(0.0) / f64::from(window.sample_rate);
            let at = ended.saturating_sub((since * 1e9) as u64);
            self.waiting.put(*heard, at);
        }
        let mut last = None;
        while let Some((heard, at)) = self.waiting.take(now) {
            timecode::publish(arrival(heard, at)).map_err(|why| format!("{}: {}", why.code, why.message))?;
            last = Some(heard);
        }
        if let Some(heard) = last {
            self.word_ns = Some(now);
            self.say("status/timecode", &heard.label.text(heard.rate));
            self.say("status/rate", heard.rate.name());
        }
        let lately = |moment: Option<u64>| moment.is_some_and(|moment| now.saturating_sub(moment) < WORDLESS_NS);
        Ok(match (lately(self.word_ns), lately(self.sound_ns)) {
            (true, _) => ["live", "", ""],
            (false, true) => ["idle", "no timecode in the sound", "no timecode is heard in the sound at its input"],
            (false, false) => ["idle", "no sound arrives", "no sound arrives at its input"],
        }
        .map(String::from))
    }

    fn say(&mut self, leaf: &'static str, words: &str) {
        if self.written.get(leaf).map(String::as_str) != Some(words) {
            let _ = state_access::set(leaf, &Value::Text(words.into()));
            self.written.insert(leaf, words.into());
        }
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
    let crate::ltc::Label { hours, minutes, seconds, frames } = heard.label;
    timecode::Arrival {
        label: timecode::Label { hours, minutes, seconds, frames },
        rate: match heard.rate {
            Rate::Fps24 => timecode::Rate::Fps24,
            Rate::Fps25 => timecode::Rate::Fps25,
            Rate::Fps2997Drop => timecode::Rate::Fps2997Drop,
            Rate::Fps30 => timecode::Rate::Fps30,
        },
        // A word ends with the frame it names.
        subframe: 0.999,
        received_ns,
        locate: false,
    }
}
