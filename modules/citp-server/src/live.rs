//! The live picture (CITP's streams): who asked for it, how large and how
//! often it is made, and what may go out. Desks ask on their connection for a
//! number of seconds at a time; the frames go to the multicast groups, so
//! everybody on that network can take them, and each is made once in every
//! form somebody asked for.
//!
//! Nothing is made while nobody asks. A frame that comes due while those
//! before it are still being made is left out and counted, and no more is sent
//! than [`MOST_BYTES`] a second: past it the frames come less often.

use crate::wire::{Format, Msex, StreamAsk};

/// The largest live picture and the most of them a second.
pub const MOST: (u32, u32) = (640, 360);
pub const MOST_FPS: u8 = 15;
/// What this server sends in a second at most, to both groups together: 20
/// megabits, so that the rest of a network keeps its room.
pub const MOST_BYTES: f64 = 20_000_000.0 / 8.0;
const LEAST: u32 = 16;
const SECOND_NS: u64 = 1_000_000_000;

/// How a frame is written: the picture's format, and the version of the
/// message around it.
pub type Form = (Format, Msex);

#[derive(Clone, Debug, PartialEq, Eq)]
struct Want {
    desk: u32,
    form: Form,
    size: (u32, u32),
    fps: u8,
    asked: u64,
    /// None for one frame alone.
    until: Option<u64>,
}

/// One frame to make.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Frame {
    pub size: (u32, u32),
    pub forms: Vec<Form>,
    at: u64,
}

#[derive(Default)]
pub struct Live {
    wants: Vec<Want>,
    due: u64,
    /// The bytes that may go out now, and when that was counted.
    may: (f64, u64),
    pub sent: u64,
    pub left_out: u64,
    /// The frames come less often than asked, for what they would send.
    pub held_back: bool,
    second: (u64, u64),
    pub bytes_a_second: u64,
}

/// The size a frame is made at: no side less than asked where that can be,
/// within [`MOST`] and the source, its shape kept and both sides even.
fn sized(source: (u32, u32), asked: (u32, u32)) -> (u32, u32) {
    let (width, height) = (f64::from(source.0.max(1)), f64::from(source.1.max(1)));
    let covers = (f64::from(asked.0) / width).max(f64::from(asked.1) / height);
    let fits = (f64::from(MOST.0) / width).min(f64::from(MOST.1) / height).min(1.0);
    let scale = covers.min(fits);
    let even = |side: f64, most: u32| (((side * scale / 2.0).round() as u32) * 2).clamp(2, most);
    (even(width, MOST.0), even(height, MOST.1))
}

impl Live {
    /// A desk asks, or asks again; its latest word for a format stands.
    pub fn ask(&mut self, desk: u32, ask: &StreamAsk, now: u64) {
        let Some(format) = ask.format else { return };
        let form = (format, ask.msex);
        let side = |asked: u16, most: u32| u32::from(asked).clamp(LEAST, most);
        let until = (ask.seconds > 0).then(|| now.saturating_add(u64::from(ask.seconds) * SECOND_NS));
        self.wants.retain(|want| want.desk != desk || want.form != form);
        self.wants.push(Want {
            desk,
            form,
            size: (side(ask.width, MOST.0), side(ask.height, MOST.1)),
            fps: ask.fps.clamp(1, MOST_FPS),
            asked: now,
            until,
        });
    }

    /// Forgets those whose time ran out, and the desks that left.
    pub fn keep(&mut self, now: u64, here: impl Fn(u32) -> bool) {
        self.wants.retain(|want| here(want.desk) && want.until.is_none_or(|until| now < until));
        let (began, bytes) = self.second;
        if now.saturating_sub(began) >= SECOND_NS {
            self.bytes_a_second = if now.saturating_sub(began) < 2 * SECOND_NS { bytes } else { 0 };
            self.second = (now, 0);
        }
    }

    /// The switch went off, or the server.
    pub fn stop(&mut self) {
        self.wants.clear();
        self.held_back = false;
        self.bytes_a_second = 0;
        self.second = (0, 0);
    }

