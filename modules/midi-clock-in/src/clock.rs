//! MIDI clock as the MIDI 1.0 specification writes it, read from a port's messages.
//!
//! A device sends 24 timing clocks (`F8`) a quarter note, many of them also while their music stands. Start (`FA`) begins
//! at the next clock, Continue (`FB`) goes on at the next clock from the song position (`F2 low high`, in sixteenths of
//! six clocks), and Stop (`FC`) stands. A clock says nothing of its place, so until one of these came nobody knows it.

/// Timing clocks to a quarter note.
const A_QUARTER: f64 = 24.0;
/// Timing clocks to a sixteenth, a song position's unit.
const A_SIXTEENTH: i64 = 6;

/// What a device has counted at one moment, in quarter notes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Counted {
    /// Every clock so far, whether its music ran or stood.
    pub count: f64,
    /// Where its music is, once it said.
    pub place: Option<f64>,
    pub running: bool,
}

/// One device's clock.
#[derive(Debug, Clone, Copy, Default)]
pub struct Clock {
    count: u64,
    /// Where the music is, and where the next clock finds it, in clocks.
    place: Option<i64>,
    next: Option<i64>,
    /// None until a Start, a Continue, a Stop or a song position.
    running: Option<bool>,
}

impl Clock {
    /// Reads one message; what it leaves the device at, where it says a new thing of it now. A Start and a Continue say
    /// theirs at the clock after them.
    pub fn read(&mut self, bytes: &[u8]) -> Option<Counted> {
        match *bytes {
            [0xf8] => {
                self.count += 1;
                if self.running != Some(false) {
                    self.place = self.next;
                    self.next = self.next.map(|next| next + 1);
                }
            }
            [0xfa] => {
                (self.running, self.next) = (Some(true), Some(0));
                return None;
            }
            [0xfb] => {
                self.running = Some(true);
                return None;
            }
            [0xfc] => self.running = Some(false),
            [0xf2, low, high] => {
                let place = (i64::from(low & 0x7f) | i64::from(high & 0x7f) << 7) * A_SIXTEENTH;
                self.next = Some(place);
                if self.running == Some(true) {
                    return None;
                }
                (self.running, self.place) = (Some(false), Some(place));
            }
            _ => return None,
        }
        Some(self.counted())
    }

    /// Another device's clock from here on: its place is not known, and what was counted stands, since a count never
    /// falls.
    pub fn another(&mut self) {
        *self = Self { count: self.count, ..Self::default() };
    }

    /// Whether its music plays, as far as it said.
    pub fn playing(&self) -> Option<bool> {
        self.running
    }

    fn counted(&self) -> Counted {
        Counted {
            count: self.count as f64 / A_QUARTER,
            place: self.place.map(|place| place as f64 / A_QUARTER),
            running: self.running != Some(false),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PULSE: &[u8] = &[0xf8];

    fn pulses(clock: &mut Clock, count: usize) -> Counted {
        (0..count).map(|_| clock.read(PULSE).unwrap()).last().unwrap()
    }

    fn at(count: f64, place: Option<f64>, running: bool) -> Option<Counted> {
        Some(Counted { count, place, running })
    }

    #[test]
    fn a_clock_alone_gives_no_place() {
        let mut clock = Clock::default();
        assert_eq!(Some(pulses(&mut clock, 48)), at(2.0, None, true));
        assert_eq!(clock.playing(), None);
        assert_eq!(clock.read(&[0xfc]), at(2.0, None, false));
        assert_eq!(clock.read(&[0xfb]), None);
        assert_eq!(Some(pulses(&mut clock, 24)), at(3.0, None, true), "it goes on from a place nobody was told");
    }

    /// The first clock after Start is beat 0; it stands on the beat reached, and Continue takes the clock after it.
    #[test]
    fn start_stop_and_continue() {
        let mut clock = Clock::default();
        pulses(&mut clock, 24);
        assert_eq!(clock.read(&[0xfa]), None);
        assert_eq!(clock.read(PULSE), at(25.0 / 24.0, Some(0.0), true));
        assert_eq!(Some(pulses(&mut clock, 48)), at(73.0 / 24.0, Some(2.0), true));
        assert_eq!(clock.read(&[0xfc]), at(73.0 / 24.0, Some(2.0), false));
        assert_eq!(Some(pulses(&mut clock, 23)), at(4.0, Some(2.0), false), "it counts on while it stands");
        clock.read(&[0xfb]);
        assert_eq!(clock.read(PULSE), at(97.0 / 24.0, Some(49.0 / 24.0), true));
        clock.read(&[0xfa]);
        assert_eq!(clock.read(PULSE).unwrap().place, Some(0.0), "a Start while it plays begins anew");
    }

    /// A song position moves it at once while it stands, and at the next clock while it plays. Eight sixteenths are two
    /// quarters.
    #[test]
    fn a_song_position_moves_it() {
        let mut clock = Clock::default();
        assert_eq!(clock.read(&[0xf2, 8, 1]), at(0.0, Some(34.0), false));
        clock.read(&[0xfb]);
        assert_eq!(clock.read(PULSE).unwrap().place, Some(34.0));
        assert_eq!(clock.read(&[0xf2, 0, 0]), None);
        assert_eq!(clock.read(PULSE).unwrap().place, Some(0.0));
    }

    #[test]
    fn another_device_counts_on_and_says_no_place() {
        let mut clock = Clock::default();
        clock.read(&[0xfa]);
        pulses(&mut clock, 24);
        clock.another();
        assert_eq!(clock.read(PULSE), at(25.0 / 24.0, None, true));
    }

    #[test]
    fn a_note_and_a_broken_message_say_nothing() {
        let mut clock = Clock::default();
        for other in [&[0x90, 60, 100][..], &[0xf2, 1], &[0xfe], &[], &[0xf1, 3]] {
            assert_eq!(clock.read(other), None, "{other:?}");
        }
    }
}
