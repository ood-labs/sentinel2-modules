//! One desk on its connection: what it said of itself, what it asked, and
//! what waits to go out to it. A desk is answered and shown; nothing it
//! sends reaches past this module.

use std::collections::VecDeque;

use crate::shelf::{Change, Shelf};
use crate::thumb::{Made, Order};
use crate::wire::{self, Broken, Heard, Msex, Picture, Server, Stream, StreamAsk, LOOKS, MEDIA, OUTPUT, ROOT};

/// The pictures one desk may wait for: every look and the folder, twice.
const MOST_ASKED: usize = 2 * (crate::shelf::MOST + 1);
/// The messages that wait for a desk that reads slowly, past which what is on
/// air is not said again.
const SLOW: usize = 8;
/// Past these a desk reads nothing, and is let go.
const MOST_WAITING: usize = 512;
/// A caller that has said nothing for this long gives its place up once every
/// place is taken. Every desk says something as it connects.
const SAYS_NOTHING_NS: u64 = 5_000_000_000;

/// A picture a desk waits for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ask {
    request: u16,
    msex: Msex,
    /// None for the folder's.
    number: Option<u8>,
    pub order: Order,
}

/// What this server says of itself and lists.
pub struct Shown<'a> {
    pub server: Server<'a>,
    /// The name desks list it by.
    pub name: &'a str,
    pub folder: &'a str,
    pub shelf: &'a Shelf,
    pub on_air: Option<u8>,
    pub size: (u16, u16),
    /// The live picture is offered, and there is one.
    pub live: bool,
}

pub struct Desk {
    pub id: u32,
    pub address: String,
    pub name: String,
    stream: Stream,
    /// When it connected, and whether it has said anything since.
    came: u64,
    spoke: bool,
    /// The version it is told things in: 1.0 until it says more.
    msex: Msex,
    waiting: VecDeque<Vec<u8>>,
    asked: VecDeque<Ask>,
    /// The live pictures it asked for since they were last taken.
    streams: Vec<StreamAsk>,
    /// Messages of its own that this server could not read.
    pub cut_short: u64,
}

impl Desk {
    /// A desk that just connected is told who this is, and in 1.0's form what
    /// it has; a desk that speaks 1.2 asks again.
    pub fn new(id: u32, address: String, came: u64, shown: &Shown) -> Self {
        let waiting = VecDeque::from([wire::name(shown.name), wire::server(Msex::V1_0, 0, &shown.server)]);
        let (stream, asked) = (Stream::default(), VecDeque::new());
        Self { id, address, name: String::new(), stream, came, spoke: false, msex: Msex::V1_0, waiting, asked, streams: Vec::new(), cut_short: 0 }
    }

