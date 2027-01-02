//! CITP on the wire: the messages a media server hears from a lighting desk
//! and the ones it sends. PINF names a peer and says where it listens; MSEX
//! (1.0, 1.1 and 1.2) carries folders, looks, pictures and what is on air.
//! Every number is little endian; `ucs1` text is a byte a letter, `ucs2` two.
//!
//! Nothing here keeps state but [`Stream`], which cuts a connection's bytes
//! into messages. A message this server does not know is no error; a
//! connection that does not frame its messages is.

/// The CITP header, which every message starts with.
const HEADER: usize = 20;
/// The CITP header and the MSEX one.
const MSEX_HEADER: usize = HEADER + 6;
/// The longest message taken from a desk. What a desk asks is short.
pub const MAX_HEARD: usize = 65_536;
/// The most picture bytes one message carries: its size is a `uint16`, and a
/// link takes 65,536 bytes at once, headers among them.
pub const MAX_PICTURE: usize = 65_000;
/// The library type of pictures and films, the one this server has.
pub const MEDIA: u8 = 1;

/// The version of MSEX a message is written in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Msex {
    V1_0,
    V1_1,
    V1_2,
}

impl Msex {
    /// The version a header's two bytes name, a later one read as 1.2, the
    /// newest known here.
    fn of(major: u8, minor: u8) -> Self {
        match (major, minor) {
            (0, _) | (1, 0) => Self::V1_0,
            (1, 1) => Self::V1_1,
            _ => Self::V1_2,
        }
    }

    fn minor(self) -> u8 {
        self as u8
    }

    /// The version messages nobody asked for are written in, from those a
    /// client says it speaks: 1.2 where it does, else its highest.
    pub fn common(spoken: &[(u8, u8)]) -> Self {
        spoken.iter().map(|(major, minor)| Self::of(*major, *minor)).max().unwrap_or(Self::V1_2)
    }
}

/// A folder's place: its level, then a number a level. `[1, 0, 0, 0]` is the
/// first folder under the root; 1.0 names it by the number alone.
pub type FolderId = [u8; 4];
pub const ROOT: FolderId = [0; 4];
/// The one folder this server has.
pub const LOOKS: FolderId = [1, 0, 0, 0];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Format {
    /// Three bytes a pixel: red, green, blue, and in 1.0 blue first.
    Rgb8,
    Jpeg,
}

impl Format {
    fn of(cookie: [u8; 4]) -> Option<Self> {
        match &cookie {
            b"RGB8" => Some(Self::Rgb8),
            b"JPEG" => Some(Self::Jpeg),
            _ => None,
        }
    }

    fn cookie(self) -> &'static [u8; 4] {
        match self {
            Self::Rgb8 => b"RGB8",
            Self::Jpeg => b"JPEG",
        }
    }
}

/// The picture a desk asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Wanted {
    /// None for a format this server does not make.
    pub format: Option<Format>,
    pub width: u16,
    pub height: u16,
    /// Keep the picture's shape inside the size, in place of filling it.
    pub keep_shape: bool,
}

/// The live picture a desk asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StreamAsk {
    pub source: u16,
    /// The version it asks in, which the frames come in.
    pub msex: Msex,
    /// None for a format this server does not make.
    pub format: Option<Format>,
    pub width: u16,
    pub height: u16,
    pub fps: u8,
    /// How long it stands; 0 is one frame alone.
    pub seconds: u8,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Heard {
    /// The desk's name.
    Name(String),
    /// The versions a desk speaks, each its two numbers.
    Client(Vec<(u8, u8)>),
    /// Folders under `parent`; none named is all of them.
    Folders { kind: u8, parent: FolderId, numbers: Vec<u8> },
    /// Looks of `folder`; none named is all of them.
    Elements { kind: u8, folder: FolderId, numbers: Vec<u8> },
    FolderPictures { wanted: Wanted, kind: u8, folders: Vec<FolderId> },
    ElementPictures { wanted: Wanted, kind: u8, folder: FolderId, numbers: Vec<u8> },
    /// The live pictures it could ask for.
    Sources,
    /// A live picture, for a while.
    Stream(StreamAsk),
    /// An MSEX message this server does not know, or one cut short.
    Unknown { cookie: [u8; 4], cut_short: bool },
    /// A message of another layer, or a part of a longer one: left alone.
    Other,
}

