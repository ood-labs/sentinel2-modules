//! The looks this server lists: their names, their pictures and how both are
//! kept with the project. A look's number is the Switcher's own, and the DMX
//! value that picks it.
//!
//! They are the node's own state, as long as the pictures in it. Each look
//! keeps a serial that grows with every change of its name or picture, so a
//! desk that has seen it before knows whether what it kept is still so.

use crate::wire::{Element, OnAir};

/// The looks one server lists at most: a Switcher's inputs.
pub const MOST: usize = 64;
/// The longest JPEG a look keeps, so that a project grows by seven tenths
/// of a megabyte at most, with all 64.
pub const MOST_JPEG: usize = 8160;
/// A kept look's head: its number, its serial, its name's mark and its
/// JPEG's length.
const HEAD: usize = 16;
const MARK: &[u8; 4] = b"CIT1";
/// How long a look stands on air with no fade before it is pictured.
const SETTLED_NS: u64 = 1_000_000_000;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Look {
    serial: u32,
    /// Which name the serial stands for.
    named: u32,
    jpeg: Vec<u8>,
}

/// FNV-1a over a name's bytes: it tells two names apart, no more.
fn mark_of(name: &str) -> u32 {
    name.bytes().fold(0x811c_9dc5, |hash, byte| (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193))
}

/// A state is read by the host as JSON at every evaluation, so the shelf's
/// bytes are one JSON string, in base64.
const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

fn lettered(bytes: &[u8]) -> Vec<u8> {
    let mut text = Vec::with_capacity(bytes.len().div_ceil(3) * 4 + 2);
    text.push(b'"');
    for three in bytes.chunks(3) {
        let word = three.iter().enumerate().fold(0_u32, |word, (at, byte)| word | u32::from(*byte) << (16 - 8 * at));
        text.extend((0..=three.len()).map(|at| LETTERS[(word >> (18 - 6 * at)) as usize & 63]));
    }
    text.push(b'"');
    text
}

/// The bytes of such a string, up to the first letter that is none.
fn unlettered(text: &[u8]) -> Vec<u8> {
    let text = text.strip_prefix(b"\"").unwrap_or_default();
    let mut bytes = Vec::with_capacity(text.len() / 4 * 3);
    let (mut word, mut bits) = (0_u32, 0);
    for letter in text {
        let Some(six) = LETTERS.iter().position(|one| one == letter) else { break };
        word = word << 6 | six as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            bytes.push((word >> bits) as u8);
        }
    }
    bytes
}

/// What a desk is told after a change.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Change {
    pub looks: Vec<u8>,
    pub count: bool,
}

impl Change {
    pub fn is_none(&self) -> bool {
        self.looks.is_empty() && !self.count
    }
}

pub struct Shelf {
    looks: Vec<Look>,
    names: Vec<String>,
    /// How many looks are listed.
    count: usize,
    /// Grows with every change of any look and of their count.
    serial: u32,
    /// The state as the project keeps it.
    kept: Vec<u8>,
}

impl Default for Shelf {
    fn default() -> Self {
        Self { looks: vec![Look::default(); MOST], names: Vec::new(), count: 0, serial: 0, kept: Vec::new() }
    }
}