    pub fn desks(&self) -> usize {
        let mut desks: Vec<u32> = self.wants.iter().map(|want| want.desk).collect();
        desks.sort_unstable();
        desks.dedup();
        desks.len()
    }

    /// The most often anybody asked for.
    pub fn fps(&self) -> u8 {
        self.wants.iter().map(|want| want.fps).max().unwrap_or(0)
    }

    /// The frame due now, of a source this large; none while nobody asks,
    /// while `busy`, or while what was sent last is still too much.
    pub fn next(&mut self, source: (u32, u32), busy: bool, now: u64) -> Option<Frame> {
        let (may, at) = self.may;
        let passed = now.saturating_sub(at) as f64 / SECOND_NS as f64;
        let may = (may + passed * MOST_BYTES).min(MOST_BYTES / 4.0);
        self.may = (may, now);
        if self.wants.is_empty() || now < self.due {
            return None;
        }
        let every = SECOND_NS / u64::from(self.fps());
        if may < 0.0 {
            self.held_back = true;
            return None;
        }
        // One late evaluation moves no other frame; a longer gap isn't made up.
        self.due = if now - self.due < every { self.due + every } else { now + every };
        if busy {
            self.left_out += 1;
            return None;
        }
        let asked = self.wants.iter().fold((LEAST, LEAST), |most, want| (most.0.max(want.size.0), most.1.max(want.size.1)));
        let mut forms: Vec<Form> = Vec::new();
        for want in &self.wants {
            if !forms.contains(&want.form) {
                forms.push(want.form);
            }
        }
        Some(Frame { size: sized(source, asked), forms, at: now })
    }

