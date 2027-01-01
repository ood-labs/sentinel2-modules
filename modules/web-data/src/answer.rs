//! Finds one place in an answer.

use serde_json::Value;

/// What stands at the place: always words, and a number where the words are one.
#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub text: String,
    pub number: Option<f64>,
}

/// The value at `place` of the JSON `answer`: names and list positions from 0 with a dot between, `list.0.main.temp`. An
/// empty place is the whole answer, which need not be JSON.
pub fn find(answer: &[u8], place: &str) -> Result<Found, String> {
    let place = place.trim();
    let read = serde_json::from_slice::<Value>(answer);
    if place.is_empty() {
        return Ok(match read {
            Ok(value) => found(&value),
            Err(_) => words(String::from_utf8_lossy(answer).trim()),
        });
    }
    let mut at = &read.map_err(|error| format!("the answer is no JSON: {error}"))?;
    let mut walked = String::new();
    for step in place.split('.') {
        let next = match at {
            Value::Object(fields) => fields.get(step),
            Value::Array(items) => step.parse::<usize>().ok().and_then(|position| items.get(position)),
            _ => None,
        };
        at = next.ok_or_else(|| {
            let under = if walked.is_empty() { "the answer".to_string() } else { walked.clone() };
            format!("{under} has no {step}{}", offered(at))
        })?;
        if !walked.is_empty() {
            walked.push('.');
        }
        walked.push_str(step);
    }
    Ok(found(at))
}

/// What a person could have named instead: the first names there, or how long the list is.
fn offered(value: &Value) -> String {
    match value {
        Value::Object(fields) if fields.is_empty() => "; it is empty".into(),
        Value::Object(fields) => {
            let names: Vec<&str> = fields.keys().take(8).map(String::as_str).collect();
            let more = if fields.len() > names.len() { ", ..." } else { "" };
            format!("; it has {}{more}", names.join(", "))
        }
        Value::Array(items) => format!("; it is a list of {}, counted from 0", items.len()),
        _ => "; it is a single value".into(),
    }
}

fn found(value: &Value) -> Found {
    match value {
        Value::Number(number) => Found { text: number.to_string(), number: number.as_f64() },
        Value::Bool(on) => Found { text: on.to_string(), number: Some(f64::from(u8::from(*on))) },
        Value::String(text) => words(text),
        other => Found { text: other.to_string(), number: None },
    }
}

fn words(text: &str) -> Found {
    Found { text: text.to_string(), number: text.trim().parse().ok().filter(|number: &f64| number.is_finite()) }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ANSWER: &[u8] = br#"{"list":[{"main":{"temp":21.5,"wet":true}},{"main":{"temp":"18.25"}}],"city":"Here"}"#;

    #[test]
    fn a_place_is_found_by_its_names_and_positions() {
        let at = |place: &str| find(ANSWER, place).unwrap();
        assert_eq!(at("list.0.main.temp"), Found { text: "21.5".into(), number: Some(21.5) });
        assert_eq!(at(" list.1.main.temp ").number, Some(18.25), "a number written as text is one");
        assert_eq!(at("list.0.main.wet").number, Some(1.0));
        assert_eq!(at("city"), Found { text: "Here".into(), number: None });
        assert_eq!(at("list.0.main").text, r#"{"temp":21.5,"wet":true}"#);
    }

    #[test]
    fn a_place_that_is_not_there_says_what_is() {
        let why = |place: &str| find(ANSWER, place).unwrap_err();
        assert_eq!(why("temp"), "the answer has no temp; it has city, list");
        assert_eq!(why("list.7"), "list has no 7; it is a list of 2, counted from 0");
        assert_eq!(why("city.name"), "city has no name; it is a single value");
        assert!(find(b"<html>", "city").unwrap_err().starts_with("the answer is no JSON"));
    }

    #[test]
    fn a_whole_answer_need_not_be_json() {
        assert_eq!(find(b" 42.5\n", "").unwrap().number, Some(42.5));
        assert_eq!(find(b"open\n", "").unwrap(), Found { text: "open".into(), number: None });
        assert_eq!(find(b"nan", "").unwrap().number, None);
    }
}
