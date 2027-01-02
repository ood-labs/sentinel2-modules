//! Each message against bytes written out by hand from the specification's
//! tables, both ways and in each version; then cut, swollen and foreign ones.

use super::*;

/// Bytes from hexadecimal words and `'letters'`, spaces between them.
fn bytes(text: &str) -> Vec<u8> {
    let mut out = Vec::new();
    for word in text.split_whitespace() {
        match word.strip_prefix('\'') {
            Some(letters) => out.extend_from_slice(letters.as_bytes()),
            None => out.extend(word.as_bytes().chunks(2).map(|pair| u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap())),
        }
    }
    out
}

/// A desk's MSEX message, request 7, its size filled in.
fn asked(minor: u8, body: &str) -> Vec<u8> {
    let mut message = bytes("'CITP 0100 0700 00000000 0100 0000 'MSEX 01");
    message.push(minor);
    message.extend(bytes(body));
    let size = message.len() as u32;
    message[8..12].copy_from_slice(&size.to_le_bytes());
    message
}

fn heard(message: &[u8]) -> Message {
    let mut stream = Stream::default();
    stream.push(message);
    let message = stream.next().unwrap().expect("a whole message");
    assert_eq!(stream.next(), Ok(None), "and nothing after it");
    message
}

#[test]
fn a_desk_is_heard_in_each_version() {
    let is = |minor: u8, body: &str, version: Msex, what: Heard| {
        assert_eq!(heard(&asked(minor, body)), Message { request: 7, msex: version, heard: what }, "1.{minor} {body}");
    };
    is(2, "'CInf 03 0001 0101 0201 ffff", Msex::V1_2, Heard::Client(vec![(1, 0), (1, 1), (1, 2)]));

    let folders = |numbers: &[u8]| Heard::Folders { kind: 1, parent: ROOT, numbers: numbers.to_vec() };
    is(0, "'GELI 01 00", Msex::V1_0, folders(&[]));
    is(0, "'GELI 01 02 0005", Msex::V1_0, folders(&[0, 5]));
    is(1, "'GELI 01 00000000 01 00", Msex::V1_1, folders(&[0]));
    is(2, "'GELI 01 00000000 0100 00", Msex::V1_2, folders(&[0]));
    is(2, "'GELI 02 01030000 0000", Msex::V1_2, Heard::Folders { kind: 2, parent: [1, 3, 0, 0], numbers: vec![] });

    let looks = |numbers: &[u8]| Heard::Elements { kind: 1, folder: LOOKS, numbers: numbers.to_vec() };
    is(0, "'GEIn 01 00 00", Msex::V1_0, looks(&[]));
    is(1, "'GEIn 01 01000000 02 0104", Msex::V1_1, looks(&[1, 4]));
    is(2, "'GEIn 01 01000000 0200 0104", Msex::V1_2, looks(&[1, 4]));

    let wanted = Wanted { format: Some(Format::Jpeg), width: 128, height: 72, keep_shape: true };
    let picture = |numbers: &[u8]| Heard::ElementPictures { wanted, kind: 1, folder: LOOKS, numbers: numbers.to_vec() };
    is(0, "'GETh 'JPEG 8000 4800 01 01 00 01 03", Msex::V1_0, picture(&[3]));
    is(1, "'GETh 'JPEG 8000 4800 01 01 01000000 01 03", Msex::V1_1, picture(&[3]));
    is(2, "'GETh 'JPEG 8000 4800 01 01 01000000 0100 03", Msex::V1_2, picture(&[3]));
    let plain = Wanted { format: Some(Format::Rgb8), keep_shape: false, ..wanted };
    is(0, "'GELT 'RGB8 8000 4800 00 01 01 00", Msex::V1_0, Heard::FolderPictures { wanted: plain, kind: 1, folders: vec![LOOKS] });
    is(2, "'GELT 'RGB8 8000 4800 00 01 0100 01000000", Msex::V1_2, Heard::FolderPictures { wanted: plain, kind: 1, folders: vec![LOOKS] });
    let png = Wanted { format: None, ..plain };
    is(2, "'GELT 'PNG 20 8000 4800 00 01 0000", Msex::V1_2, Heard::FolderPictures { wanted: png, kind: 1, folders: vec![] });

    is(1, "'GVSr", Msex::V1_1, Heard::Sources);
    let live = |msex: Msex, format: Option<Format>| {
        Heard::Stream(StreamAsk { source: 1, msex, format, width: 320, height: 180, fps: 15, seconds: 5 })
    };
    is(0, "'RqSt 0100 'JPEG 4001 b400 0f 05", Msex::V1_0, live(Msex::V1_0, Some(Format::Jpeg)));
    is(1, "'RqSt 0100 'RGB8 4001 b400 0f 05", Msex::V1_1, live(Msex::V1_1, Some(Format::Rgb8)));
    is(2, "'RqSt 0100 'fJPG 4001 b400 0f 05", Msex::V1_2, live(Msex::V1_2, None));
    is(2, "'Zzzz 0102", Msex::V1_2, Heard::Unknown { cookie: *b"Zzzz", cut_short: false });
    is(9, "'GVSr", Msex::V1_2, Heard::Sources);

    let name = heard(&bytes("'CITP 0100 0000 1f000000 0100 0000 'PINF 'PNam 'Desk 20 'A 00"));
    assert_eq!(name.heard, Heard::Name("Desk A".into()));
    assert_eq!(heard(&bytes("'CITP 0100 0000 14000000 0100 0000 'SDMX")).heard, Heard::Other);
}

