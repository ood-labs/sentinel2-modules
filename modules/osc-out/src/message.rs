//! What OSC Out sends, apart from the host: its list as it is typed, a
//! message's arguments, and the datagrams they leave in.

use rosc::{encoder, OscBundle, OscMessage, OscPacket, OscTime, OscType};
use serde::Deserialize;
use std::collections::BTreeSet;

/// The most messages a node holds, as its manifest declares.
pub const MAX_MESSAGES: usize = 256;
/// The most inputs a node may have for them, the manifest's
/// `max_dynamic_ports`.
pub const MAX_INPUTS: usize = 64;
/// The most bytes of a datagram: an Ethernet frame's 1,500 less the IP and
/// UDP headers, so no router cuts it in two.
pub const MAX_BYTES: usize = 1_472;
/// The most bytes of an address.
const MAX_ADDRESS: usize = 1_023;
/// The most bytes of a text.
const MAX_TEXT: usize = 1_024;

/// A message's type, by the words its list shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
pub enum Kind {
    #[default]
    Float,
    Int,
    #[serde(rename = "On/Off")]
    OnOff,
    Trigger,
    Text,
    List,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Message {
    pub id: u32,
    #[serde(default)]
    pub address: String,
    #[serde(default, rename = "type")]
    pub kind: Kind,
    #[serde(default)]
    pub value: String,
    #[serde(default = "yes")]
    pub on: bool,
}

fn yes() -> bool {
    true
}

/// The list as its parameter holds it. One message badly typed is that
/// message's own fault ([`address_fault`], [`typed`]); a text that is no such
/// list is the whole node's.
pub fn parse(text: &str) -> Result<Vec<Message>, String> {
    let text = if text.trim().is_empty() { "[]" } else { text };
    let messages: Vec<Message> = serde_json::from_str(text).map_err(|error| format!("the messages can't be read: {error}"))?;
    if messages.len() > MAX_MESSAGES {
        return Err(format!("{} messages; a node holds at most {MAX_MESSAGES}", messages.len()));
    }
    let mut ids = BTreeSet::new();
    match messages.iter().find(|message| !ids.insert(message.id)) {
        Some(twice) => Err(format!("two messages have the number {}", twice.id)),
        None => Ok(messages),
    }
}

/// The input of message `id`.
pub fn port(id: u32) -> String {
    format!("message_{id}")
}

/// The messages that have an input, the first [`MAX_INPUTS`] whose value a
/// cable can bring: no cable carries a text.
pub fn with_inputs(messages: &[Message]) -> Vec<u32> {
    messages.iter().filter(|message| message.kind != Kind::Text).take(MAX_INPUTS).map(|message| message.id).collect()
}

/// Why nothing can be sent to `address`, by OSC 1.0's rules for a method's
/// address: it begins with "/", is printable ASCII and has none of the marks
/// a pattern is written with.
pub fn address_fault(address: &str) -> Option<String> {
    if !address.starts_with('/') {
        return Some("an OSC address begins with /".into());
    }
    if address.len() > MAX_ADDRESS {
        return Some(format!("an OSC address has at most {MAX_ADDRESS} characters"));
    }
    if address.contains(' ') {
        return Some("an OSC address has no spaces".into());
    }
    let bad = address.chars().find(|c| !c.is_ascii_graphic() || "#*,?[]{}".contains(*c))?;
    Some(format!("an OSC address can't hold {bad:?}"))
}

/// The value typed beside a message, as the numbers a cable would bring; a
/// text is its own argument and has none.
pub fn typed(message: &Message) -> Result<Vec<f64>, String> {
    let text = message.value.trim();
    let number = |word: &str| match word.to_ascii_lowercase().as_str() {
        "on" | "true" | "yes" => Ok(1.0),
        "off" | "false" | "no" => Ok(0.0),
        word => word.parse::<f64>().ok().filter(|n| n.is_finite()).ok_or_else(|| format!("its Value {text:?} is no number")),
    };
    match message.kind {
        Kind::Text => Ok(Vec::new()),
        Kind::List => text.split([' ', ',']).filter(|word| !word.is_empty()).map(number).collect(),
        _ if text.is_empty() => Ok(vec![0.0]),
        _ => Ok(vec![number(text)?]),
    }
}

/// A message's arguments for `values`, or why it has none: a value that is no
/// number, or one its type can't hold. A trigger has none to send.
pub fn arguments(message: &Message, values: &[f64]) -> Result<Vec<OscType>, String> {
    if message.kind == Kind::Text {
        return if message.value.len() > MAX_TEXT || message.value.contains('\0') {
            Err(format!("a text has at most {MAX_TEXT} bytes and no zero byte"))
        } else {
            Ok(vec![OscType::String(message.value.clone())])
        };
    }
    let float = |value: &f64| {
        let value = *value as f32;
        if value.is_finite() { Ok(OscType::Float(value)) } else { Err("its value isn't a number OSC can carry".to_string()) }
    };
    let first = values.first().copied().unwrap_or(0.0);
    match message.kind {
        Kind::Trigger => Ok(Vec::new()),
        Kind::List => values.iter().map(float).collect(),
        _ if first.is_nan() => Err("its value isn't a number OSC can carry".into()),
        Kind::Int if first.round() < f64::from(i32::MIN) || first.round() > f64::from(i32::MAX) => {
            Err("its value is past what an OSC int holds".into())
        }
        Kind::Int => Ok(vec![OscType::Int(first.round() as i32)]),
        Kind::OnOff => Ok(vec![OscType::Bool(first > 0.5)]),
        _ => Ok(vec![float(&first)?]),
    }
}

/// `messages` as datagrams, in their order: each alone, or as many together
/// in one bundle "at once" as [`MAX_BYTES`] holds. One too long to fit alone
/// is left out and answered by its place.
pub fn datagrams(messages: Vec<OscMessage>, bundle: bool) -> (Vec<Vec<u8>>, Vec<usize>) {
    // "#bundle", its zero, and the eight bytes of the time tag.
    const HEAD: usize = 16;
    let now = OscTime { seconds: 0, fractional: 1 };
    let (mut out, mut left_out) = (Vec::new(), Vec::new());
    let (mut held, mut bytes) = (Vec::new(), HEAD);
    let close = |held: &mut Vec<OscPacket>, out: &mut Vec<Vec<u8>>| {
        if !held.is_empty() {
            let packet = OscPacket::Bundle(OscBundle { timetag: now, content: std::mem::take(held) });
            out.extend(encoder::encode(&packet));
        }
    };
    for (at, message) in messages.into_iter().enumerate() {
        let packet = OscPacket::Message(message);
        let Ok(alone) = encoder::encode(&packet) else {
            left_out.push(at);
            continue;
        };
        let size = alone.len() + if bundle { 4 } else { 0 };
        if size + if bundle { HEAD } else { 0 } > MAX_BYTES {
            left_out.push(at);
        } else if !bundle {
            out.push(alone);
        } else {
            if bytes + size > MAX_BYTES {
                close(&mut held, &mut out);
                bytes = HEAD;
            }
            bytes += size;
            held.push(packet);
        }
    }
    close(&mut held, &mut out);
    (out, left_out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message(kind: Kind, value: &str) -> Message {
        Message { id: 1, address: "/a".into(), kind, value: value.into(), on: true }
    }

    fn sent(kind: Kind, value: &str) -> Vec<u8> {
        let message = message(kind, value);
        let args = arguments(&message, &typed(&message).unwrap()).unwrap();
        let (mut out, left_out) = datagrams(vec![OscMessage { addr: message.address, args }], false);
        assert!(left_out.is_empty());
        out.remove(0)
    }

    /// Each type as OSC 1.0 writes it, by hand: the address and the type tags
    /// each padded with zeros to four bytes, then the arguments, big end first.
    #[test]
    fn each_type_is_osc_byte_for_byte() {
        assert_eq!(sent(Kind::Float, "0.5"), b"/a\0\0,f\0\0\x3f\0\0\0");
        assert_eq!(sent(Kind::Int, "-2.6"), b"/a\0\0,i\0\0\xff\xff\xff\xfd");
        assert_eq!(sent(Kind::OnOff, "on"), b"/a\0\0,T\0\0");
        assert_eq!(sent(Kind::OnOff, "0.5"), b"/a\0\0,F\0\0", "on is above a half");
        assert_eq!(sent(Kind::Trigger, "1"), b"/a\0\0,\0\0\0");
        assert_eq!(sent(Kind::Text, "Hey"), b"/a\0\0,s\0\0Hey\0");
        assert_eq!(sent(Kind::List, "1, 0  2"), b"/a\0\0,fff\0\0\0\0\x3f\x80\0\0\0\0\0\0\x40\0\0\0");
    }

    /// A bundle leaves "at once", its elements behind their lengths.
    #[test]
    fn a_bundle_is_osc_byte_for_byte() {
        let of = |addr: &str| OscMessage { addr: addr.into(), args: vec![OscType::Int(1)] };
        let (out, _) = datagrams(vec![of("/a"), of("/b")], true);
        assert_eq!(
            out,
            [b"#bundle\0\0\0\0\0\0\0\0\x01\0\0\0\x0c/a\0\0,i\0\0\0\0\0\x01\0\0\0\x0c/b\0\0,i\0\0\0\0\0\x01".to_vec()]
        );
        assert!(datagrams(Vec::new(), true).0.is_empty(), "nothing to send is no packet");
    }

    /// No datagram is longer than a network takes whole; the messages keep
    /// their order, and one that fits nowhere is named and holds up no other.
    #[test]
    fn a_long_bundle_is_split_and_keeps_its_order() {
        let of = |n: usize| OscMessage { addr: format!("/long/address/{n:03}"), args: vec![OscType::Int(n as i32)] };
        let mut all: Vec<OscMessage> = (0..200).map(of).collect();
        all.insert(3, OscMessage { addr: "/big".into(), args: vec![OscType::String("x".repeat(MAX_BYTES))] });
        let (out, left_out) = datagrams(all, true);
        assert_eq!(left_out, [3]);
        assert!(out.len() > 1 && out.iter().all(|bytes| bytes.len() <= MAX_BYTES), "{:?}", out.iter().map(Vec::len).collect::<Vec<_>>());
        let mut read = Vec::new();
        for bytes in &out {
            let Ok(([], OscPacket::Bundle(bundle))) = rosc::decoder::decode_udp(bytes) else { panic!("no bundle") };
            for packet in bundle.content {
                let OscPacket::Message(message) = packet else { panic!("a bundle inside") };
                read.push(message.args[0].clone().int().unwrap());
            }
        }
        assert_eq!(read, (0..200).collect::<Vec<i32>>());
    }

    #[test]
    fn a_message_badly_typed_is_its_own_fault() {
        for (address, says) in [("a", "begins with"), ("", "begins with"), ("/a b", "spaces"), ("/a*", "'*'"), ("/é", "'é'")] {
            assert!(address_fault(address).unwrap().contains(says), "{address}");
        }
        assert_eq!(address_fault("/mixer/ch-1/gain_db"), None);
        assert!(address_fault(&format!("/{}", "a".repeat(1_023))).is_some());
        assert!(typed(&message(Kind::Float, "loud")).unwrap_err().contains("loud"));
        assert!(typed(&message(Kind::Float, "inf")).is_err());
        assert_eq!(typed(&message(Kind::Float, "")), Ok(vec![0.0]));
        for (kind, value) in [(Kind::Float, f64::NAN), (Kind::Float, 1e300), (Kind::Int, 3e9), (Kind::OnOff, f64::NAN), (Kind::List, f64::INFINITY)] {
            assert!(arguments(&message(kind, ""), &[value]).is_err(), "{kind:?} {value}");
        }
    }

    #[test]
    fn a_list_is_read_whole_or_named() {
        let read = parse(r#"[{"id":3,"address":"/x","type":"On/Off","value":"1","on":false},{"id":1}]"#).unwrap();
        assert_eq!((read[0].kind, read[0].on, read[1].kind, read[1].on), (Kind::OnOff, false, Kind::Float, true));
        assert_eq!(parse(" ").unwrap(), []);
        assert!(parse(r#"[{"id":1},{"id":1}]"#).unwrap_err().contains("number 1"));
        assert!(parse("{}").is_err());
    }

    /// The first 64 a cable can feed have an input, a text takes none, and
    /// each keeps its input when the list's order changes.
    #[test]
    fn inputs_follow_the_messages_a_cable_can_feed() {
        let mut messages: Vec<Message> = (1..=70).map(|id| Message { id, ..message(Kind::Float, "") }).collect();
        messages[0].kind = Kind::Text;
        assert_eq!(with_inputs(&messages), (2..=65).collect::<Vec<u32>>());
        messages.truncate(3);
        messages.reverse();
        assert_eq!(with_inputs(&messages), [3, 2]);
        assert_eq!(port(3), "message_3");
    }
}