    /// A frame went out as `bytes`: who asked for one alone has it.
    pub fn went(&mut self, frame: &Frame, bytes: usize) {
        self.wants.retain(|want| want.until.is_some() || want.asked > frame.at || !frame.forms.contains(&want.form));
        self.may.0 -= bytes as f64;
        self.held_back = self.may.0 < 0.0 && self.held_back;
        self.second.1 += bytes as u64;
        self.sent += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HD: (u32, u32) = (1920, 1080);

    fn ask(format: Format, msex: Msex, size: (u16, u16), fps: u8, seconds: u8) -> StreamAsk {
        StreamAsk { source: 1, msex, format: Some(format), width: size.0, height: size.1, fps, seconds }
    }

    fn jpeg(size: (u16, u16), fps: u8, seconds: u8) -> StreamAsk {
        ask(Format::Jpeg, Msex::V1_2, size, fps, seconds)
    }

    /// The frames of `seconds`, evaluated sixty times in each, of `bytes`.
    fn run(live: &mut Live, from: u64, seconds: u64, bytes: usize) -> Vec<Frame> {
        let mut frames = Vec::new();
        for tick in 0..seconds * 60 {
            let now = from + tick * SECOND_NS / 60;
            live.keep(now, |_| true);
            if let Some(frame) = live.next(HD, false, now) {
                live.went(&frame, bytes);
                frames.push(frame);
            }
        }
        frames
    }

    #[test]
    fn nothing_is_made_while_nobody_asks_and_it_ends_when_the_time_is_over() {
        let mut live = Live::default();
        assert_eq!(run(&mut live, SECOND_NS, 2, 1), []);
        live.ask(1, &jpeg((320, 180), 10, 3), 10 * SECOND_NS);
        let frames = run(&mut live, 10 * SECOND_NS, 6, 1_000);
        assert!((29..=31).contains(&frames.len()), "{}", frames.len());
        assert_eq!((frames[0].size, frames[0].forms.as_slice()), ((320, 180), &[(Format::Jpeg, Msex::V1_2)][..]));
        assert_eq!((live.desks(), live.bytes_a_second), (0, 0));
        // Asked again in time, it goes on.
        for second in 20..25 {
            live.ask(1, &jpeg((320, 180), 10, 2), second * SECOND_NS);
            assert!((9..=11).contains(&run(&mut live, second * SECOND_NS, 1, 1_000).len()));
        }
        assert_eq!(live.desks(), 1);
    }

    #[test]
    fn the_largest_size_and_rate_asked_for_serve_all_and_each_form_once() {
        let mut live = Live::default();
        live.ask(1, &jpeg((160, 90), 5, 9), 0);
        live.ask(2, &ask(Format::Rgb8, Msex::V1_0, (400, 100), 12, 9), 0);
        live.ask(3, &jpeg((100, 300), 1, 9), 0);
        let frames = run(&mut live, 0, 1, 1_000);
        assert!((11..=13).contains(&frames.len()), "{}", frames.len());
        assert_eq!(frames[0].size, (534, 300));
        assert_eq!(frames[0].forms, [(Format::Jpeg, Msex::V1_2), (Format::Rgb8, Msex::V1_0)]);
        assert_eq!(live.desks(), 3);
        live.keep(SECOND_NS, |desk| desk == 1);
        assert_eq!((live.desks(), live.fps()), (1, 5), "the others left");
    }

    #[test]
    fn a_desk_that_asks_for_everything_gets_what_this_server_gives() {
        let mut live = Live::default();
        live.ask(1, &jpeg((65_535, 65_535), 255, 255), 0);
        let frames = run(&mut live, 0, 2, 1_000);
        assert!((29..=31).contains(&frames.len()), "{}", frames.len());
        assert_eq!(frames[0].size, MOST);
        for (source, size) in [((1080, 1920), (202, 360)), ((100, 50), (100, 50)), ((3840, 1080), (640, 180)), ((1, 1), (2, 2))] {
            assert_eq!(sized(source, MOST), size, "{source:?}");
        }
        assert_eq!(sized(HD, (LEAST, LEAST)), (28, 16));
    }

    #[test]
    fn one_frame_asked_for_is_one_frame() {
        let mut live = Live::default();
        live.ask(1, &jpeg((320, 180), 15, 0), 0);
        assert_eq!(run(&mut live, 0, 1, 1_000).len(), 1);
        assert_eq!(live.desks(), 0);
        // One asked for while another desk's is on its way waits for the next.
        live.ask(1, &jpeg((320, 180), 15, 5), SECOND_NS);
        let frame = live.next(HD, false, SECOND_NS).unwrap();
        live.ask(2, &jpeg((320, 180), 15, 0), SECOND_NS + 1);
        live.went(&frame, 1);
        assert_eq!(live.desks(), 2);
        assert!(!run(&mut live, SECOND_NS + 2, 1, 1).is_empty());
        assert_eq!(live.desks(), 1);
    }

    #[test]
    fn a_frame_due_while_the_last_is_being_made_is_left_out_and_counted() {
        let mut live = Live::default();
        live.ask(1, &jpeg((320, 180), 10, 9), 0);
        assert!(live.next(HD, false, 0).is_some());
        assert!(live.next(HD, true, 50_000_000).is_none());
        assert_eq!(live.left_out, 0, "none was due");
        assert!(live.next(HD, true, 100_000_000).is_none());
        assert_eq!(live.left_out, 1);
        assert!(live.next(HD, false, 150_000_000).is_none(), "the next comes at its own time");
        assert!(live.next(HD, false, 200_000_000).is_some());
    }

    #[test]
    fn no_more_goes_out_than_its_share_of_the_network() {
        let mut live = Live::default();
        live.ask(1, &jpeg((640, 360), 15, 60), 0);
        let each = 4 * 65_000;
        let sent = run(&mut live, 0, 10, each).len() * each;
        assert!(sent as f64 <= 10.0 * MOST_BYTES + MOST_BYTES / 4.0 + each as f64, "{sent}");
        assert!(sent as f64 >= 9.0 * MOST_BYTES, "{sent}");
        assert!(live.held_back && live.bytes_a_second > 0);
        live.stop();
        assert_eq!((live.desks(), live.held_back, live.bytes_a_second), (0, false, 0));
    }
}