/// Every message a desk sends, cut at every length: the ones the size covers
/// read as cut short, and none ends the program.
#[test]
fn a_message_cut_short_is_said_so() {
    for (minor, body) in [
        (2, "'CInf 03 0001 0101 0201"),
        (0, "'GELI 01 02 0005"),
        (2, "'GELI 01 00000000 0100 00"),
        (2, "'GEIn 01 01000000 0200 0104"),
        (2, "'GETh 'JPEG 8000 4800 01 01 01000000 0100 03"),
        (2, "'GELT 'RGB8 8000 4800 00 01 0200 01000000 01010000"),
    ] {
        let whole = asked(minor, body);
        for length in MSEX_HEADER..whole.len() {
            let mut cut = whole[..length].to_vec();
            cut[8..12].copy_from_slice(&(length as u32).to_le_bytes());
            assert!(matches!(heard(&cut).heard, Heard::Unknown { cut_short: true, .. }), "{body} cut at {length}");
        }
        for length in HEADER..MSEX_HEADER {
            let mut cut = whole[..length].to_vec();
            cut[8..12].copy_from_slice(&(length as u32).to_le_bytes());
            assert_eq!(heard(&cut).heard, Heard::Other);
        }
    }
}

#[test]
fn a_connections_bytes_are_cut_into_messages_however_they_arrive() {
    let two = [asked(1, "'GVSr"), asked(2, "'GEIn 01 01000000 0100 04")].concat();
    for piece in [1, 3, 19, 20, 21, 27, two.len()] {
        let mut stream = Stream::default();
        let mut messages = Vec::new();
        for part in two.chunks(piece) {
            stream.push(part);
            while let Some(message) = stream.next().unwrap() {
                messages.push(message.heard);
            }
        }
        assert_eq!(messages, [Heard::Sources, Heard::Elements { kind: 1, folder: LOOKS, numbers: vec![4] }], "in pieces of {piece}");
    }
}

#[test]
fn a_connection_that_is_no_citp_or_never_ends_a_message_is_ended() {
    let next = |bytes: &[u8]| {
        let mut stream = Stream::default();
        stream.push(bytes);
        stream.next()
    };
    assert_eq!(next(b"GET / HTTP/1.1\r\n"), Err(Broken::NotCitp));
    assert_eq!(next(b"CX"), Err(Broken::NotCitp), "as soon as a letter differs");
    assert_eq!(next(b"CIT"), Ok(None));
    assert_eq!(next(&bytes("'CITP 0100 0000 13000000 0100 0000 'MSEX")), Err(Broken::NotCitp), "shorter than its header");
    assert_eq!(next(&bytes("'CITP 0100 0000 00000100 0100 0000 'MSEX")), Ok(None), "65,536 bytes may come");
    assert_eq!(next(&bytes("'CITP 0100 0000 01000100 0100 0000 'MSEX")), Err(Broken::TooLong));
    assert_eq!(next(&bytes("'CITP 0100 0000 ffffffff 0100 0000 'MSEX")), Err(Broken::TooLong));
    assert_eq!(next(&bytes("'CITP 0100 0000 14000000 0200 0000 'MSEX")).unwrap().unwrap().heard, Heard::Other, "a part of a longer one");
}

