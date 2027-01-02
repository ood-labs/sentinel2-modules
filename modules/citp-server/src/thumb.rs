//! The pictures' work, done on a worker: a frame read back becomes a look's
//! JPEG, and a look's JPEG becomes the picture a desk asked for, at its size
//! and in its format. A look with no picture yet is drawn as a card with its
//! number. A frame of the live picture becomes one datagram's worth in each
//! format it was asked for.

use image::codecs::jpeg::JpegEncoder;
use image::imageops::{self, FilterType};
use image::{ExtendedColorType, ImageFormat, RgbImage};

use crate::shelf::MOST_JPEG;
use crate::live;
use crate::wire::{Format, Wanted, MAX_PICTURE};

/// A kept picture's sides at most.
pub const KEPT: (u32, u32) = (256, 144);
/// The sides a desk may ask for.
const LEAST: u32 = 16;
const MOST: u32 = 256;
/// The pictures one job makes at most.
pub const BATCH: usize = 8;

/// `source` fitted into `within`, its shape kept, both sides even.
pub fn fitted(source: (u32, u32), within: (u32, u32)) -> (u32, u32) {
    let (width, height) = (source.0.max(1) as f64, source.1.max(1) as f64);
    let scale = (f64::from(within.0) / width).min(f64::from(within.1) / height);
    let even = |side: f64, most: u32| (((side * scale / 2.0).round() as u32) * 2).clamp(2, most);
    (even(width, within.0), even(height, within.1))
}

/// One picture to make for a desk.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Order {
    pub number: u8,
    pub serial: u32,
    pub format: Format,
    pub width: u16,
    pub height: u16,
    pub keep_shape: bool,
}

impl Order {
    /// The order for what a desk wants; none for a format not made here.
    pub fn of(number: u8, serial: u32, wanted: &Wanted) -> Option<Self> {
        let side = |asked: u16| u32::from(asked).clamp(LEAST, MOST) as u16;
        let (format, width, height) = (wanted.format?, side(wanted.width), side(wanted.height));
        Some(Self { number, serial, format, width, height, keep_shape: wanted.keep_shape })
    }
}

/// A picture made: its sides and bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Made {
    pub width: u16,
    pub height: u16,
    pub bytes: Vec<u8>,
}

/// Bytes a job is handed: numbers and runs of bytes, little endian.
#[derive(Default)]
struct Pack(Vec<u8>);

impl Pack {
    fn number(&mut self, number: u32) {
        self.0.extend_from_slice(&number.to_le_bytes());
    }

    fn run(&mut self, bytes: &[u8]) {
        self.number(bytes.len() as u32);
        self.0.extend_from_slice(bytes);
    }
}

struct Unpack<'a>(&'a [u8]);

impl<'a> Unpack<'a> {
    fn number(&mut self) -> Result<u32, String> {
        let (word, rest) = self.0.split_at_checked(4).ok_or("a job cut short")?;
        self.0 = rest;
        Ok(u32::from_le_bytes([word[0], word[1], word[2], word[3]]))
    }

    fn run(&mut self) -> Result<&'a [u8], String> {
        let length = self.number()? as usize;
        let (run, rest) = self.0.split_at_checked(length).ok_or("a job cut short")?;
        self.0 = rest;
        Ok(run)
    }
}

const KEEP: u32 = 1;
const MAKE: u32 = 2;
const STREAM: u32 = 3;

/// Where a frame's rows stand in what was read back.
#[derive(Clone, Copy, Debug)]
pub struct Rows {
    pub width: u32,
    pub height: u32,
    pub pitch: u32,
    pub uv_offset: u32,
}

/// The job that makes a look's JPEG of a frame as the host packed it.
pub fn keep_job(rows: Rows, nv12: &[u8]) -> Vec<u8> {
    let mut pack = Pack::default();
    for number in [KEEP, rows.width, rows.height, rows.pitch, rows.uv_offset] {
        pack.number(number);
    }
    pack.run(nv12);
    pack.0
}

/// The job that makes the live picture's frame in the formats asked for. The
/// JPEG is tried from the quality at place `from` of [`QUALITIES`] down.
pub fn stream_job(rows: Rows, nv12: &[u8], jpeg: bool, rgb: bool, from: usize) -> Vec<u8> {
    let mut pack = Pack::default();
    for number in [STREAM, rows.width, rows.height, rows.pitch, rows.uv_offset, u32::from(jpeg), u32::from(rgb), from as u32] {
        pack.number(number);
    }
    pack.run(nv12);
    pack.0
}

