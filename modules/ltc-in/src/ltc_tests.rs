//! Every signal here is written by `Tape`, from the standard's text and not from the decoder.

use super::*;

/// Writes linear timecode as sound.
struct Tape {
    sample_rate: f64,
    /// Real seconds a word.
    word: f64,
    high: bool,
    level: f32,
    at: f64,
    out: Vec<f32>,
}

impl Tape {
    fn new(sample_rate: u32, frames_a_second: f64) -> Self {
        Self { sample_rate: f64::from(sample_rate), word: 1.0 / frames_a_second, high: false, level: 0.5, at: 0.0, out: Vec::new() }
    }

    fn turn(&mut self, seconds: f64) {
        self.at += seconds * self.sample_rate;
        let value = if self.high { self.level } else { -self.level };
        self.out.resize(self.at as usize, value);
    }

    fn write(&mut self, label: Label, drop: bool) {
        let mut bits = [false; 80];
        let mut digit = |first: usize, wide: usize, value: u8| (0..wide).for_each(|i| bits[first + i] = value >> i & 1 == 1);
        for (first, value, tens) in [(0, label.frames, 2), (16, label.seconds, 3), (32, label.minutes, 3), (48, label.hours, 2)] {
            digit(first, 4, value % 10);
            digit(first + 8, tens, value / 10);
        }
        bits[10] = drop;
        for (i, bit) in "0011111111111101".bytes().enumerate() {
            bits[64 + i] = bit == b'1';
        }
        for bit in bits {
            self.high = !self.high;
            if bit {
                self.turn(self.word / 160.0);
                self.high = !self.high;
                self.turn(self.word / 160.0);
            } else {
                self.turn(self.word / 80.0);
            }
        }
    }

    /// `count` frames from `from` on, at `base` frames a labelled second.
    fn run(&mut self, from: Label, count: usize, base: u8, drop: bool) -> Vec<Label> {
        let mut label = from;
        let mut said = Vec::new();
        for _ in 0..count {
            self.write(label, drop);
            said.push(label);
            label.frames += 1;
            if label.frames == base {
                (label.frames, label.seconds) = (0, label.seconds + 1);
            }
            if label.seconds == 60 {
                (label.seconds, label.minutes) = (0, label.minutes + 1);
                if drop && label.minutes % 10 != 0 {
                    label.frames = 2;
                }
            }
        }
        // The change of sign that ends the last bit.
        self.high = !self.high;
        self.turn(self.word / 80.0);
        said
    }
}

const FROM: Label = Label { hours: 1, minutes: 2, seconds: 3, frames: 0 };

fn heard(sound: &[f32], sample_rate: u32) -> Vec<Heard> {
    let (mut decoder, mut heard) = (Decoder::default(), Vec::new());
    // In windows of an uneven size, as evaluations read them.
    let (mut start, mut sizes) = (0, [800, 1, 733, 1600, 97].into_iter().cycle());
    while start < sound.len() {
        let end = (start + sizes.next().unwrap()).min(sound.len());
        decoder.read(sound[start..end].iter().copied(), 7000 + start as u64, sample_rate, &mut heard);
        start = end;
    }
    heard
}

/// Every word after the first two, in order.
fn follows(heard: &[Heard], said: &[Label], lost: usize) {
    let labels: Vec<_> = heard.iter().map(|heard| heard.label).collect();
    assert!(labels.len() + lost >= said.len(), "{} of {} words", labels.len(), said.len());
    assert_eq!(labels, said[said.len() - labels.len()..], "in order, to the last");
}

#[test]
fn each_rate_is_read_at_each_sample_rate() {
    for sample_rate in [44_100, 48_000, 96_000] {
        for (fps, base, drop, rate) in [
            (24.0, 24, false, Rate::Fps24),
            (25.0, 25, false, Rate::Fps25),
            (30_000.0 / 1001.0, 30, true, Rate::Fps2997Drop),
            (30.0, 30, false, Rate::Fps30),
        ] {
            let mut tape = Tape::new(sample_rate, fps);
            let said = tape.run(FROM, 80, base, drop);
            let heard = heard(&tape.out, sample_rate);
            follows(&heard, &said, 2);
            assert!(heard.iter().all(|heard| heard.rate == rate), "{rate:?} at {sample_rate}: {:?}", heard.iter().map(|h| h.rate).collect::<Vec<_>>());
        }
    }
}

/// The moment a word ended is right to a sample, and the words' distance is a frame.
#[test]
fn a_word_is_placed_where_it_ended() {
    let mut tape = Tape::new(48_000, 25.0);
    let said = tape.run(FROM, 50, 25, false);
    let heard = heard(&tape.out, 48_000);
    for heard in &heard {
        let frame = said.iter().position(|label| *label == heard.label).unwrap() as f64;
        let ended = 7000.0 + (frame + 1.0) * 1920.0;
        assert!((heard.ended - ended).abs() <= 1.0, "{:?}: {} for {ended}", heard.label, heard.ended);
    }
}

#[test]
fn either_polarity_and_a_quiet_line_read_the_same() {
    let mut tape = Tape::new(48_000, 25.0);
    let said = tape.run(FROM, 40, 25, false);
    let turned: Vec<_> = tape.out.iter().map(|x| -x).collect();
    let quiet: Vec<_> = tape.out.iter().map(|x| x * 0.04).collect();
    follows(&heard(&turned, 48_000), &said, 2);
    follows(&heard(&quiet, 48_000), &said, 2);
}

/// Half and double speed, whose rate is still the one its labels count.
#[test]
fn half_and_double_speed_keep_their_rate() {
    for speed in [0.5, 0.8, 1.25, 2.0] {
        let mut tape = Tape::new(48_000, 25.0 * speed);
        let said = tape.run(FROM, 120, 25, false);
        let heard = heard(&tape.out, 48_000);
        follows(&heard, &said, 2);
        assert!(heard.iter().skip(60).all(|heard| heard.rate == Rate::Fps25), "at {speed}");
    }
}