    /// Reads what arrived and answers it. An error ends the connection.
    pub fn hear(&mut self, bytes: &[u8], shown: &Shown) -> Result<(), Broken> {
        self.spoke = true;
        self.stream.push(bytes);
        while let Some(message) = self.stream.next()? {
            let (request, msex) = (message.request, message.msex);
            match message.heard {
                Heard::Name(name) => self.name = name,
                Heard::Client(versions) => {
                    self.msex = Msex::common(&versions);
                    if self.msex == Msex::V1_2 {
                        self.waiting.push_back(wire::server(self.msex, request, &shown.server));
                    }
                }
                Heard::Folders { kind, parent, numbers } => {
                    self.speaks(msex);
                    let ours = kind == MEDIA && parent == ROOT && (numbers.is_empty() || numbers.contains(&0));
                    let folder = ours.then(|| (shown.folder, shown.shelf.count(), shown.shelf.serial()));
                    self.waiting.push_back(wire::folders(msex, request, kind, folder));
                }
                Heard::Elements { kind: MEDIA, folder, numbers } => {
                    self.speaks(msex);
                    let looks = if folder == LOOKS { shown.shelf.elements(&numbers, shown.size) } else { Vec::new() };
                    self.waiting.push_back(wire::elements(msex, request, folder, &looks.iter().collect::<Vec<_>>()));
                }
                Heard::FolderPictures { wanted, kind: MEDIA, folders } if wanted.format.is_some() => {
                    self.speaks(msex);
                    if folders.is_empty() || folders.contains(&LOOKS) {
                        self.ask(request, msex, None, shown.shelf.cover(), &wanted, shown.shelf);
                    }
                }
                Heard::ElementPictures { wanted, kind: MEDIA, folder: LOOKS, numbers } if wanted.format.is_some() => {
                    self.speaks(msex);
                    for number in shown.shelf.asked(&numbers) {
                        self.ask(request, msex, Some(number), number, &wanted, shown.shelf);
                    }
                }
                Heard::Sources => {
                    self.speaks(msex);
                    self.waiting.push_back(wire::sources(msex, request, shown.live.then_some(shown.size)));
                }
                Heard::Stream(ask) if shown.live && ask.source == OUTPUT && ask.format.is_some() => {
                    self.speaks(msex);
                    self.streams.retain(|held| held.format != ask.format || held.msex != ask.msex);
                    self.streams.push(ask);
                }
                Heard::Stream(_) => self.refuse(request, msex, *b"RqSt"),
                Heard::Unknown { cookie, cut_short } => {
                    self.cut_short += u64::from(cut_short);
                    self.refuse(request, msex, cookie);
                }
                Heard::Elements { .. } => self.refuse(request, msex, *b"GEIn"),
                Heard::FolderPictures { .. } => self.refuse(request, msex, *b"GELT"),
                Heard::ElementPictures { .. } => self.refuse(request, msex, *b"GETh"),
                Heard::Other => {}
            }
        }
        Ok(())
    }

    /// A desk that never says its versions is told things in the one it asks in.
    fn speaks(&mut self, msex: Msex) {
        self.msex = self.msex.max(msex);
    }

    fn refuse(&mut self, request: u16, msex: Msex, cookie: [u8; 4]) {
        if msex == Msex::V1_2 {
            self.waiting.push_back(wire::refused(request, cookie));
        }
    }

    fn ask(&mut self, request: u16, msex: Msex, number: Option<u8>, look: u8, wanted: &wire::Wanted, shelf: &Shelf) {
        let Some(order) = shelf.serial_of(look).and_then(|serial| Order::of(look, serial, wanted)) else { return };
        // Asked for again before it came: the later request is answered.
        self.asked.retain(|ask| ask.number != number || ask.order.format != order.format);
        if self.asked.len() < MOST_ASKED {
            self.asked.push_back(Ask { request, msex, number, order });
        }
    }

    /// The live pictures it asked for since the last time.
    pub fn take_streams(&mut self) -> Vec<StreamAsk> {
        std::mem::take(&mut self.streams)
    }

    /// The picture it waits for first.
    pub fn next_ask(&self) -> Option<&Ask> {
        self.asked.front()
    }

    /// Every picture it waits for, the first first.
    pub fn asks(&self) -> impl Iterator<Item = &Ask> {
        self.asked.iter()
    }

    /// Answers the picture it waits for first; one that could not be made is
    /// left out.
    pub fn send_picture(&mut self, made: Option<&Made>) {
        let (Some(ask), Some(made)) = (self.asked.pop_front(), made) else { return };
        let picture = Picture { format: ask.order.format, width: made.width, height: made.height, bytes: &made.bytes };
        self.waiting.push_back(match ask.number {
            Some(number) => wire::element_picture(ask.msex, ask.request, number, &picture),
            None => wire::folder_picture(ask.msex, ask.request, &picture),
        });
    }

    /// Looks changed: it is told, and a picture it still waits for is made of
    /// the look as it is now.
    pub fn changed(&mut self, change: &Change, shelf: &Shelf) {
        self.waiting.push_back(wire::updated(self.msex, &change.looks, change.count));
        self.asked.retain_mut(|ask| match shelf.serial_of(ask.order.number) {
            Some(serial) => {
                ask.order.serial = serial;
                true
            }
            None => false,
        });
    }

    /// Says what is on air, unless it still has the last ones to read.
    pub fn say_on_air(&mut self, shown: &Shown) {
        if self.waiting.len() < SLOW {
            self.waiting.push_back(wire::on_air(self.msex, &shown.shelf.on_air(shown.on_air)));
        }
    }