/// What `stream_job` answered: the place of the quality that fitted, and the
/// frame in each format asked for.
pub fn streamed(bytes: &[u8]) -> Result<(usize, Option<Made>, Option<Made>), String> {
    let mut unpack = Unpack(bytes);
    let (place, jpeg, rgb) = (unpack.number()? as usize, unpack.number()? == 1, unpack.number()? == 1);
    let mut pictures = made(unpack.0)?.into_iter();
    Ok((place, if jpeg { pictures.next() } else { None }, if rgb { pictures.next() } else { None }))
}

fn stream(unpack: &mut Unpack) -> Result<Vec<u8>, String> {
    let rows = Rows { width: unpack.number()?, height: unpack.number()?, pitch: unpack.number()?, uv_offset: unpack.number()? };
    let (jpeg, rgb, from) = (unpack.number()? == 1, unpack.number()? == 1, unpack.number()? as usize);
    let picture = rgb_of(rows, unpack.run()?, live::MOST)?;
    let from = from.min(QUALITIES.len() - 1);
    let (place, bytes) = if jpeg { jpeg_from(&picture, MAX_PICTURE, from)? } else { (from, Vec::new()) };
    let mut pack = Pack::default();
    for number in [place as u32, u32::from(jpeg), u32::from(rgb)] {
        pack.number(number);
    }
    let mut add = |size: (u32, u32), bytes: &[u8]| {
        pack.number(size.0);
        pack.number(size.1);
        pack.run(bytes);
    };
    if jpeg {
        add(picture.dimensions(), &bytes);
    }
    if rgb {
        let size = uncompressed(picture.dimensions());
        let sized = if size == picture.dimensions() { picture } else { imageops::resize(&picture, size.0, size.1, FilterType::Triangle) };
        add(size, sized.as_raw());
    }
    Ok(pack.0)
}

/// The job that makes `orders`, each with its look's JPEG, empty for none.
pub fn make_job(orders: &[(Order, Vec<u8>)]) -> Vec<u8> {
    let mut pack = Pack::default();
    pack.number(MAKE);
    pack.number(orders.len() as u32);
    for (order, jpeg) in orders {
        let format = u32::from(order.format == Format::Jpeg);
        for number in [u32::from(order.number), format, u32::from(order.width), u32::from(order.height), u32::from(order.keep_shape)] {
            pack.number(number);
        }
        pack.run(jpeg);
    }
    pack.0
}

/// What `make_job` answered.
pub fn made(bytes: &[u8]) -> Result<Vec<Made>, String> {
    let mut unpack = Unpack(bytes);
    let mut pictures = Vec::new();
    while !unpack.0.is_empty() {
        let (width, height) = (unpack.number()? as u16, unpack.number()? as u16);
        pictures.push(Made { width, height, bytes: unpack.run()?.to_vec() });
    }
    Ok(pictures)
}

/// Runs either job.
pub fn run(input: &[u8]) -> Result<Vec<u8>, String> {
    let mut unpack = Unpack(input);
    match unpack.number()? {
        KEEP => {
            let rows = Rows { width: unpack.number()?, height: unpack.number()?, pitch: unpack.number()?, uv_offset: unpack.number()? };
            let mut picture = rgb_of(rows, unpack.run()?, (MOST, MOST))?;
            loop {
                match jpeg_within(&picture, MOST_JPEG) {
                    // A picture as full as noise is kept smaller.
                    Err(_) if picture.width() > 32 && picture.height() > 32 => {
                        picture = imageops::resize(&picture, picture.width() / 2, picture.height() / 2, FilterType::Triangle);
                    }
                    done => return done,
                }
            }
        }
        MAKE => {
            let mut pack = Pack::default();
            for _ in 0..unpack.number()?.min(BATCH as u32) {
                let (number, jpeg) = (unpack.number()? as u8, unpack.number()? == 1);
                let (within, keep_shape) = ((unpack.number()?, unpack.number()?), unpack.number()? == 1);
                let picture = make(number, unpack.run()?, jpeg, within, keep_shape)?;
                pack.number(u32::from(picture.width));
                pack.number(u32::from(picture.height));
                pack.run(&picture.bytes);
            }
            Ok(pack.0)
        }
        STREAM => stream(&mut unpack),
        other => Err(format!("no job {other}")),
    }
}

