//! Tracker on the public API: one performer of a
//! cabled `trackers` buffer as values. The buffer is read back through the
//! host's buffer transfer (`sentinel_psn::link`), one or two evaluations
//! late.

#[allow(warnings)]
mod bindings;
mod plan;

use std::cell::RefCell;

use bindings::exports::sentinel::lifecycle::lifecycle::Guest;
use bindings::sentinel::buffers::buffers;
use bindings::sentinel::graphics::types::Buffer;
use bindings::sentinel::host0_4_0::buffer_transfer;
use bindings::sentinel::host0_5_0::state_access;
use bindings::sentinel::host0_6_0::parameter_options;
use bindings::sentinel::host0_9_0::control_values;
use bindings::sentinel::state::params;
use bindings::sentinel::state::types::Value;
use sentinel_psn::link::{Link, Linked, Transfer};
use sentinel_psn::record::Row;
use sentinel_psn::{field, Tracker};

pub(crate) const INPUT: &str = "trackers";
/// The words and the list are looked at on one evaluation in this many.
const WORDS_EVERY: u64 = 12;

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

/// Whom it follows: who that is, and where they were last.
#[derive(Default)]
struct Follow {
    id: String,
    name: String,
    /// The newest of each field it has heard.
    last: Tracker,
    heard: bool,
}

impl Follow {
    /// Takes this evaluation's rows. A performer without a position is not
    /// heard: nothing says where they are.
    fn take(&mut self, id: &str, rows: &[Row]) {
        if self.id != id {
            *self = Self { id: id.into(), ..Self::default() };
        }
        let row = rows.iter().find(|row| id.parse() == Ok(row.tracker.id));
        self.heard = row.is_some_and(|row| row.tracker.fields & field::POSITION != 0);
        let Some(row) = row else { return };
        if !row.name.is_empty() {
            self.name.clone_from(&row.name);
        }
        let now = row.tracker;
        for (bit, last, value) in [
            (field::POSITION, &mut self.last.position, now.position),
            (field::SPEED, &mut self.last.speed, now.speed),
            (field::ORIENTATION, &mut self.last.orientation, now.orientation),
        ] {
            if now.fields & bit != 0 {
                *last = value;
                self.last.fields |= bit;
            }
        }
        if now.fields & field::VALIDITY != 0 {
            self.last.validity = now.validity;
            self.last.fields |= field::VALIDITY;
        }
    }

    fn who(&self) -> String {
        if self.name.is_empty() { format!("tracker {}", self.id) } else { format!("{} (tracker {})", self.name, self.id) }
    }

    fn words(&self, rows: Option<&[Row]>) -> String {
        let Some(rows) = rows else { return String::from("Cable PSN In here") };
        let [x, y, z] = self.last.position;
        let known = self.last.fields & field::POSITION != 0;
        match (self.heard, known) {
            (true, _) => format!("{}: {x:.1}, {y:.1}, {z:.1} m", capital(&self.who())),
            (false, true) => format!("Lost {}. The last place is kept: {x:.1}, {y:.1}, {z:.1} m", self.who()),
            (false, false) if rows.is_empty() => format!("Waiting for {}; nobody is heard", self.who()),
            (false, false) if rows.iter().any(|row| self.id.parse() == Ok(row.tracker.id)) => {
                format!("{} sends no position", capital(&self.who()))
            }
            (false, false) => format!("Waiting for {}, who is not among the {} heard", self.who(), rows.len()),
        }
    }
}

fn capital(text: &str) -> String {
    let mut letters = text.chars();
    letters.next().map(|first| first.to_uppercase().chain(letters).collect()).unwrap_or_default()
}

/// Everyone heard, by id, and the one chosen.
fn choices(rows: &[Row], chosen: &str) -> Vec<(String, String)> {
    let mut entries: Vec<(u16, String)> = rows.iter().map(|row| (row.tracker.id, row.name.clone())).collect();
    entries.sort();
    entries.dedup_by_key(|(id, _)| *id);
    let mut entries: Vec<(String, String)> =
        entries.into_iter().map(|(id, name)| (id.to_string(), format!("{id} {name}").trim_end().to_string())).collect();
    if !chosen.is_empty() && !entries.iter().any(|(value, _)| value == chosen) {
        entries.push((chosen.to_string(), format!("{chosen} (not heard)")));
    }
    entries
}

#[derive(Default)]
struct Runtime {
    link: Link,
    follow: Follow,
    options: Vec<(String, String)>,
    message: String,
    error: String,
    late: u64,
    evaluation: u64,
}