impl Shelf {
    /// The shelf as the project kept it, up to the first thing in it that is
    /// not this module's.
    pub fn read(state: &[u8]) -> Self {
        let mut shelf = Self { kept: state.to_vec(), ..Self::default() };
        let bytes = unlettered(state);
        let word = |bytes: &[u8], at: usize| u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]]);
        let Some(mut rest) = bytes.strip_prefix(MARK).filter(|rest| rest.len() >= 8) else { return shelf };
        shelf.serial = word(rest, 0);
        shelf.count = (word(rest, 4) as usize).min(MOST);
        rest = &rest[8..];
        while rest.len() >= HEAD {
            let (index, length) = (word(rest, 0) as usize, word(rest, 12) as usize);
            if index >= MOST || length > MOST_JPEG || rest.len() < HEAD + length {
                break;
            }
            shelf.looks[index] = Look { serial: word(rest, 4), named: word(rest, 8), jpeg: rest[HEAD..HEAD + length].to_vec() };
            rest = &rest[HEAD + length..];
        }
        shelf
    }

    /// The state the project keeps.
    pub fn kept(&self) -> &[u8] {
        &self.kept
    }

    fn keep(&mut self) {
        let mut bytes = MARK.to_vec();
        for word in [self.serial, self.count as u32] {
            bytes.extend_from_slice(&word.to_le_bytes());
        }
        for (index, look) in self.looks.iter().enumerate().filter(|(_, look)| look.serial != 0) {
            for word in [index as u32, look.serial, look.named, look.jpeg.len() as u32] {
                bytes.extend_from_slice(&word.to_le_bytes());
            }
            bytes.extend_from_slice(&look.jpeg);
        }
        self.kept = lettered(&bytes);
    }

    /// Lists the looks: those a person named, those pictured, and `on_air`.
    /// Answers what a desk has to be told.
    pub fn list(&mut self, names: &[String], on_air: Option<u8>) -> Change {
        let pictured = self.looks.iter().rposition(|look| !look.jpeg.is_empty()).map_or(0, |index| index + 1);
        let count = names.len().max(pictured).max(on_air.map_or(0, |number| usize::from(number) + 1)).clamp(1, MOST);
        let names: Vec<String> = (0..count)
            .map(|index| match names.get(index).map(|name| name.trim()) {
                Some(name) if !name.is_empty() => name.to_string(),
                _ => format!("Look {index}"),
            })
            .collect();
        let mut change = Change { looks: Vec::new(), count: count != self.count };
        for (index, name) in names.iter().enumerate() {
            let named = mark_of(name);
            if self.looks[index].named != named {
                self.looks[index].named = named;
                self.touch(index, &mut change);
            }
        }
        self.names = names;
        self.count = count;
        self.settle(&change);
        change
    }

    fn touch(&mut self, index: usize, change: &mut Change) {
        self.looks[index].serial = self.looks[index].serial.wrapping_add(1);
        change.looks.push(index as u8);
    }

    fn settle(&mut self, change: &Change) {
        if !change.is_none() {
            self.serial = self.serial.wrapping_add(1);
            self.keep();
        }
    }

    /// Keeps `jpeg` as look `number`'s picture; an empty one takes it away.
    pub fn picture(&mut self, number: u8, jpeg: Vec<u8>) -> Change {
        let mut change = Change::default();
        let index = usize::from(number);
        if index < MOST && jpeg.len() <= MOST_JPEG && self.looks[index].jpeg != jpeg {
            self.looks[index].jpeg = jpeg;
            self.touch(index, &mut change);
            self.settle(&change);
        }
        change
    }

    pub fn forget(&mut self) -> Change {
        let mut change = Change::default();
        for index in 0..MOST {
            if !std::mem::take(&mut self.looks[index].jpeg).is_empty() {
                self.touch(index, &mut change);
            }
        }
        self.settle(&change);
        change
    }

    pub fn count(&self) -> usize {
        self.count
    }

    pub fn pictures(&self) -> usize {
        self.looks.iter().filter(|look| !look.jpeg.is_empty()).count()
    }

    pub fn serial(&self) -> u32 {
        self.serial
    }

    pub fn jpeg(&self, number: u8) -> Option<&[u8]> {
        self.looks.get(usize::from(number)).map(|look| look.jpeg.as_slice()).filter(|jpeg| !jpeg.is_empty())
    }

    /// A look's serial; none for a number that is not listed.
    pub fn serial_of(&self, number: u8) -> Option<u32> {
        (usize::from(number) < self.count).then(|| self.looks[usize::from(number)].serial)
    }

    /// The first look with a picture stands for the folder.
    pub fn cover(&self) -> u8 {
        self.looks.iter().take(self.count).position(|look| !look.jpeg.is_empty()).unwrap_or(0) as u8
    }

    /// The looks asked for, all where none is named; a number that is not
    /// listed is left out.
    pub fn elements(&self, numbers: &[u8], size: (u16, u16)) -> Vec<Element> {
        self.asked(numbers)
            .into_iter()
            .map(|number| Element { number, name: self.name(number), serial: self.looks[usize::from(number)].serial, size })
            .collect()
    }

    pub fn asked(&self, numbers: &[u8]) -> Vec<u8> {
        if numbers.is_empty() {
            return (0..self.count as u8).collect();
        }
        numbers.iter().copied().filter(|number| usize::from(*number) < self.count).collect()
    }

    fn name(&self, number: u8) -> String {
        self.names.get(usize::from(number)).cloned().unwrap_or_default()
    }

    pub fn on_air(&self, number: Option<u8>) -> OnAir {
        let listed = number.filter(|number| usize::from(*number) < self.count);
        listed.map_or_else(OnAir::default, |number| OnAir { number, name: self.name(number), playing: true })
    }
}