fn make(number: u8, kept: &[u8], jpeg: bool, within: (u32, u32), keep_shape: bool) -> Result<Made, String> {
    let within = (within.0.clamp(LEAST, MOST), within.1.clamp(LEAST, MOST));
    // A look with no picture, or one that doesn't open, shows its number.
    let kept = image::load_from_memory_with_format(kept, ImageFormat::Jpeg);
    let picture = kept.map_or_else(|_| card(number, KEPT), image::DynamicImage::into_rgb8);
    let size = if keep_shape { fitted(picture.dimensions(), within) } else { within };
    let size = if jpeg { size } else { uncompressed(size) };
    let sized = if size == picture.dimensions() { picture } else { imageops::resize(&picture, size.0, size.1, FilterType::Triangle) };
    let (width, height) = (sized.width() as u16, sized.height() as u16);
    let bytes = if jpeg { jpeg_within(&sized, MAX_PICTURE)? } else { sized.into_raw() };
    Ok(Made { width, height, bytes })
}

/// Uncompressed, a wide picture passes what one message carries: it goes
/// smaller until it fits.
fn uncompressed(mut size: (u32, u32)) -> (u32, u32) {
    while (size.0 * size.1 * 3) as usize > MAX_PICTURE {
        size = (size.0 * 7 / 8, size.1 * 7 / 8);
    }
    size
}

/// The qualities a JPEG is tried at, the best first.
pub const QUALITIES: [u8; 6] = [85, 70, 50, 30, 15, 5];

/// `picture` as a JPEG of at most `most` bytes, as good as fits.
fn jpeg_within(picture: &RgbImage, most: usize) -> Result<Vec<u8>, String> {
    jpeg_from(picture, most, 0).map(|(_, bytes)| bytes)
}

/// The same from the quality at place `from` down, with the place that fits.
fn jpeg_from(picture: &RgbImage, most: usize, from: usize) -> Result<(usize, Vec<u8>), String> {
    for (place, quality) in QUALITIES.into_iter().enumerate().skip(from) {
        let mut bytes = Vec::new();
        JpegEncoder::new_with_quality(&mut bytes, quality)
            .encode(picture.as_raw(), picture.width(), picture.height(), ExtendedColorType::Rgb8)
            .map_err(|error| error.to_string())?;
        if bytes.len() <= most {
            return Ok((place, bytes));
        }
    }
    Err(format!("the picture passes {most} bytes at every quality"))
}

/// A colour as the host packs it, in BT.709's curve, in sRGB's, which a JPEG
/// and a desk's screen are read in.
fn srgb_of(colour: f32) -> u8 {
    let colour = colour.clamp(0.0, 1.0);
    let light = if colour < 0.081 { colour / 4.5 } else { ((colour + 0.099) / 1.099).powf(1.0 / 0.45) };
    let shown = if light <= 0.003_130_8 { light * 12.92 } else { 1.055 * light.powf(1.0 / 2.4) - 0.055 };
    (shown * 255.0).round() as u8
}

/// [`srgb_of`] at [`STEPS`] places from 0 to 1, four to each of a byte's.
const STEPS: usize = 1024;

thread_local! {
    static SRGB: Vec<u8> = (0..STEPS).map(|step| srgb_of(step as f32 / (STEPS - 1) as f32)).collect();
}

/// The host's NV12 (BT.709, limited range) as red, green and blue.
fn rgb_of(rows: Rows, nv12: &[u8], most: (u32, u32)) -> Result<RgbImage, String> {
    let Rows { width, height, pitch, uv_offset } = rows;
    let (columns, lines, pitch, uv_offset) = (width as usize, height as usize, pitch as usize, uv_offset as usize);
    let short = pitch < columns || nv12.len() < uv_offset + pitch * (lines / 2) || uv_offset < pitch * lines;
    if short || width > most.0 || height > most.1 || width % 2 != 0 || height % 2 != 0 || width == 0 || height == 0 {
        return Err(format!("a frame of {width} by {height} that its {} bytes do not hold", nv12.len()));
    }
    let mut rgb = Vec::with_capacity(columns * lines * 3);
    SRGB.with(|srgb| {
        let shown = |colour: f32| srgb[(colour.clamp(0.0, 1.0) * (STEPS - 1) as f32 + 0.5) as usize];
        for line in 0..lines {
            for column in 0..columns {
                let luma = (f32::from(nv12[line * pitch + column]) - 16.0) / 219.0;
                let at = uv_offset + line / 2 * pitch + column / 2 * 2;
                let (blue, red) = ((f32::from(nv12[at]) - 128.0) / 224.0, (f32::from(nv12[at + 1]) - 128.0) / 224.0);
                let colours = [luma + 1.5748 * red, luma - 0.187_324 * blue - 0.468_124 * red, luma + 1.8556 * blue];
                rgb.extend(colours.map(shown));
            }
        }
    });
    RgbImage::from_raw(width, height, rgb).ok_or_else(|| "a frame of another size".into())
}