/// One message with what an answer needs of it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Message {
    /// The desk's number for this request, repeated in the answer.
    pub request: u16,
    pub msex: Msex,
    pub heard: Heard,
}

/// Why a connection is ended: its bytes are no CITP, or a message says it is
/// longer than any this server takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Broken {
    NotCitp,
    TooLong,
}

/// A connection's bytes, cut into messages.
#[derive(Default)]
pub struct Stream {
    bytes: Vec<u8>,
}

impl Stream {
    pub fn push(&mut self, bytes: &[u8]) {
        self.bytes.extend_from_slice(bytes);
    }

    /// The next whole message; none until its last byte is here.
    pub fn next(&mut self) -> Result<Option<Message>, Broken> {
        let held = &self.bytes;
        if !held.iter().zip(b"CITP").all(|(have, want)| have == want) {
            return Err(Broken::NotCitp);
        }
        if held.len() < HEADER {
            return Ok(None);
        }
        let size = u32::from_le_bytes([held[8], held[9], held[10], held[11]]) as usize;
        if size < HEADER {
            return Err(Broken::NotCitp);
        }
        if size > MAX_HEARD {
            return Err(Broken::TooLong);
        }
        if held.len() < size {
            return Ok(None);
        }
        let message = read(&held[..size]);
        self.bytes.drain(..size);
        Ok(Some(message))
    }
}

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, count: usize) -> Option<&'a [u8]> {
        let (taken, rest) = self.0.split_at_checked(count)?;
        self.0 = rest;
        Some(taken)
    }

    fn u8(&mut self) -> Option<u8> {
        self.take(1).map(|bytes| bytes[0])
    }

    fn u16(&mut self) -> Option<u16> {
        self.take(2).map(|bytes| u16::from_le_bytes([bytes[0], bytes[1]]))
    }

    fn four(&mut self) -> Option<[u8; 4]> {
        self.take(4).map(|bytes| [bytes[0], bytes[1], bytes[2], bytes[3]])
    }

    /// How many follow: a byte before 1.2, two from it on.
    fn count(&mut self, msex: Msex) -> Option<usize> {
        if msex == Msex::V1_2 { self.u16().map(usize::from) } else { self.u8().map(usize::from) }
    }

    /// A folder's place, which 1.0 gives by its number alone.
    fn folder(&mut self, msex: Msex) -> Option<FolderId> {
        if msex == Msex::V1_0 { self.u8().map(|number| [1, number, 0, 0]) } else { self.four() }
    }

    fn numbers(&mut self, msex: Msex) -> Option<Vec<u8>> {
        let count = self.count(msex)?;
        self.take(count).map(<[u8]>::to_vec)
    }

    fn wanted(&mut self) -> Option<Wanted> {
        let format = Format::of(self.four()?);
        let (width, height, flags) = (self.u16()?, self.u16()?, self.u8()?);
        Some(Wanted { format, width, height, keep_shape: flags & 1 != 0 })
    }

    fn text(&mut self) -> String {
        self.0.iter().take_while(|byte| **byte != 0).take(256).map(|byte| char::from(*byte)).collect()
    }
}

fn read(bytes: &[u8]) -> Message {
    let request = u16::from_le_bytes([bytes[6], bytes[7]]);
    let parts = u16::from_le_bytes([bytes[12], bytes[13]]);
    let mut message = Message { request, msex: Msex::V1_0, heard: Heard::Other };
    let mut body = Reader(&bytes[HEADER..]);
    match &bytes[16..20] {
        _ if parts > 1 => {}
        b"PINF" => {
            if body.four().as_ref() == Some(b"PNam") {
                message.heard = Heard::Name(body.text());
            }
        }
        b"MSEX" => {
            let (Some(major), Some(minor), Some(cookie)) = (body.u8(), body.u8(), body.four()) else { return message };
            message.msex = Msex::of(major, minor);
            message.heard = match msex(message.msex, &cookie, &mut body) {
                Some(Some(heard)) => heard,
                Some(None) => Heard::Unknown { cookie, cut_short: false },
                None => Heard::Unknown { cookie, cut_short: true },
            };
        }
        _ => {}
    }
    message
}