/// Which input a Switcher's `std.transition.to` names: `input_5` is look 5.
/// A collected look has no number a DMX channel can say, so it is none here.
pub fn look_number(name: &str) -> Option<u8> {
    name.strip_prefix("input_")?.parse().ok().filter(|number| usize::from(*number) < MOST)
}

/// Watches what is on air and says when a look is to be pictured: a second
/// after it settled, if it has no picture yet, or as soon as it stands with
/// no fade once a person asked.
#[derive(Default)]
pub struct Watch {
    standing: Option<(u8, u64)>,
    asked: bool,
}

impl Watch {
    pub fn ask(&mut self) {
        self.asked = true;
    }

    /// `on_air` with no fade in progress, or none.
    pub fn due(&mut self, on_air: Option<u8>, shelf: &Shelf, now: u64) -> Option<u8> {
        let Some(number) = on_air else {
            self.standing = None;
            return None;
        };
        let since = match self.standing {
            Some((standing, since)) if standing == number => since,
            _ => now,
        };
        self.standing = Some((number, since));
        let settled = now.saturating_sub(since) >= SETTLED_NS && shelf.jpeg(number).is_none();
        (std::mem::take(&mut self.asked) || settled).then_some(number)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| name.to_string()).collect()
    }

    #[test]
    fn looks_names_pictures_and_serials_are_kept_with_the_project() {
        let mut shelf = Shelf::read(b"null");
        assert_eq!(shelf.list(&names(&["Sky", ""]), None), Change { looks: vec![0, 1], count: true });
        assert_eq!(shelf.picture(1, vec![7; 5]).looks, [1]);
        assert_eq!(shelf.picture(5, vec![9; MOST_JPEG]).looks, [5]);
        assert_eq!(shelf.list(&names(&["Sky", ""]), None), Change { looks: vec![2, 3, 4, 5], count: true });
        assert!(shelf.kept().len() < MOST_JPEG * 4 / 3 + 200, "it is as long as what it keeps");

        let mut again = Shelf::read(shelf.kept());
        assert!(again.list(&names(&["Sky", ""]), None).is_none(), "nothing changed, so no desk is told");
        assert_eq!(again.kept(), shelf.kept());
        assert_eq!((again.count(), again.pictures(), again.serial()), (6, 2, shelf.serial()));
        assert_eq!(again.jpeg(5), Some(&[9; MOST_JPEG][..]));
        assert_eq!(again.elements(&[], (4, 2)), shelf.elements(&[], (4, 2)));
        assert_eq!(again.elements(&[1, 99, 0], (4, 2)).iter().map(|look| look.name.as_str()).collect::<Vec<_>>(), ["Look 1", "Sky"]);
    }

    #[test]
    fn a_serial_grows_with_a_name_and_a_picture_and_with_nothing_else() {
        let mut shelf = Shelf::default();
        shelf.list(&names(&["A", "B"]), None);
        let before = (shelf.serial(), shelf.serial_of(0), shelf.serial_of(1));
        assert_eq!(shelf.list(&names(&["A", "C"]), None), Change { looks: vec![1], count: false });
        assert_eq!((shelf.serial(), shelf.serial_of(0), shelf.serial_of(1)), (before.0 + 1, before.1, before.2.map(|serial| serial + 1)));
        shelf.picture(0, vec![1]);
        assert!(shelf.picture(0, vec![1]).is_none(), "the same picture is no change");
        assert_eq!(shelf.forget().looks, [0]);
        assert!(shelf.forget().is_none());
    }

    #[test]
    fn a_look_on_air_is_listed_though_nobody_named_it() {
        let mut shelf = Shelf::default();
        shelf.list(&[], Some(3));
        assert_eq!(shelf.count(), 4);
        assert_eq!(shelf.on_air(Some(3)), OnAir { number: 3, name: "Look 3".into(), playing: true });
        assert_eq!(shelf.on_air(Some(9)), OnAir::default());
        shelf.list(&vec![String::new(); 200], None);
        assert_eq!(shelf.count(), MOST);
    }

    #[test]
    fn bytes_that_are_not_this_modules_are_an_empty_shelf() {
        let mut shelf = Shelf::default();
        shelf.list(&names(&["A"]), None);
        shelf.picture(0, vec![1; 9]);
        let whole = shelf.kept();
        assert!(serde_json::from_slice::<serde_json::Value>(whole).is_ok_and(|state| state.is_string()), "the host reads a state as JSON");
        for length in 0..whole.len() - 1 {
            assert_eq!(Shelf::read(&whole[..length]).pictures(), 0, "{length}");
        }
        let bytes = unlettered(whole);
        assert_eq!(lettered(&bytes), whole);
        for bytes in [vec![0xff; 4096], vec![1; 100], [&bytes[..], &[0xff; 40]].concat()] {
            assert!(Shelf::read(&lettered(&bytes)).pictures() <= 1);
        }
        let most = (0..MOST).fold(Shelf::default(), |mut shelf, look| {
            shelf.picture(look as u8, vec![look as u8 + 1; MOST_JPEG]);
            shelf
        });
        assert!(most.kept().len() <= 700_000, "seven tenths of a megabyte at most");
        assert_eq!(Shelf::read(most.kept()).pictures(), MOST);
    }

    #[test]
    fn a_look_is_pictured_once_after_it_settled_and_again_when_asked() {
        let (mut shelf, mut watch) = (Shelf::default(), Watch::default());
        assert_eq!(watch.due(Some(2), &shelf, 5), None);
        assert_eq!(watch.due(Some(2), &shelf, 5 + SETTLED_NS - 1), None);
        assert_eq!(watch.due(Some(2), &shelf, 5 + SETTLED_NS), Some(2));
        shelf.picture(2, vec![1]);
        assert_eq!(watch.due(Some(2), &shelf, 9 * SETTLED_NS), None, "it has one");
        watch.ask();
        assert_eq!(watch.due(None, &shelf, 10 * SETTLED_NS), None, "in a fade it waits");
        assert_eq!(watch.due(Some(2), &shelf, 11 * SETTLED_NS), Some(2));
        assert_eq!(watch.due(Some(3), &shelf, 12 * SETTLED_NS), None, "another look starts its second anew");
        assert_eq!(watch.due(Some(2), &shelf, 13 * SETTLED_NS), None);
    }

    #[test]
    fn a_switchers_input_is_the_look_of_its_number() {
        assert_eq!(look_number("input_0"), Some(0));
        assert_eq!(look_number("input_63"), Some(63));
        for name in ["input_64", "input_", "looks__Fractal_1", "snapshot", ""] {
            assert_eq!(look_number(name), None, "{name}");
        }
    }
}