/// The ten digits, five lines of three columns each, the top line first.
const DIGITS: [u16; 10] = [
    0b111_101_101_101_111,
    0b010_110_010_010_111,
    0b111_001_111_100_111,
    0b111_001_111_001_111,
    0b101_101_111_001_001,
    0b111_100_111_001_111,
    0b111_100_111_101_111,
    0b111_001_001_001_001,
    0b111_101_111_101_111,
    0b111_101_111_001_111,
];

/// A dark card with a look's number in the middle.
fn card(number: u8, (width, height): (u32, u32)) -> RgbImage {
    let digits: Vec<u16> = number.to_string().bytes().map(|digit| DIGITS[usize::from(digit - b'0')]).collect();
    let dot = height / 10;
    let left = (width - (digits.len() as u32 * 4 - 1) * dot) / 2;
    let top = (height - 5 * dot) / 2;
    RgbImage::from_fn(width, height, |x, y| {
        let (column, line) = ((x.wrapping_sub(left)) / dot, (y.wrapping_sub(top)) / dot);
        let lit = x >= left
            && y >= top
            && line < 5
            && column % 4 < 3
            && digits.get(column as usize / 4).is_some_and(|digit| digit >> (14 - line * 3 - column % 4) & 1 == 1);
        image::Rgb(if lit { [200; 3] } else { [28, 30, 34] })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn order(format: Format, width: u16, height: u16, keep_shape: bool) -> Order {
        Order::of(3, 1, &Wanted { format: Some(format), width, height, keep_shape }).unwrap()
    }

    fn one(order: Order, jpeg: Vec<u8>) -> Made {
        made(&run(&make_job(&[(order, jpeg)])).unwrap()).unwrap().remove(0)
    }

    /// A frame of one colour as the host packs it: its Y rows, then CbCr.
    fn frame(rows: Rows, luma: u8, blue: u8, red: u8) -> Vec<u8> {
        let mut bytes = vec![luma; (rows.pitch * rows.height) as usize];
        bytes.extend([blue, red].repeat((rows.pitch * rows.height / 4) as usize));
        bytes
    }

    #[test]
    fn a_frame_becomes_a_looks_jpeg_with_its_colours() {
        let rows = Rows { width: 256, height: 144, pitch: 256, uv_offset: 256 * 144 };
        // BT.709's red, green, blue, white and black, in limited range. Near black sRGB
        // rises three times as fast, so a packed step of rounding shows as more.
        for (yuv, colour) in [
            ((63, 102, 240), [255, 0, 0]),
            ((173, 42, 26), [0, 255, 0]),
            ((32, 240, 118), [0, 0, 255]),
            ((235, 128, 128), [255, 255, 255]),
            ((16, 128, 128), [0, 0, 0]),
        ] {
            let jpeg = run(&keep_job(rows, &frame(rows, yuv.0, yuv.1, yuv.2))).unwrap();
            assert!(jpeg.len() <= MOST_JPEG);
            let made = one(order(Format::Rgb8, 256, 144, true), jpeg);
            assert_eq!((made.width, made.height), (196, 110), "uncompressed, it goes smaller to fit one message");
            assert_eq!(made.bytes.len(), 196 * 110 * 3);
            let middle = &made.bytes[made.bytes.len() / 2 / 3 * 3..][..3];
            assert!(middle.iter().zip(colour).all(|(have, want): (&u8, u8)| have.abs_diff(want) <= 5), "{middle:?} for {colour:?}");
        }
        assert!(run(&keep_job(rows, &[0; 100])).is_err());
        assert!(run(&keep_job(Rows { pitch: 8, ..rows }, &frame(rows, 1, 1, 1))).is_err());
    }

    #[test]
    fn a_colour_is_as_dark_on_the_desk_as_in_the_look() {
        // sRGB's 30, 60, 160 and 200 as BT.709 writes them.
        for (packed, shown) in [(0.0584, 30), (0.1737, 60), (0.5876, 160), (0.7595, 200), (0.0, 0), (1.0, 255)] {
            assert!(srgb_of(packed).abs_diff(shown) <= 1, "{packed}: {}", srgb_of(packed));
        }
    }

    /// Noise is the most a picture holds: it still fits its slot and message.
    #[test]
    fn the_fullest_picture_fits_its_slot() {
        let rows = Rows { width: 256, height: 144, pitch: 256, uv_offset: 256 * 144 };
        let mut seed = 1_u32;
        let noise: Vec<u8> = (0..256 * 216).map(|_| { seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223); (seed >> 24) as u8 }).collect();
        let jpeg = run(&keep_job(rows, &noise)).unwrap();
        assert!(jpeg.len() <= MOST_JPEG, "{}", jpeg.len());
        let made = one(order(Format::Jpeg, 256, 256, false), jpeg);
        assert_eq!((made.width, made.height), (256, 256), "a desk has the size it asked for all the same");
        assert!(made.bytes.len() <= MAX_PICTURE);
    }

    #[test]
    fn a_live_frame_fits_one_datagram_in_each_format() {
        let rows = Rows { width: 640, height: 360, pitch: 768, uv_offset: 768 * 360 };
        let both = |bytes: &[u8], from: usize| streamed(&run(&stream_job(rows, bytes, true, true, from)).unwrap()).unwrap();
        let (place, jpeg, rgb) = both(&frame(rows, 63, 102, 240), 0);
        let (jpeg, rgb) = (jpeg.unwrap(), rgb.unwrap());
        assert_eq!((place, jpeg.width, jpeg.height), (0, 640, 360));
        let open = image::load_from_memory_with_format(&jpeg.bytes, ImageFormat::Jpeg).unwrap().into_rgb8();
        assert!(open.get_pixel(320, 180).0.iter().zip([255, 0, 0]).all(|(have, want): (&u8, u8)| have.abs_diff(want) <= 4));
        assert_eq!(rgb.bytes.len(), usize::from(rgb.width) * usize::from(rgb.height) * 3);
        assert!(rgb.bytes.len() <= MAX_PICTURE && rgb.width > 180, "{} by {}", rgb.width, rgb.height);
        // The fullest picture goes down in quality, and the next one starts there.
        let mut seed = 1_u32;
        let noise: Vec<u8> = (0..768 * 540).map(|_| { seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223); (seed >> 24) as u8 }).collect();
        let (place, jpeg, _) = both(&noise, 0);
        let jpeg = jpeg.unwrap();
        assert!(place > 0 && jpeg.bytes.len() <= MAX_PICTURE, "{place}: {}", jpeg.bytes.len());
        assert_eq!(both(&noise, place).1, Some(jpeg));
        let (place, jpeg, rgb) = streamed(&run(&stream_job(rows, &noise, false, true, 9)).unwrap()).unwrap();
        assert!(place < QUALITIES.len() && jpeg.is_none() && rgb.is_some());
        assert!(run(&stream_job(Rows { width: 642, ..rows }, &noise, true, false, 0)).is_err());
    }

    #[test]
    fn a_picture_comes_at_the_size_asked_for() {
        let made = one(order(Format::Jpeg, 128, 128, true), Vec::new());
        assert_eq!((made.width, made.height), (128, 72), "its shape kept inside the size");
        assert_eq!(&made.bytes[..2], [0xff, 0xd8]);
        let made = one(order(Format::Rgb8, 64, 64, false), Vec::new());
        assert_eq!((made.width, made.height, made.bytes.len()), (64, 64, 64 * 64 * 3), "or the size filled");
        let made = one(order(Format::Rgb8, 0, 60_000, false), Vec::new());
        assert_eq!((made.width, made.height), (16, 256), "within what a desk may ask for");
        assert_eq!(fitted((1080, 1920), KEPT), (82, 144));
        assert_eq!(fitted((0, 0), KEPT), (144, 144));
        assert!(Order::of(1, 1, &Wanted { format: None, width: 9, height: 9, keep_shape: true }).is_none());
    }

    #[test]
    fn a_card_shows_its_looks_number_and_no_two_are_alike() {
        let cards: Vec<RgbImage> = (0..64).map(|number| card(number, KEPT)).collect();
        for (index, one) in cards.iter().enumerate() {
            assert!(cards[index + 1..].iter().all(|other| other != one), "{index}");
        }
        // A 1 of one digit: its foot is lit across, its top left is not.
        let lit = |x: u32, y: u32| cards[1].get_pixel(x, y)[0] == 200;
        let (left, top) = ((256 - 3 * 14) / 2, (144 - 5 * 14) / 2);
        assert!([0, 14, 28].into_iter().all(|x| lit(left + x, top + 4 * 14)) && !lit(left, top) && lit(left + 14, top));
    }

    #[test]
    fn a_job_that_is_no_job_is_refused() {
        for bytes in [&[][..], &[1, 0], &[9, 0, 0, 0], &[2, 0, 0, 0, 1, 0, 0, 0], &[1, 0, 0, 0, 255, 255, 255, 255]] {
            assert!(run(bytes).is_err(), "{bytes:?}");
        }
        let card = one(order(Format::Jpeg, 64, 64, true), Vec::new());
        assert_eq!(one(order(Format::Jpeg, 64, 64, true), b"no jpeg".to_vec()), card, "a kept picture that doesn't open shows the look's number");
    }
}