/// None for a message cut short, `Some(None)` for one unknown here.
fn msex(version: Msex, cookie: &[u8; 4], body: &mut Reader) -> Option<Option<Heard>> {
    Some(Some(match cookie {
        b"CInf" => {
            let count = body.u8()?;
            let pairs = body.take(usize::from(count) * 2)?;
            Heard::Client(pairs.chunks_exact(2).map(|pair| (pair[1], pair[0])).collect())
        }
        b"GELI" => {
            let kind = body.u8()?;
            let parent = if version == Msex::V1_0 { ROOT } else { body.four()? };
            Heard::Folders { kind, parent, numbers: body.numbers(version)? }
        }
        b"GEIn" => Heard::Elements { kind: body.u8()?, folder: body.folder(version)?, numbers: body.numbers(version)? },
        b"GELT" => {
            let (wanted, kind) = (body.wanted()?, body.u8()?);
            let count = body.count(version)?;
            let folders = (0..count).map(|_| body.folder(version)).collect::<Option<Vec<_>>>()?;
            Heard::FolderPictures { wanted, kind, folders }
        }
        b"GETh" => Heard::ElementPictures {
            wanted: body.wanted()?,
            kind: body.u8()?,
            folder: body.folder(version)?,
            numbers: body.numbers(version)?,
        },
        b"GVSr" => Heard::Sources,
        b"RqSt" => Heard::Stream(StreamAsk {
            source: body.u16()?,
            msex: version,
            format: Format::of(body.four()?),
            width: body.u16()?,
            height: body.u16()?,
            fps: body.u8()?,
            seconds: body.u8()?,
        }),
        _ => return Some(None),
    }))
}

/// What the server says of itself.
pub struct Server<'a> {
    /// The 36 letters that tell this server from every other.
    pub id: &'a str,
    pub product: &'a str,
    pub version: [u8; 3],
    /// Where the layer's channels come from; empty where nobody said.
    pub dmx: &'a str,
}

/// One look as a desk lists it, its number the DMX value that picks it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Element {
    pub number: u8,
    pub name: String,
    /// Grows with every change of its name or picture.
    pub serial: u32,
    pub size: (u16, u16),
}

/// What is on air.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OnAir {
    pub number: u8,
    pub name: String,
    pub playing: bool,
}

/// One message being written; its size is filled in at the end.
struct Writer(Vec<u8>);

impl Writer {
    fn new(layer: &[u8; 4], request: u16) -> Self {
        let mut bytes = Vec::with_capacity(256);
        bytes.extend_from_slice(b"CITP\x01\x00");
        bytes.extend_from_slice(&request.to_le_bytes());
        bytes.extend_from_slice(&[0; 4]);
        bytes.extend_from_slice(&[1, 0, 0, 0]);
        bytes.extend_from_slice(layer);
        Self(bytes)
    }

    fn msex(msex: Msex, cookie: &[u8; 4], request: u16) -> Self {
        let mut writer = Self::new(b"MSEX", request);
        writer.0.extend_from_slice(&[1, msex.minor()]);
        writer.0.extend_from_slice(cookie);
        writer
    }

    fn u8(&mut self, value: u8) {
        self.0.push(value);
    }

    fn u16(&mut self, value: u16) {
        self.0.extend_from_slice(&value.to_le_bytes());
    }

    fn u32(&mut self, value: u32) {
        self.0.extend_from_slice(&value.to_le_bytes());
    }

    fn raw(&mut self, bytes: &[u8]) {
        self.0.extend_from_slice(bytes);
    }

    fn count(&mut self, msex: Msex, count: usize) {
        if msex == Msex::V1_2 { self.u16(count as u16) } else { self.u8(count.min(255) as u8) }
    }

    fn folder(&mut self, msex: Msex, folder: FolderId) {
        if msex == Msex::V1_0 { self.u8(folder[1]) } else { self.raw(&folder) }
    }

    /// Text of a byte a letter, ended by a zero; a letter past them is `?`.
    fn ucs1(&mut self, text: &str) {
        self.0.extend(text.chars().filter(|letter| *letter != '\0').map(|letter| u8::try_from(letter).unwrap_or(b'?')));
        self.u8(0);
    }

    /// Text of two bytes a letter, ended by a zero; a letter past them is `?`.
    fn ucs2(&mut self, text: &str) {
        for letter in text.chars().filter(|letter| *letter != '\0') {
            self.u16(u16::try_from(u32::from(letter)).unwrap_or(u16::from(b'?')));
        }
        self.u16(0);
    }