#[test]
fn the_versions_a_desk_names_give_the_one_both_speak() {
    assert_eq!(Msex::common(&[(1, 0), (1, 1), (1, 2)]), Msex::V1_2);
    assert_eq!(Msex::common(&[(1, 0), (1, 1)]), Msex::V1_1);
    assert_eq!(Msex::common(&[(1, 3)]), Msex::V1_2);
    assert_eq!(Msex::common(&[]), Msex::V1_2, "this message is 1.2's own");
}

fn is(written: Vec<u8>, header: &str, body: &str) {
    let mut expected = bytes("'CITP 0100");
    let (request, layer) = header.split_once(' ').unwrap();
    expected.extend(bytes(request));
    expected.extend([0; 4]);
    expected.extend(bytes("0100 0000"));
    expected.extend(bytes(layer));
    expected.extend(bytes(body));
    let size = expected.len() as u32;
    expected[8..12].copy_from_slice(&size.to_le_bytes());
    assert_eq!(written, expected, "{header} {body}");
}

#[test]
fn the_server_names_itself() {
    is(name("Main"), "0000 'PINF", "'PNam 'Main 00");
    is(location(0x1234, "Main", "Ready"), "0000 'PINF", "'PLoc 3412 'MediaServer 00 'Main 00 'Ready 00");
    let id = "0123456789abcdef0123456789abcdef0123";
    let us = Server { id, product: "S2", version: [0, 1, 56], dmx: "ArtNet/0/0/1" };
    let old = "'SInf 5300 3200 0000 00 01 01 'ArtNet/0/0/1 00";
    is(server(Msex::V1_0, 0, &us), "0000 'MSEX", &format!("0100 {old}"));
    is(server(Msex::V1_1, 0, &us), "0000 'MSEX", &format!("0100 {old}"));
    is(
        server(Msex::V1_2, 9, &us),
        "0900 'MSEX",
        &format!("0102 'SInf '{id} 5300 3200 0000 00 01 38 03 0001 0101 0201 0100 02 'JPEG 'RGB8 02 'JPEG 'RGB8 01 'ArtNet/0/0/1 00"),
    );
}

#[test]
fn the_folder_and_its_looks_are_listed_in_each_version() {
    let folder = Some(("Lo", 2, 0x0102_0304));
    is(folders(Msex::V1_0, 7, 1, folder), "0700 'MSEX", "0100 'ELIn 01 01 00 00ff 4c00 6f00 0000 02");
    is(folders(Msex::V1_1, 7, 1, folder), "0700 'MSEX", "0101 'ELIn 01 01 01000000 00ff 4c00 6f00 0000 00 02");
    is(folders(Msex::V1_2, 7, 1, folder), "0700 'MSEX", "0102 'ELIn 01 0100 01000000 04030201 00ff 4c00 6f00 0000 0000 0200");
    is(folders(Msex::V1_2, 7, 2, None), "0700 'MSEX", "0102 'ELIn 02 0000");

    let look = Element { number: 5, name: "Hi".into(), serial: 3, size: (1920, 1080) };
    let tail = "4800 6900 0000 0300000000000000 8007 3804 00000000 3c";
    is(elements(Msex::V1_0, 7, LOOKS, &[&look]), "0700 'MSEX", &format!("0100 'MEIn 00 01 05 0505 {tail}"));
    is(elements(Msex::V1_1, 7, LOOKS, &[&look]), "0700 'MSEX", &format!("0101 'MEIn 01000000 01 05 0505 {tail}"));
    is(elements(Msex::V1_2, 7, LOOKS, &[&look]), "0700 'MSEX", &format!("0102 'MEIn 01000000 0100 05 03000000 0505 {tail}"));
    let many: Vec<Element> = (0..=255).map(|number| Element { number, ..look.clone() }).collect();
    let many: Vec<&Element> = many.iter().collect();
    assert_eq!(elements(Msex::V1_1, 0, LOOKS, &many)[MSEX_HEADER + 4], 255, "a byte counts no further");
    assert_eq!(elements(Msex::V1_2, 0, LOOKS, &many)[MSEX_HEADER + 4..][..2], [0, 1]);
}