fn write(port: &str, components: &[f64]) -> Result<(), String> {
    control_values::write(port, components).map_err(|error| format!("{port}: {}", error.message))
}

impl Runtime {
    fn outputs(&self) -> Result<(), String> {
        let last = &self.follow.last;
        let has = |bit: u32| last.fields & bit != 0;
        if has(field::POSITION) {
            let position = last.position.map(f64::from);
            write("position", &position)?;
            for (port, value) in ["x", "y", "z"].into_iter().zip(position) {
                write(port, &[value])?;
            }
        }
        for (bit, port, value) in [(field::SPEED, "speed", last.speed), (field::ORIENTATION, "orientation", last.orientation)] {
            if has(bit) {
                write(port, &value.map(f64::from))?;
            }
        }
        if has(field::VALIDITY) {
            write("validity", &[f64::from(last.validity)])?;
        }
        write("heard", &[f64::from(u8::from(self.follow.heard))])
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
        let chosen = params::get_text("tracker_id").unwrap_or_default().trim().to_string();
        let rows = self.link.rows();
        self.follow.take(&chosen, rows.unwrap_or_default());
        let error = self.outputs().err().or_else(|| self.link.failure().map(String::from)).unwrap_or_default();
        if error != self.error && state_access::set("status/error", &Value::Text(error.clone())).is_ok() {
            self.error = error;
        }
        if self.evaluation.is_multiple_of(WORDS_EVERY) {
            self.words(&chosen);
        }
        self.evaluation += 1;
    }

    fn words(&mut self, chosen: &str) {
        let rows = self.link.rows();
        let entries = choices(rows.unwrap_or_default(), chosen);
        let message = self.follow.words(rows);
        if entries != self.options {
            let wit: Vec<parameter_options::OptionEntry> = entries
                .iter()
                .map(|(value, label)| parameter_options::OptionEntry { value: value.clone(), label: label.clone() })
                .collect();
            if parameter_options::set_options("tracker_id", &wit).is_ok() {
                self.options = entries;
            }
        }
        if message != self.message && state_access::set("status/message", &Value::Text(message.clone())).is_ok() {
            self.message = message;
        }
        let late = self.link.late();
        if late != self.late && state_access::set("status/late", &Value::Integer(late as i64)).is_ok() {
            self.late = late;
        }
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

    fn row(id: u16, name: &str, fields: u32, x: f32) -> Row {
        Row { tracker: Tracker { id, fields, position: [x, 2.0, 3.0], ..Tracker::default() }, age: 0.0, name: name.into() }
    }

    #[test]
    fn a_lost_performer_keeps_the_last_place_and_the_card_says_lost() {
        let mut follow = Follow::default();
        let rows = [row(1, "Anna", field::POSITION, 1.0), row(2, "", field::POSITION, 9.0)];
        follow.take("1", &rows);
        assert_eq!(follow.words(Some(&rows)), "Anna (tracker 1): 1.0, 2.0, 3.0 m");
        follow.take("1", &rows[1..]);
        assert_eq!((follow.heard, follow.last.position), (false, [1.0, 2.0, 3.0]));
        assert_eq!(follow.words(Some(&rows[1..])), "Lost Anna (tracker 1). The last place is kept: 1.0, 2.0, 3.0 m");
        // Another choice keeps nothing of the first.
        follow.take("3", &rows[1..]);
        assert_eq!((follow.heard, follow.last.fields), (false, 0));
        assert_eq!(follow.words(Some(&rows[1..])), "Waiting for tracker 3, who is not among the 1 heard");
    }

    /// PSN In leaves a place absurdly far out of its row: the performer is
    /// lost until a good one comes.
    #[test]
    fn a_row_without_a_position_moves_nothing() {
        let mut follow = Follow::default();
        let silent = [row(1, "", field::VALIDITY, 0.0)];
        follow.take("1", &silent);
        assert_eq!(follow.words(Some(&silent)), "Tracker 1 sends no position");
        follow.take("1", &[row(1, "", field::POSITION, 5.0)]);
        follow.take("1", &silent);
        assert_eq!((follow.heard, follow.last.position[0]), (false, 5.0));
    }

    #[test]
    fn the_list_names_everyone_heard_and_the_one_chosen() {
        let rows = [row(12, "", 0, 0.0), row(3, "Kit", 0, 0.0)];
        let labels = |chosen: &str| choices(&rows, chosen).into_iter().map(|(_, label)| label).collect::<Vec<_>>();
        assert_eq!(labels("3"), ["3 Kit", "12"]);
        assert_eq!(labels("7"), ["3 Kit", "12", "7 (not heard)"]);
    }
}