    fn done(mut self) -> Vec<u8> {
        let size = self.0.len() as u32;
        self.0[8..12].copy_from_slice(&size.to_le_bytes());
        self.0
    }
}

/// The first message on a connection: this server's name.
pub fn name(name: &str) -> Vec<u8> {
    let mut writer = Writer::new(b"PINF", 0);
    writer.raw(b"PNam");
    writer.ucs1(name);
    writer.done()
}

/// What is sent to the multicast groups: where this server listens.
pub fn location(port: u16, name: &str, state: &str) -> Vec<u8> {
    let mut writer = Writer::new(b"PINF", 0);
    writer.raw(b"PLoc");
    writer.u16(port);
    writer.ucs1("MediaServer");
    writer.ucs1(name);
    writer.ucs1(state);
    writer.done()
}

/// What this server is, with its one layer: in 1.0's form as a desk connects,
/// in 1.2's once it has said that it speaks it.
pub fn server(msex: Msex, request: u16, server: &Server) -> Vec<u8> {
    if msex != Msex::V1_2 {
        let mut writer = Writer::msex(Msex::V1_0, b"SInf", request);
        writer.ucs2(server.product);
        writer.raw(&server.version[..2]);
        writer.u8(1);
        writer.ucs1(server.dmx);
        return writer.done();
    }
    let mut writer = Writer::msex(msex, b"SInf", request);
    writer.id(server.id);
    writer.ucs2(server.product);
    writer.raw(&server.version);
    writer.u8(3);
    for version in [Msex::V1_0, Msex::V1_1, Msex::V1_2] {
        writer.raw(&[version.minor(), 1]);
    }
    // The kinds of folder, a bit each: media alone.
    writer.u16(1);
    writer.u8(2);
    writer.raw(b"JPEG");
    writer.raw(b"RGB8");
    // Live pictures.
    writer.u8(2);
    writer.raw(b"JPEG");
    writer.raw(b"RGB8");
    writer.u8(1);
    writer.ucs1(server.dmx);
    writer.done()
}

/// The folders asked for: the one of looks with its count, or none.
pub fn folders(msex: Msex, request: u16, kind: u8, looks: Option<(&str, usize, u32)>) -> Vec<u8> {
    let mut writer = Writer::msex(msex, b"ELIn", request);
    writer.u8(kind);
    writer.count(msex, usize::from(looks.is_some()));
    if let Some((name, count, serial)) = looks {
        writer.folder(msex, LOOKS);
        if msex == Msex::V1_2 {
            writer.u32(serial);
        }
        // One folder alone, so any value of its channel means it.
        writer.raw(&[0, 255]);
        writer.ucs2(name);
        if msex != Msex::V1_0 {
            writer.count(msex, 0);
        }
        writer.count(msex, count);
    }
    writer.done()
}

/// The looks asked for. A look runs on, so its length is 0 frames.
pub fn elements(msex: Msex, request: u16, folder: FolderId, looks: &[&Element]) -> Vec<u8> {
    let looks = if msex == Msex::V1_2 { looks } else { &looks[..looks.len().min(255)] };
    let mut writer = Writer::msex(msex, b"MEIn", request);
    writer.folder(msex, folder);
    writer.count(msex, looks.len());
    for look in looks {
        writer.u8(look.number);
        if msex == Msex::V1_2 {
            writer.u32(look.serial);
        }
        writer.raw(&[look.number, look.number]);
        writer.ucs2(&look.name);
        // Its version, in seconds since 1970: the serial, which grows alike.
        writer.raw(&u64::from(look.serial).to_le_bytes());
        writer.u16(look.size.0);
        writer.u16(look.size.1);
        writer.u32(0);
        writer.u8(60);
    }
    writer.done()
}

/// What the one layer shows, sent a few times a second.
pub fn on_air(msex: Msex, on_air: &OnAir) -> Vec<u8> {
    let msex = if msex == Msex::V1_2 { msex } else { Msex::V1_0 };
    let mut writer = Writer::msex(msex, b"LSta", 0);
    writer.raw(&[1, 0, 0]);
    if msex == Msex::V1_2 {
        writer.u8(MEDIA);
    }
    writer.folder(msex, LOOKS);
    writer.u8(on_air.number);
    writer.ucs2(&on_air.name);
    writer.u32(0);
    writer.u32(0);
    writer.u8(60);
    writer.u32(u32::from(on_air.playing));
    writer.done()
}