#[test]
fn what_is_on_air_and_what_changed_is_said_in_each_version() {
    let shown = OnAir { number: 5, name: "Hi".into(), playing: true };
    let tail = "05 4800 6900 0000 00000000 00000000 3c 01000000";
    is(on_air(Msex::V1_0, &shown), "0000 'MSEX", &format!("0100 'LSta 01 00 00 00 {tail}"));
    is(on_air(Msex::V1_1, &shown), "0000 'MSEX", &format!("0100 'LSta 01 00 00 00 {tail}"));
    is(on_air(Msex::V1_2, &shown), "0000 'MSEX", &format!("0102 'LSta 01 00 00 01 01000000 {tail}"));

    is(updated(Msex::V1_0, &[], true), "0000 'MSEX", "0100 'ELUp 01 00 02");
    is(updated(Msex::V1_1, &[1], false), "0000 'MSEX", "0101 'ELUp 01 01000000 01");
    let sets = format!("0201 {} {}", "00".repeat(30), "00".repeat(32));
    is(updated(Msex::V1_2, &[1, 8], true), "0000 'MSEX", &format!("0102 'ELUp 01 01000000 03 {sets}"));
    is(refused(7, *b"GEfx"), "0700 'MSEX", "0102 'Nack 'GEfx");
}

#[test]
fn the_live_picture_is_offered_and_sent_in_each_version() {
    is(sources(Msex::V1_1, 7, None), "0700 'MSEX", "0101 'VSrc 0000");
    let output = "0100 0100 4f00 7500 7400 7000 7500 7400 0000 00 ff 0000 8007 3804";
    is(sources(Msex::V1_0, 7, Some((1920, 1080))), "0700 'MSEX", &format!("0100 'VSrc {output}"));
    is(sources(Msex::V1_2, 7, Some((1920, 1080))), "0700 'MSEX", &format!("0102 'VSrc {output}"));

    let id = "0123456789abcdef0123456789abcdef0123";
    let rgb = Picture { format: Format::Rgb8, width: 2, height: 1, bytes: &[1, 2, 3, 4, 5, 6] };
    is(frame(Msex::V1_0, id, &rgb), "0000 'MSEX", "0100 'StFr 0100 'RGB8 0200 0100 0600 030201 060504");
    is(frame(Msex::V1_1, id, &rgb), "0000 'MSEX", "0101 'StFr 0100 'RGB8 0200 0100 0600 010203 040506");
    is(frame(Msex::V1_2, id, &rgb), "0000 'MSEX", &format!("0102 'StFr '{id} 0100 'RGB8 0200 0100 0600 010203 040506"));
    let jpeg = Picture { format: Format::Jpeg, width: 2, height: 1, bytes: &[0xff, 0xd8] };
    is(frame(Msex::V1_0, id, &jpeg), "0000 'MSEX", "0100 'StFr 0100 'JPEG 0200 0100 0200 ffd8");
    let full = Picture { bytes: &vec![0; MAX_PICTURE], ..jpeg };
    assert!(frame(Msex::V1_2, id, &full).len() <= 65_507, "one datagram");
}

#[test]
fn a_pictures_colours_turn_round_in_1_0_alone() {
    let rgb = Picture { format: Format::Rgb8, width: 2, height: 1, bytes: &[1, 2, 3, 4, 5, 6] };
    is(element_picture(Msex::V1_0, 7, 5, &rgb), "0700 'MSEX", "0100 'EThn 01 00 05 'RGB8 0200 0100 0600 030201 060504");
    is(element_picture(Msex::V1_1, 7, 5, &rgb), "0700 'MSEX", "0101 'EThn 01 01000000 05 'RGB8 0200 0100 0600 010203 040506");
    is(folder_picture(Msex::V1_2, 7, &rgb), "0700 'MSEX", "0102 'ELTh 01 01000000 'RGB8 0200 0100 0600 010203 040506");
    let jpeg = Picture { format: Format::Jpeg, width: 2, height: 1, bytes: &[0xff, 0xd8] };
    is(element_picture(Msex::V1_0, 7, 5, &jpeg), "0700 'MSEX", "0100 'EThn 01 00 05 'JPEG 0200 0100 0200 ffd8");
}

#[test]
fn a_letter_a_desk_cannot_hold_is_a_question_mark() {
    is(name("B\u{fc}hne \u{1f3ad}"), "0000 'PINF", "'PNam 'B fc 'hne 20 '? 00");
    is(folders(Msex::V1_0, 0, 1, Some(("\u{4e16}\u{1f3ad}", 0, 0))), "0000 'MSEX", "0100 'ELIn 01 01 00 00ff 164e 3f00 0000 00");
}
