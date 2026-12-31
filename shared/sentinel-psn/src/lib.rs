//! PosiStageNet 2, the protocol tracking systems send performers' positions
//! by: its packets ([`packet`]), what a listener holds
//! of the systems it hears ([`receive`]), the buffer the trackers travel
//! in between nodes ([`record`]) and how a node reads it ([`link`]).
//!
//! Written from the published protocol description, v2.03 of 2019-09-09.

pub mod link;
pub mod packet;
pub mod receive;
pub mod record;

/// PSN's own group and port.
pub const GROUP: &str = "236.10.10.10";
pub const PORT: u16 = 56565;

/// The fields a tracker's packet may carry, one bit each, in PSN's order.
pub mod field {
    pub const POSITION: u32 = 1;
    pub const SPEED: u32 = 1 << 1;
    pub const ORIENTATION: u32 = 1 << 2;
    pub const VALIDITY: u32 = 1 << 3;
    pub const ACCELERATION: u32 = 1 << 4;
    pub const TARGET: u32 = 1 << 5;
    pub const TIME: u32 = 1 << 6;
    /// Set in every row that holds a tracker, whatever its packet carried.
    pub const HERE: u32 = 1 << 31;
}

/// How far from the origin a position may lie, in metres. One further out is
/// a fault of its sender, and would throw a light or a camera out of reach.
pub const FARTHEST: f32 = 100_000.0;

/// One tracker as a packet carries it, in PSN's units: metres, metres a
/// second, metres a second squared, and an axis whose length is the turn in
/// radians. What `fields` lacks reads 0.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Tracker {
    pub id: u16,
    pub fields: u32,
    pub position: [f32; 3],
    pub speed: [f32; 3],
    pub orientation: [f32; 3],
    pub validity: f32,
    pub acceleration: [f32; 3],
    pub target: [f32; 3],
    /// Microseconds since its system started.
    pub time: u64,
}

impl Tracker {
    /// Itself without what no reader could use: a field that isn't a finite
    /// number, and a place farther out than [`FARTHEST`].
    pub fn sound(mut self) -> Self {
        let finite = |value: &[f32; 3]| value.iter().all(|part| part.is_finite());
        let near = |value: &[f32; 3]| value.iter().all(|part| part.abs() <= FARTHEST);
        for (bit, value, good) in [
            (field::POSITION, &mut self.position, near as fn(&[f32; 3]) -> bool),
            (field::SPEED, &mut self.speed, finite),
            (field::ORIENTATION, &mut self.orientation, finite),
            (field::ACCELERATION, &mut self.acceleration, finite),
            (field::TARGET, &mut self.target, near),
        ] {
            if !good(value) {
                self.fields &= !bit;
            }
            if self.fields & bit == 0 {
                *value = [0.0; 3];
            }
        }
        if !self.validity.is_finite() {
            self.fields &= !field::VALIDITY;
        }
        if self.fields & field::VALIDITY == 0 {
            self.validity = 0.0;
        }
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_value_no_reader_could_use_loses_its_bit_and_reads_zero() {
        let all = field::POSITION | field::SPEED | field::ORIENTATION | field::VALIDITY | field::ACCELERATION | field::TARGET;
        let good = Tracker {
            fields: all,
            position: [1.0, 2.0, -FARTHEST],
            speed: [1.0; 3],
            orientation: [2.0; 3],
            validity: 0.5,
            acceleration: [3.0; 3],
            target: [4.0; 3],
            ..Tracker::default()
        };
        assert_eq!(good.sound(), good, "at the limit and finite, nothing is left out");
        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, FARTHEST * 1.01] {
            let sound = Tracker { position: [0.0, bad, 0.0], target: [bad, 0.0, 0.0], ..good }.sound();
            assert_eq!(sound.fields, all & !(field::POSITION | field::TARGET), "{bad}");
            assert_eq!((sound.position, sound.target), ([0.0; 3], [0.0; 3]), "{bad}");
            assert_eq!(sound.speed, good.speed, "{bad}");
        }
        let sound = Tracker {
            speed: [f32::NAN; 3],
            orientation: [0.0, f32::INFINITY, 0.0],
            validity: f32::NAN,
            acceleration: [f32::NEG_INFINITY; 3],
            ..good
        }
        .sound();
        assert_eq!(sound.fields, field::POSITION | field::TARGET);
        assert_eq!((sound.speed, sound.orientation, sound.validity, sound.acceleration), ([0.0; 3], [0.0; 3], 0.0, [0.0; 3]));
    }
}