    pub fn first_waiting(&self) -> Option<&[u8]> {
        self.waiting.front().map(Vec::as_slice)
    }

    pub fn sent(&mut self) {
        self.waiting.pop_front();
    }

    /// Whether it takes none of what waits for it.
    pub fn reads_nothing(&self) -> bool {
        self.waiting.len() > MOST_WAITING
    }

    /// With `places` all taken, the caller that has kept one longest without a
    /// word: it makes room for the next desk.
    pub fn silent_one(desks: &[Self], places: usize, now: u64) -> Option<u32> {
        let silent = |desk: &&Self| !desk.spoke && now.saturating_sub(desk.came) >= SAYS_NOTHING_NS;
        (desks.len() >= places).then(|| desks.iter().filter(silent).min_by_key(|desk| desk.came).map(|desk| desk.id)).flatten()
    }

    /// How a person reads it: its name where it gave one, and its address.
    pub fn called(&self) -> String {
        let address = self.address.rsplit_once(':').map_or(self.address.as_str(), |(address, _)| address);
        if self.name.is_empty() { address.to_string() } else { format!("{} ({address})", self.name) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "0123abcd-0123-5abc-8123-0123456789ab";

    fn shelf() -> Shelf {
        let mut shelf = Shelf::default();
        shelf.list(&["A".into(), "B".into(), "C".into()], None);
        shelf.picture(1, vec![1, 2, 3]);
        shelf
    }

    fn shown(shelf: &Shelf) -> Shown<'_> {
        let server = Server { id: ID, product: "Sentinel 2", version: [1, 0, 0], dmx: "" };
        Shown { server, name: "Main", folder: "Looks", shelf, on_air: Some(1), size: (1920, 1080), live: false }
    }

    /// A desk's MSEX message, request 7.
    fn asked(minor: u8, cookie: &[u8; 4], body: &[u8]) -> Vec<u8> {
        let mut message = b"CITP\x01\x00\x07\x00\x00\x00\x00\x00\x01\x00\x00\x00MSEX\x01".to_vec();
        message.push(minor);
        message.extend_from_slice(cookie);
        message.extend_from_slice(body);
        let size = message.len() as u32;
        message[8..12].copy_from_slice(&size.to_le_bytes());
        message
    }

    /// What waits for it, each message's name, request and version.
    fn takes(desk: &mut Desk) -> Vec<(String, u16, u8)> {
        let mut taken = Vec::new();
        while let Some(bytes) = desk.first_waiting() {
            let at = if &bytes[16..20] == b"PINF" { 20 } else { 22 };
            let name = String::from_utf8(bytes[at..at + 4].to_vec()).unwrap();
            taken.push((name, u16::from_le_bytes([bytes[6], bytes[7]]), if at == 22 { bytes[21] } else { 0 }));
            desk.sent();
        }
        taken
    }

    fn is(taken: Vec<(String, u16, u8)>, expected: &[(&str, u16, u8)]) {
        let taken: Vec<(&str, u16, u8)> = taken.iter().map(|(name, request, minor)| (name.as_str(), *request, *minor)).collect();
        assert_eq!(taken, expected);
    }

    fn connected(shelf: &Shelf) -> Desk {
        let mut desk = Desk::new(1, "192.0.2.9:50000".into(), 0, &shown(shelf));
        is(takes(&mut desk), &[("PNam", 0, 0), ("SInf", 0, 0)]);
        desk
    }

    #[test]
    fn a_desk_is_answered_in_the_version_it_speaks() {
        let shelf = shelf();
        for (versions, minor, says) in [(&[0_u8, 1][..], 0, 0), (&[0, 1, 1, 1], 1, 1), (&[0, 1, 1, 1, 2, 1], 2, 2)] {
            let mut desk = connected(&shelf);
            let mut client = vec![versions.len() as u8 / 2];
            client.extend_from_slice(versions);
            desk.hear(&asked(2, b"CInf", &client), &shown(&shelf)).unwrap();
            is(takes(&mut desk), if says == 2 { &[("SInf", 7, 2)] } else { &[] });
            let all: &[u8] = [&[1, 0][..], &[1, 0, 0, 0, 0, 0], &[1, 0, 0, 0, 0, 0, 0]][minor];
            desk.hear(&asked(minor as u8, b"GELI", all), &shown(&shelf)).unwrap();
            is(takes(&mut desk), &[("ELIn", 7, minor as u8)]);
            desk.say_on_air(&shown(&shelf));
            desk.changed(&Change { looks: vec![1], count: false }, &shelf);
            is(takes(&mut desk), &[("LSta", 0, if says == 2 { 2 } else { 0 }), ("ELUp", 0, says)]);
        }
    }

    /// Four callers without a word keep the next desk out no longer than the
    /// time a desk has to say something; one that spoke stays however quiet.
    #[test]
    fn a_caller_without_a_word_gives_its_place_up_when_every_place_is_taken() {
        let shelf = shelf();
        let mut desks: Vec<Desk> = (1..=4).map(|id| Desk::new(id, String::new(), u64::from(id), &shown(&shelf))).collect();
        desks[0].hear(&asked(0, b"GELI", &[1, 0]), &shown(&shelf)).unwrap();
        assert_eq!(Desk::silent_one(&desks, 4, SAYS_NOTHING_NS), None, "too soon");
        assert_eq!(Desk::silent_one(&desks, 5, 9 * SAYS_NOTHING_NS), None, "a place is free");
        assert_eq!(Desk::silent_one(&desks, 4, 9 * SAYS_NOTHING_NS), Some(2), "the first is a desk that spoke");
    }

    #[test]
    fn a_desk_that_never_says_its_versions_is_told_in_the_one_it_asks_in() {
        let shelf = shelf();
        let mut desk = connected(&shelf);
        desk.hear(&asked(1, b"GELI", &[1, 0, 0, 0, 0, 0]), &shown(&shelf)).unwrap();
        desk.changed(&Change { looks: vec![], count: true }, &shelf);
        is(takes(&mut desk), &[("ELIn", 7, 1), ("ELUp", 0, 1)]);
    }

    #[test]
    fn what_this_server_does_not_have_is_refused_in_1_2_and_left_alone_before() {
        let shelf = shelf();
        for (minor, refusals) in [(0, 0), (1, 0), (2, 4)] {
            let mut desk = connected(&shelf);
            let folder: &[u8] = if minor == 0 { &[0] } else { &[1, 0, 0, 0] };
            let none: &[u8] = if minor == 2 { &[0, 0] } else { &[0] };
            let png = b"PNG \x80\x00\x48\x00\x01\x01";
            for message in [
                asked(minor, b"GEfx", &[]),
                asked(minor, b"GETh", b"JP"),
                asked(minor, b"GEIn", &[&[2], folder, none].concat()),
                asked(minor, b"GETh", &[png, folder, none].concat()),
            ] {
                desk.hear(&message, &shown(&shelf)).unwrap();
            }
            is(takes(&mut desk), &vec![("Nack", 7, 2); refusals]);
            assert_eq!(desk.cut_short, 1);
            assert!(desk.next_ask().is_none());
        }
    }

    #[test]
    fn pictures_are_sent_in_the_order_they_were_asked_and_an_older_ask_gives_way() {
        let mut shelf = shelf();
        let mut desk = connected(&shelf);
        let picture = |numbers: &[u8]| asked(0, b"GETh", &[b"JPEG\x80\x00\x48\x00\x01\x01\x00", &[numbers.len() as u8][..], numbers].concat());
        desk.hear(&picture(&[]), &shown(&shelf)).unwrap();
        desk.hear(&picture(&[0, 9]), &shown(&shelf)).unwrap();
        desk.hear(&asked(0, b"GELT", b"JPEG\x80\x00\x48\x00\x01\x01\x00"), &shown(&shelf)).unwrap();
        let waits = |desk: &Desk| desk.asks().map(|ask| (ask.number, ask.order.number, ask.order.serial)).collect::<Vec<_>>();
        let serial = |shelf: &Shelf, look: u8| shelf.serial_of(look).unwrap();
        assert_eq!(waits(&desk), [(Some(1), 1, serial(&shelf, 1)), (Some(2), 2, serial(&shelf, 2)), (Some(0), 0, serial(&shelf, 0)), (None, 1, serial(&shelf, 1))]);

        let change = shelf.picture(1, vec![9]);
        desk.changed(&change, &shelf);
        assert_eq!(waits(&desk)[0], (Some(1), 1, serial(&shelf, 1)), "it is made of the look as it is now");
        let made = Made { width: 2, height: 2, bytes: vec![5; 4] };
        for made in [Some(&made), None, Some(&made), Some(&made), Some(&made)] {
            desk.send_picture(made);
        }
        is(takes(&mut desk), &[("ELUp", 0, 0), ("EThn", 7, 0), ("EThn", 7, 0), ("ELTh", 7, 0)]);
        for _ in 0..10 * MOST_ASKED {
            desk.hear(&picture(&[]), &shown(&shelf)).unwrap();
        }
        assert_eq!(desk.asks().count(), 3, "asking again and again makes nothing longer");
    }

    #[test]
    fn a_desk_that_reads_nothing_is_not_told_what_is_on_air_for_ever_and_is_let_go() {
        let shelf = shelf();
        let mut desk = connected(&shelf);
        for _ in 0..100 {
            desk.say_on_air(&shown(&shelf));
        }
        assert_eq!(takes(&mut desk).len(), SLOW);
        for _ in 0..=MOST_WAITING {
            assert!(!desk.reads_nothing());
            desk.hear(&asked(0, b"GVSr", &[]), &shown(&shelf)).unwrap();
        }
        assert!(desk.reads_nothing());
    }

    #[test]
    fn a_live_picture_is_asked_for_only_where_one_is_offered() {
        let shelf = shelf();
        let ask = |minor: u8, source: u8, format: &[u8; 4], fps: u8| asked(minor, b"RqSt", &[&[source, 0][..], format, &[0x40, 1, 0xb4, 0, fps, 5]].concat());
        let mut desk = connected(&shelf);
        desk.hear(&ask(2, 1, b"JPEG", 10), &shown(&shelf)).unwrap();
        assert_eq!(desk.take_streams(), [], "it is off");
        is(takes(&mut desk), &[("Nack", 7, 2)]);

        let on = Shown { live: true, ..shown(&shelf) };
        for message in [asked(2, b"GVSr", &[]), ask(2, 2, b"JPEG", 10), ask(2, 1, b"PNG ", 10), ask(0, 9, b"JPEG", 10)] {
            desk.hear(&message, &on).unwrap();
        }
        is(takes(&mut desk), &[("VSrc", 7, 2), ("Nack", 7, 2), ("Nack", 7, 2)]);
        assert_eq!(desk.take_streams(), []);
        for message in [ask(2, 1, b"JPEG", 10), ask(2, 1, b"RGB8", 10), ask(2, 1, b"JPEG", 12)] {
            desk.hear(&message, &on).unwrap();
        }
        let streams: Vec<_> = desk.take_streams().iter().map(|ask| (ask.format.unwrap(), ask.width, ask.fps)).collect();
        assert_eq!(streams, [(wire::Format::Rgb8, 320, 10), (wire::Format::Jpeg, 320, 12)], "its last word for each format");
        assert_eq!(desk.take_streams(), []);
        is(takes(&mut desk), &[]);
    }

    #[test]
    fn a_desk_is_called_by_its_name_and_address() {
        let shelf = shelf();
        let mut desk = connected(&shelf);
        assert_eq!(desk.called(), "192.0.2.9");
        desk.hear(b"CITP\x01\x00\x00\x00\x1d\x00\x00\x00\x01\x00\x00\x00PINFPNamDesk\x00", &shown(&shelf)).unwrap();
        assert_eq!(desk.called(), "Desk (192.0.2.9)");
        assert_eq!(desk.hear(b"GET / HTTP", &shown(&shelf)), Err(Broken::NotCitp));
    }
}