/// The folder of looks changed: `changed` are the looks whose name or picture
/// did, `count_changed` that there are more or fewer.
pub fn updated(msex: Msex, changed: &[u8], count_changed: bool) -> Vec<u8> {
    let mut writer = Writer::msex(msex, b"ELUp", 0);
    writer.u8(MEDIA);
    writer.folder(msex, LOOKS);
    writer.u8(u8::from(!changed.is_empty()) | u8::from(count_changed) << 1);
    if msex == Msex::V1_2 {
        let mut set = [0_u8; 32];
        for number in changed {
            set[usize::from(*number) / 8] |= 1 << (number % 8);
        }
        writer.raw(&set);
        writer.raw(&[0; 32]);
    }
    writer.done()
}

/// The answer, from 1.2 on, to a message this server cannot answer.
pub fn refused(request: u16, cookie: [u8; 4]) -> Vec<u8> {
    let mut writer = Writer::msex(Msex::V1_2, b"Nack", request);
    writer.raw(&cookie);
    writer.done()
}

/// The one live picture this server has: what the layers together put out.
pub const OUTPUT: u16 = 1;

/// The live pictures offered: the output at its size, or none.
pub fn sources(msex: Msex, request: u16, output: Option<(u16, u16)>) -> Vec<u8> {
    let mut writer = Writer::msex(msex, b"VSrc", request);
    writer.u16(u16::from(output.is_some()));
    if let Some((width, height)) = output {
        writer.u16(OUTPUT);
        writer.ucs2("Output");
        // The first physical output, and no one layer.
        writer.raw(&[0, 0xff]);
        writer.u16(0);
        writer.u16(width);
        writer.u16(height);
    }
    writer.done()
}

/// One frame of the live picture, for the multicast groups. From 1.2 on it
/// says which server's it is.
pub fn frame(msex: Msex, id: &str, picture: &Picture) -> Vec<u8> {
    let mut writer = Writer::msex(msex, b"StFr", 0);
    if msex == Msex::V1_2 {
        writer.id(id);
    }
    writer.u16(OUTPUT);
    writer.picture(msex, picture);
    writer.done()
}

/// A picture as it goes to a desk: at most [`MAX_PICTURE`] bytes.
pub struct Picture<'a> {
    pub format: Format,
    pub width: u16,
    pub height: u16,
    pub bytes: &'a [u8],
}

impl Writer {
    /// A server's 36 letters.
    fn id(&mut self, id: &str) {
        let mut letters = [b'0'; 36];
        for (place, letter) in letters.iter_mut().zip(id.bytes()) {
            *place = letter;
        }
        self.raw(&letters);
    }

    fn picture(&mut self, msex: Msex, picture: &Picture) {
        self.raw(picture.format.cookie());
        self.u16(picture.width);
        self.u16(picture.height);
        self.u16(picture.bytes.len() as u16);
        if msex == Msex::V1_0 && picture.format == Format::Rgb8 {
            // 1.0 has its colours the other way round.
            self.0.extend(picture.bytes.chunks_exact(3).flat_map(|pixel| [pixel[2], pixel[1], pixel[0]]));
        } else {
            self.raw(picture.bytes);
        }
    }
}

/// The folder's own picture.
pub fn folder_picture(msex: Msex, request: u16, picture: &Picture) -> Vec<u8> {
    let mut writer = Writer::msex(msex, b"ELTh", request);
    writer.u8(MEDIA);
    writer.folder(msex, LOOKS);
    writer.picture(msex, picture);
    writer.done()
}

pub fn element_picture(msex: Msex, request: u16, number: u8, picture: &Picture) -> Vec<u8> {
    let mut writer = Writer::msex(msex, b"EThn", request);
    writer.u8(MEDIA);
    writer.folder(msex, LOOKS);
    writer.u8(number);
    writer.picture(msex, picture);
    writer.done()
}

const _: () = assert!(MAX_PICTURE + MSEX_HEADER + 16 <= 65_536);
/// A frame is one datagram, which carries 65,507 bytes at most.
const _: () = assert!(MAX_PICTURE + MSEX_HEADER + 36 + 2 + 10 <= 65_507);

#[cfg(test)]
#[path = "wire_tests.rs"]
mod tests;