/// A machine that comes up to speed within a second.
#[test]
fn a_changing_speed_is_followed() {
    let mut tape = Tape::new(48_000, 25.0);
    let mut said = Vec::new();
    for step in 0..100u8 {
        tape.word = 1.0 / (25.0 * (1.0 + 0.2 * f64::from(step) / 100.0));
        let label = Label { frames: step % 25, seconds: 3 + step / 25, ..FROM };
        tape.write(label, false);
        said.push(label);
    }
    tape.high = !tape.high;
    tape.turn(0.001);
    follows(&heard(&tape.out, 48_000), &said, 2);
}

/// A line's hiss at a tenth of the level, and a hum under it.
#[test]
fn hiss_and_hum_lose_no_word() {
    let mut tape = Tape::new(48_000, 25.0);
    let said = tape.run(FROM, 100, 25, false);
    let mut seed = 1u32;
    for (i, x) in tape.out.iter_mut().enumerate() {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        *x += 0.05 * (seed as f32 / u32::MAX as f32 * 2.0 - 1.0) + 0.03 * (i as f32 * 50.0 * std::f32::consts::TAU / 48_000.0).sin();
    }
    follows(&heard(&tape.out, 48_000), &said, 2);
}

/// Sound that is no timecode names no time.
#[test]
fn noise_a_tone_and_silence_say_nothing() {
    let mut seed = 7u32;
    let noise: Vec<_> = (0..480_000)
        .map(|_| {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed as f32 / u32::MAX as f32 * 2.0 - 1.0
        })
        .collect();
    let tone: Vec<_> = (0..480_000).map(|i| (i as f32 * 1000.0 * std::f32::consts::TAU / 48_000.0).sin()).collect();
    assert_eq!(heard(&noise, 48_000), []);
    assert_eq!(heard(&tone, 48_000), []);
    assert_eq!(heard(&[0.0; 48_000], 48_000), []);
}

/// Frames the host skipped: the word they were in is lost, no wrong one is made of its parts, and the next are placed.
#[test]
fn a_hole_in_the_sound_costs_the_words_beside_it() {
    let mut tape = Tape::new(48_000, 25.0);
    let said = tape.run(FROM, 60, 25, false);
    let (mut decoder, mut heard) = (Decoder::default(), Vec::new());
    let (cut, on) = (25 * 1920 + 700, 27 * 1920 + 300);
    decoder.read(tape.out[..cut].iter().copied(), 0, 48_000, &mut heard);
    let before = heard.len();
    decoder.read(tape.out[on..].iter().copied(), on as u64, 48_000, &mut heard);
    assert!(heard.iter().all(|heard| said.contains(&heard.label)));
    assert_eq!(heard[before - 1].label, said[24]);
    let after = heard[before];
    let frame = said.iter().position(|label| *label == after.label).unwrap();
    assert!((28..=30).contains(&frame), "the first after it is frame {frame}");
    assert!((after.ended - (frame as f64 + 1.0) * 1920.0).abs() <= 1.0, "{after:?}");
    assert_eq!(heard.last().unwrap().label, *said.last().unwrap());
}

/// Around the floor, on a line with noise of its own, a word is read right or not at all; under it there is none. A floor that
/// was also the threshold gave labels nobody had sent, just where a signal's peaks touched it.
#[test]
fn at_the_floor_a_word_is_right_or_none() {
    let mut tape = Tape::new(48_000, 25.0);
    let said = tape.run(FROM, 100, 25, false);
    let mut random = 1_u32;
    let mut noise = || {
        random = random.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (random >> 8) as f32 / 8_388_608.0 - 1.0
    };
    let mut whole = 0;
    for step in 0..80 {
        // From -42 dBFS to -61.75, the noise 12 dB below.
        let peak = 10_f32.powf((-42.0 - 0.25 * step as f32) / 20.0);
        let line: Vec<_> = tape.out.iter().map(|x| peak * (2.0 * x + 0.25 * noise())).collect();
        let heard = heard(&line, 48_000);
        for heard in &heard {
            let frame = said.iter().position(|label| *label == heard.label).unwrap_or_else(|| panic!("{:?} was never sent, at step {step}", heard.label));
            assert!((heard.ended - 7000.0 - (frame as f64 + 1.0) * 1920.0).abs() < 48.0, "{:?} at {}, at step {step}", heard.label, heard.ended);
        }
        whole += usize::from(heard.len() >= said.len() - 2);
        assert!(peak * 1.25 >= FLOOR || heard.is_empty(), "under the floor, at step {step}");
    }
    assert!(whole >= 47, "{whole} of the levels are read whole");
}

/// Sound a node here renders reaches its listener before it is played: each word is given at its own moment, none before it and
/// none lost, in the order they were sent.
#[test]
fn a_word_read_ahead_waits_for_the_moment_it_is_heard() {
    let label = |frames| Heard { label: Label { frames, ..FROM }, rate: Rate::Fps25, ended: 0.0 };
    let mut waiting = Waiting::default();
    waiting.put(label(1), 40);
    waiting.put(label(2), 80);
    // The device's clock says its place in steps: a word never comes before the one it follows.
    waiting.put(label(3), 79);
    assert_eq!(waiting.take(39), None);
    assert_eq!(waiting.take(41), Some((label(1), 40)));
    assert_eq!(waiting.take(79), None);
    assert_eq!([waiting.take(90), waiting.take(90), waiting.take(90)], [Some((label(2), 80)), Some((label(3), 80)), None]);
}
