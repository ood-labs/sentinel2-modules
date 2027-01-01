//! glTF 2.0 read piece by piece, so a file larger than the module's memory
//! still opens: only the document, one piece of a stream and the sparse
//! changes are held at once.
//!
//! glTF is right-handed with Y up and counter-clockwise fronts; the form is
//! left-handed with Y up and clockwise ones. Z is turned about and each
//! triangle's order reversed. Vertices stand in the model's space, each
//! object's place put into them.

use std::collections::{BTreeMap, BTreeSet};

use serde::Deserialize;

use crate::bindings::exports::sentinel::mesh::reader::Note;
use crate::bindings::sentinel::mesh::types::{
    Alpha, Bounds, Description, Group, Material, Object, Picture, PictureFormat, PictureUse, Stream, StreamSize,
};

pub trait Files {
    fn size(&self, file: &str) -> Result<u64, String>;
    fn read(&self, file: &str, offset: u64, length: u32) -> Result<Vec<u8>, String>;
}

pub trait Out {
    fn begin(&mut self, what: &Description) -> Result<(), String>;
    fn write(&mut self, stream: &Stream, offset: u64, bytes: &[u8]) -> Result<(), String>;
    fn write_picture(&mut self, picture: u32, offset: u64, bytes: &[u8]) -> Result<(), String>;
    fn progress(&mut self, done: u64, of: u64) -> bool;
}

/// The most of a file's document held: its JSON.
const MAX_DOCUMENT: u64 = 64 << 20;
/// The bytes read or written in one call.
const PIECE: u64 = 4 << 20;
/// The vertices or indices turned at once; a whole number of triangles.
const ELEMENTS: u64 = 49_152;
const VERTEX: usize = 64;

type Matrix = [f64; 16];
const HERE: Matrix = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0];

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct Document {
    asset: Asset,
    scene: Option<usize>,
    scenes: Vec<Scene>,
    nodes: Vec<Node>,
    meshes: Vec<Mesh>,
    accessors: Vec<Accessor>,
    buffer_views: Vec<View>,
    buffers: Vec<Buffer>,
    materials: Vec<JsonMaterial>,
    textures: Vec<Texture>,
    images: Vec<Image>,
    skins: Vec<serde_json::Value>,
    animations: Vec<serde_json::Value>,
    cameras: Vec<serde_json::Value>,
    extensions_required: Vec<String>,
    extensions: Extensions,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Asset {
    version: String,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Extensions {
    #[serde(rename = "KHR_lights_punctual")]
    lights: Option<Lights>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Lights {
    lights: Vec<serde_json::Value>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Scene {
    nodes: Vec<usize>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Node {
    name: String,
    children: Vec<usize>,
    mesh: Option<usize>,
    matrix: Option<Matrix>,
    translation: Option<[f64; 3]>,
    rotation: Option<[f64; 4]>,
    scale: Option<[f64; 3]>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Mesh {
    primitives: Vec<Primitive>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Primitive {
    attributes: BTreeMap<String, usize>,
    indices: Option<usize>,
    material: Option<usize>,
    mode: Option<u32>,
    targets: Vec<serde_json::Value>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Accessor {
    buffer_view: Option<usize>,
    #[serde(default)]
    byte_offset: u64,
    component_type: u32,
    #[serde(default)]
    normalized: bool,
    count: u64,
    #[serde(rename = "type")]
    shape: String,
    sparse: Option<Sparse>,
}

#[derive(Deserialize)]
struct Sparse {
    count: u64,
    indices: SparsePart,
    values: SparsePart,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SparsePart {
    buffer_view: usize,
    #[serde(default)]
    byte_offset: u64,
    #[serde(default)]
    component_type: u32,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct View {
    buffer: usize,
    #[serde(default)]
    byte_offset: u64,
    byte_length: u64,
    byte_stride: Option<u64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Buffer {
    uri: Option<String>,
    byte_length: u64,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct JsonMaterial {
    name: String,
    pbr_metallic_roughness: Pbr,
    normal_texture: Option<TextureUse>,
    occlusion_texture: Option<TextureUse>,
    emissive_texture: Option<TextureUse>,
    emissive_factor: [f32; 3],
    alpha_mode: String,
    alpha_cutoff: Option<f32>,
    double_sided: bool,
    extensions: MaterialExtensions,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct MaterialExtensions {
    #[serde(rename = "KHR_materials_emissive_strength")]
    emissive_strength: Option<EmissiveStrength>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct EmissiveStrength {
    #[serde(default = "one")]
    emissive_strength: f32,
}

fn one() -> f32 {
    1.0
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct Pbr {
    base_color_factor: Option<[f32; 4]>,
    metallic_factor: Option<f32>,
    roughness_factor: Option<f32>,
    base_color_texture: Option<TextureUse>,
    metallic_roughness_texture: Option<TextureUse>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TextureUse {
    index: usize,
    #[serde(default)]
    tex_coord: u32,
    scale: Option<f32>,
    strength: Option<f32>,
    #[serde(default)]
    extensions: UseExtensions,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct UseExtensions {
    #[serde(rename = "KHR_texture_transform")]
    transform: Option<TextureTransform>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct TextureTransform {
    offset: Option<[f32; 2]>,
    rotation: f32,
    scale: Option<[f32; 2]>,
    tex_coord: Option<u32>,
}

#[derive(Deserialize)]
struct Texture {
    source: Option<usize>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct Image {
    name: String,
    uri: Option<String>,
    buffer_view: Option<usize>,
}

/// Where a run of bytes is: in a file, or in the document itself.
#[derive(Clone)]
enum Bytes {
    File { name: String, from: u64, size: u64 },
    Held(std::rc::Rc<Vec<u8>>),
}

impl Bytes {
    fn size(&self) -> u64 {
        match self {
            Bytes::File { size, .. } => *size,
            Bytes::Held(bytes) => bytes.len() as u64,
        }
    }

    /// Exactly `length` bytes from `offset`.
    fn read(&self, files: &dyn Files, offset: u64, length: u64) -> Result<Vec<u8>, String> {
        let end = offset.checked_add(length).filter(|end| *end <= self.size());
        let end = end.ok_or_else(|| format!("{length} bytes at {offset} are past its {} bytes", self.size()))?;
        match self {
            Bytes::Held(bytes) => Ok(bytes[offset as usize..end as usize].to_vec()),
            Bytes::File { name, from, .. } => {
                let mut read = Vec::with_capacity(length as usize);
                while (read.len() as u64) < length {
                    let at = offset + read.len() as u64;
                    let piece = files.read(name, from + at, (length - read.len() as u64).min(PIECE) as u32)?;
                    if piece.is_empty() {
                        return Err(format!("{name} ends early"));
                    }
                    read.extend(piece);
                }
                Ok(read)
            }
        }
    }
}

struct Open {
    document: Document,
    /// The document's own bytes after it, a .glb's.
    beside: Option<Bytes>,
}

fn word(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
}

fn open(files: &dyn Files, file: &str) -> Result<Open, String> {
    let whole = Bytes::File { name: file.into(), from: 0, size: files.size(file)? };
    let head = whole.read(files, 0, whole.size().min(20))?;
    let (json, beside) = if head.starts_with(b"glTF") {
        if head.len() < 20 || word(&head, 16) != 0x4E4F_534A {
            return Err("the .glb file has no document".into());
        }
        if word(&head, 4) != 2 {
            return Err(format!("it is glTF version {}; save it as version 2", word(&head, 4)));
        }
        let length = u64::from(word(&head, 12));
        if length > MAX_DOCUMENT {
            return Err(format!("its document is {length} bytes, where {MAX_DOCUMENT} is the most"));
        }
        let json = whole.read(files, 20, length)?;
        let next = 20 + length.next_multiple_of(4);
        let mut beside = None;
        if next + 8 <= whole.size() {
            let chunk = whole.read(files, next, 8)?;
            if word(&chunk, 4) == 0x004E_4942 {
                let size = u64::from(word(&chunk, 0)).min(whole.size() - next - 8);
                beside = Some(Bytes::File { name: file.into(), from: next + 8, size });
            }
        }
        (json, beside)
    } else {
        if whole.size() > MAX_DOCUMENT {
            return Err(format!("its document is {} bytes, where {MAX_DOCUMENT} is the most", whole.size()));
        }
        (whole.read(files, 0, whole.size())?, None)
    };
    let document: Document =
        serde_json::from_slice(&json).map_err(|error| format!("its document could not be read: {error}"))?;
    if !document.asset.version.starts_with("2.") {
        return Err(format!("it is glTF version {:?}; save it as version 2", document.asset.version));
    }
    for needed in &document.extensions_required {
        let why = match needed.as_str() {
            "KHR_draco_mesh_compression" => "its triangles are packed with Draco; export it without compression",
            "EXT_meshopt_compression" | "KHR_meshopt_compression" => {
                "its triangles are packed with meshopt; export it without compression"
            }
            "KHR_texture_basisu" => "its pictures are KTX2; export them as PNG or JPEG",
            "EXT_texture_webp" => "its pictures are WebP; export them as PNG or JPEG",
            "KHR_mesh_quantization" | "KHR_texture_transform" | "KHR_lights_punctual" => continue,
            // How a surface looks: read without it, the shape is whole.
            other if other.starts_with("KHR_materials_") => continue,
            other => return Err(format!("it needs {other:?}, which this reader does not know")),
        };
        return Err(why.into());
    }
    Ok(Open { document, beside })
}

/// The relative file a uri names, or the bytes it holds.
enum Uri {
    File(String),
    Held(Vec<u8>),
}

fn uri(text: &str) -> Result<Uri, String> {
    if let Some(data) = text.strip_prefix("data:") {
        let (kind, data) = data.split_once(',').ok_or("a data uri has no data")?;
        if !kind.ends_with(";base64") {
            return Err("a data uri is not base64".into());
        }
        return base64(data).map(Uri::Held);
    }
    let bytes = text.as_bytes();
    let (mut name, mut at) = (Vec::new(), 0);
    while at < bytes.len() {
        let hex = (bytes[at] == b'%').then(|| text.get(at + 1..at + 3)).flatten();
        match hex.and_then(|hex| u8::from_str_radix(hex, 16).ok()) {
            Some(byte) => {
                name.push(byte);
                at += 3;
            }
            None => {
                name.push(bytes[at]);
                at += 1;
            }
        }
    }
    let name = String::from_utf8(name).map_err(|_| format!("{text:?} names no file"))?;
    Ok(Uri::File(name.strip_prefix("./").unwrap_or(&name).to_string()))
}

fn base64(text: &str) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::with_capacity(text.len() / 4 * 3);
    let (mut held, mut bits) = (0u32, 0);
    for letter in text.trim_end_matches('=').bytes() {
        let value = match letter {
            b'A'..=b'Z' => letter - b'A',
            b'a'..=b'z' => letter - b'a' + 26,
            b'0'..=b'9' => letter - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            _ => return Err("a data uri is not base64".into()),
        };
        held = held << 6 | u32::from(value);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            bytes.push((held >> bits) as u8);
        }
    }
    Ok(bytes)
}

/// The files beside `file` that it needs.
pub fn companions(files: &dyn Files, file: &str) -> Result<Vec<String>, String> {
    let document = open(files, file)?.document;
    let uris = document.buffers.iter().map(|buffer| &buffer.uri).chain(document.images.iter().map(|image| &image.uri));
    let mut names = BTreeSet::new();
    for text in uris.flatten().filter(|text| !text.starts_with("data:")) {
        if let Uri::File(name) = uri(text)? {
            names.insert(name);
        }
    }
    Ok(names.into_iter().collect())
}

/// The document's numbers, by accessor.
struct Numbers<'a> {
    files: &'a dyn Files,
    document: &'a Document,
    buffers: Vec<Bytes>,
}

fn component_size(kind: u32) -> Result<u64, String> {
    match kind {
        5120 | 5121 => Ok(1),
        5122 | 5123 => Ok(2),
        5125 | 5126 => Ok(4),
        other => Err(format!("it holds numbers of a kind this reader does not know ({other})")),
    }
}

/// One number as glTF writes it, an integer brought to 0..1 or -1..1 where it
/// says so.
fn number(bytes: &[u8], kind: u32, normalized: bool) -> f32 {
    let (value, most) = match kind {
        5120 => (f32::from(bytes[0] as i8), 127.0),
        5121 => (f32::from(bytes[0]), 255.0),
        5122 => (f32::from(i16::from_le_bytes([bytes[0], bytes[1]])), 32767.0),
        5123 => (f32::from(u16::from_le_bytes([bytes[0], bytes[1]])), 65535.0),
        5125 => (word(bytes, 0) as f32, 1.0),
        _ => return f32::from_bits(word(bytes, 0)),
    };
    if normalized {
        (value / most).max(-1.0)
    } else {
        value
    }
}

fn whole_number(bytes: &[u8], kind: u32) -> u32 {
    match kind {
        5121 => u32::from(bytes[0]),
        5123 => u32::from(u16::from_le_bytes([bytes[0], bytes[1]])),
        _ => word(bytes, 0),
    }
}

fn lanes(shape: &str) -> Result<u64, String> {
    match shape {
        "SCALAR" => Ok(1),
        "VEC2" => Ok(2),
        "VEC3" => Ok(3),
        "VEC4" => Ok(4),
        other => Err(format!("a vertex holds {other:?}, which this reader does not know")),
    }
}

impl Numbers<'_> {
    fn accessor(&self, index: usize) -> Result<&Accessor, String> {
        self.document.accessors.get(index).ok_or_else(|| format!("accessor {index} is not in the file"))
    }

    /// The bytes of a view: its buffer, where it starts there, and its size.
    fn view(&self, index: usize) -> Result<(&Bytes, &View), String> {
        let view = self.document.buffer_views.get(index).ok_or_else(|| format!("view {index} is not in the file"))?;
        let buffer = self.buffers.get(view.buffer).ok_or_else(|| format!("buffer {} is not in the file", view.buffer))?;
        Ok((buffer, view))
    }

    /// Elements `first` to `first + count` packed tight, each `size` bytes.
    fn elements(&self, index: usize, first: u64, count: u64, size: u64) -> Result<Vec<u8>, String> {
        let accessor = self.accessor(index)?;
        if first.checked_add(count).is_none_or(|end| end > accessor.count) {
            return Err(format!("accessor {index} has {} elements, fewer than its mesh needs", accessor.count));
        }
        let mut packed = match accessor.buffer_view {
            None => vec![0; (count * size) as usize],
            Some(view) => {
                let (buffer, view) = self.view(view)?;
                let stride = view.byte_stride.filter(|stride| *stride > 0).unwrap_or(size);
                let outside = || format!("accessor {index} leaves its view");
                let from = first.checked_mul(stride).and_then(|at| at.checked_add(accessor.byte_offset));
                let length = (count - 1).checked_mul(stride).and_then(|length| length.checked_add(size));
                let (from, length) = from.zip(length).ok_or_else(outside)?;
                if from.checked_add(length).is_none_or(|end| end > view.byte_length) {
                    return Err(outside());
                }
                let at = view.byte_offset.checked_add(from).ok_or_else(outside)?;
                let bytes = buffer.read(self.files, at, length)?;
                if stride == size {
                    bytes
                } else {
                    bytes.chunks(stride as usize).flat_map(|element| &element[..size as usize]).copied().collect()
                }
            }
        };
        if let Some(sparse) = &accessor.sparse {
            let kind = sparse.indices.component_type;
            let step = component_size(kind)?;
            let mut done = 0;
            while done < sparse.count {
                let now = (sparse.count - done).min(ELEMENTS);
                let part = |part: &SparsePart, size: u64| -> Result<Vec<u8>, String> {
                    let (buffer, view) = self.view(part.buffer_view)?;
                    let at = view.byte_offset.checked_add(part.byte_offset).and_then(|at| at.checked_add(done * size));
                    buffer.read(self.files, at.ok_or("a sparse part is past its buffer")?, now * size)
                };
                let (indices, values) = (part(&sparse.indices, step)?, part(&sparse.values, size)?);
                for (index, value) in indices.chunks_exact(step as usize).zip(values.chunks_exact(size as usize)) {
                    let at = u64::from(whole_number(index, kind));
                    if (first..first + count).contains(&at) {
                        let at = ((at - first) * size) as usize;
                        packed[at..at + size as usize].copy_from_slice(value);
                    }
                }
                done += now;
            }
        }
        Ok(packed)
    }

    /// `WIDTH` numbers an element, those the file lacks taken from `rest`.
    fn floats<const WIDTH: usize>(
        &self,
        index: usize,
        first: u64,
        count: u64,
        rest: [f32; WIDTH],
    ) -> Result<Vec<[f32; WIDTH]>, String> {
        let accessor = self.accessor(index)?;
        let (step, lanes) = (component_size(accessor.component_type)?, lanes(&accessor.shape)?);
        let bytes = self.elements(index, first, count, step * lanes)?;
        let element = |element: &[u8]| {
            let mut value = rest;
            for (lane, bytes) in value.iter_mut().zip(element.chunks_exact(step as usize)) {
                *lane = number(bytes, accessor.component_type, accessor.normalized);
            }
            value
        };
        Ok(bytes.chunks_exact((step * lanes) as usize).map(element).collect())
    }

    fn indices(&self, index: usize, first: u64, count: u64) -> Result<Vec<u32>, String> {
        let kind = self.accessor(index)?.component_type;
        if !matches!(kind, 5121 | 5123 | 5125) {
            return Err("its triangles are named by numbers that are not whole".into());
        }
        let step = component_size(kind)?;
        let bytes = self.elements(index, first, count, step)?;
        Ok(bytes.chunks_exact(step as usize).map(|bytes| whole_number(bytes, kind)).collect())
    }
}

fn times(a: &Matrix, b: &Matrix) -> Matrix {
    std::array::from_fn(|at| (0..4).map(|lane| a[lane * 4 + at % 4] * b[at / 4 * 4 + lane]).sum())
}

fn place(node: &Node) -> Matrix {
    if let Some(matrix) = node.matrix {
        return matrix;
    }
    let [x, y, z, w] = node.rotation.unwrap_or([0.0, 0.0, 0.0, 1.0]);
    let [sx, sy, sz] = node.scale.unwrap_or([1.0; 3]);
    let [tx, ty, tz] = node.translation.unwrap_or([0.0; 3]);
    [
        (1.0 - 2.0 * (y * y + z * z)) * sx, 2.0 * (x * y + z * w) * sx, 2.0 * (x * z - y * w) * sx, 0.0,
        2.0 * (x * y - z * w) * sy, (1.0 - 2.0 * (x * x + z * z)) * sy, 2.0 * (y * z + x * w) * sy, 0.0,
        2.0 * (x * z + y * w) * sz, 2.0 * (y * z - x * w) * sz, (1.0 - 2.0 * (x * x + y * y)) * sz, 0.0,
        tx, ty, tz, 1.0,
    ]
}

/// A place with Z turned about on both its sides.
fn turned(matrix: &Matrix) -> Vec<f32> {
    let sign = |lane: usize| if lane == 2 { -1.0 } else { 1.0 };
    (0..16).map(|at| (matrix[at] * sign(at % 4) * sign(at / 4)) as f32).collect()
}

/// What turns a vertex of one object into the model's space, left-handed.
struct Turn {
    place: Matrix,
    /// Its normals' own, by the cofactors, right for any scale.
    normals: [f64; 9],
    /// The object is mirrored.
    mirrored: bool,
}

impl Turn {
    fn of(place: &Matrix) -> Self {
        let m = |row: usize, column: usize| place[column * 4 + row];
        let cofactor = |row: usize, column: usize| {
            let (a, b) = ((row + 1) % 3, (row + 2) % 3);
            let (c, d) = ((column + 1) % 3, (column + 2) % 3);
            m(a, c) * m(b, d) - m(a, d) * m(b, c)
        };
        let determinant: f64 = (0..3).map(|column| m(0, column) * cofactor(0, column)).sum();
        let sign = if determinant < 0.0 { -1.0 } else { 1.0 };
        let normals = std::array::from_fn(|at| cofactor(at % 3, at / 3) * sign);
        Self { place: *place, normals, mirrored: determinant < 0.0 }
    }

    fn point(&self, p: [f32; 3]) -> [f32; 3] {
        let p = p.map(f64::from);
        let lane = |row: usize| {
            (0..3).map(|column| self.place[column * 4 + row] * p[column]).sum::<f64>() + self.place[12 + row]
        };
        [lane(0) as f32, lane(1) as f32, -lane(2) as f32]
    }

    /// A direction of length one, or nothing where it has none.
    fn direction(&self, d: [f32; 3], normal: bool) -> [f32; 3] {
        let d = d.map(f64::from);
        let lane = |row: usize| -> f64 {
            let at = |column: usize| if normal { self.normals[column * 3 + row] } else { self.place[column * 4 + row] };
            (0..3).map(|column| at(column) * d[column]).sum()
        };
        let turned = [lane(0), lane(1), -lane(2)];
        let length = turned.iter().map(|lane| lane * lane).sum::<f64>().sqrt();
        if length.is_normal() {
            turned.map(|lane| (lane / length) as f32)
        } else {
            [0.0; 3]
        }
    }
}

/// One primitive of one object, and where it goes.
struct Part<'a> {
    primitive: &'a Primitive,
    object: u32,
    turn: std::rc::Rc<Turn>,
    first_vertex: u64,
    vertices: u64,
    first_index: u64,
    /// The indices the file names, and those handed on, three a triangle.
    named: u64,
    indices: u64,
}

/// The size of a PNG or a JPEG from its head.
fn picture_size(files: &dyn Files, bytes: &Bytes) -> Option<(PictureFormat, u32, u32)> {
    let big = |bytes: &[u8]| bytes.iter().fold(0u32, |sum, byte| sum << 8 | u32::from(*byte));
    let head = bytes.read(files, 0, bytes.size().min(24)).ok()?;
    if head.len() == 24 && head.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Some((PictureFormat::Png, big(&head[16..20]), big(&head[20..24])));
    }
    if !head.starts_with(&[0xFF, 0xD8]) {
        return None;
    }
    let mut at = 2;
    loop {
        let mark = bytes.read(files, at, 9.min(bytes.size().checked_sub(at)?)).ok()?;
        if mark.len() < 9 || mark[0] != 0xFF {
            return None;
        }
        // A frame's head, whatever its coding; not the tables' marks.
        if matches!(mark[1], 0xC0..=0xCF) && !matches!(mark[1], 0xC4 | 0xC8 | 0xCC) {
            return Some((PictureFormat::Jpeg, big(&mark[7..9]), big(&mark[5..7])));
        }
        at += if mark[1] == 0xFF { 1 } else { 2 + u64::from(big(&mark[2..4])) };
    }
}

/// The pictures taken from the file, one for each use as colour or as numbers.
struct Pictures<'a> {
    numbers: &'a Numbers<'a>,
    beside: &'a BTreeMap<String, u64>,
    taken: Vec<(usize, bool, Bytes)>,
    listed: Vec<Picture>,
    refused: BTreeSet<usize>,
}

impl Pictures<'_> {
    fn take(&mut self, used: &Option<TextureUse>, linear: bool) -> Option<PictureUse> {
        let used = used.as_ref()?;
        let image = self.numbers.document.textures.get(used.index)?.source?;
        let picture = match self.taken.iter().position(|(held, as_numbers, _)| *held == image && *as_numbers == linear) {
            Some(picture) => picture,
            None => self.list(image, linear)?,
        };
        let moved = used.extensions.transform.as_ref();
        Some(PictureUse {
            picture: picture as u32,
            uv_set: moved.and_then(|moved| moved.tex_coord).unwrap_or(used.tex_coord),
            scale: moved.and_then(|moved| moved.scale).unwrap_or([1.0; 2]).into(),
            offset: moved.and_then(|moved| moved.offset).unwrap_or([0.0; 2]).into(),
            turn: moved.map_or(0.0, |moved| moved.rotation),
        })
    }

    fn list(&mut self, index: usize, linear: bool) -> Option<usize> {
        let image = self.numbers.document.images.get(index)?;
        let bytes = self.bytes(image);
        let found = bytes.and_then(|bytes| Some((picture_size(self.numbers.files, &bytes)?, bytes)));
        let Some(((format, width, height), bytes)) = found else {
            self.refused.insert(index);
            return None;
        };
        self.listed.push(Picture { name: image.name.clone(), format, width, height, linear, bytes: bytes.size() });
        self.taken.push((index, linear, bytes));
        Some(self.taken.len() - 1)
    }

    fn bytes(&self, image: &Image) -> Option<Bytes> {
        if let Some(view) = image.buffer_view {
            let (buffer, view) = self.numbers.view(view).ok()?;
            let end = view.byte_offset.checked_add(view.byte_length)?;
            return (end <= buffer.size()).then(|| match buffer {
                Bytes::File { name, from, .. } => {
                    Bytes::File { name: name.clone(), from: from + view.byte_offset, size: view.byte_length }
                }
                Bytes::Held(bytes) => {
                    Bytes::Held(std::rc::Rc::new(bytes[view.byte_offset as usize..end as usize].to_vec()))
                }
            });
        }
        match uri(image.uri.as_ref()?).ok()? {
            Uri::Held(bytes) => Some(Bytes::Held(std::rc::Rc::new(bytes))),
            Uri::File(name) => {
                let size = *self.beside.get(&name)?;
                Some(Bytes::File { name, from: 0, size })
            }
        }
    }
}

fn material(from: &JsonMaterial, pictures: &mut Pictures<'_>) -> Material {
    let pbr = &from.pbr_metallic_roughness;
    let strength = from.extensions.emissive_strength.as_ref().map_or(1.0, |held| held.emissive_strength);
    Material {
        name: from.name.clone(),
        base_color: pbr.base_color_factor.unwrap_or([1.0; 4]).into(),
        metallic: pbr.metallic_factor.unwrap_or(1.0),
        roughness: pbr.roughness_factor.unwrap_or(1.0),
        emissive: from.emissive_factor.map(|lane| lane * strength).into(),
        normal_scale: from.normal_texture.as_ref().and_then(|used| used.scale).unwrap_or(1.0),
        occlusion: from.occlusion_texture.as_ref().and_then(|used| used.strength).unwrap_or(1.0),
        alpha: match from.alpha_mode.as_str() {
            "MASK" => Alpha::Mask,
            "BLEND" => Alpha::Blend,
            _ => Alpha::Opaque,
        },
        alpha_cutoff: from.alpha_cutoff.unwrap_or(0.5),
        two_sided: from.double_sided,
        base_color_picture: pictures.take(&pbr.base_color_texture, false),
        metal_rough_picture: pictures.take(&pbr.metallic_roughness_texture, true),
        normal_picture: pictures.take(&from.normal_texture, true),
        occlusion_picture: pictures.take(&from.occlusion_texture, true),
        emissive_picture: pictures.take(&from.emissive_texture, false),
    }
}

/// The scene's nodes, each parent before its children, with their places.
fn objects(document: &Document) -> Result<Vec<(usize, Option<u32>, Matrix)>, String> {
    let roots: Vec<usize> = match document.scenes.get(document.scene.unwrap_or(0)) {
        Some(scene) => scene.nodes.clone(),
        None => {
            let children: BTreeSet<usize> = document.nodes.iter().flat_map(|node| node.children.clone()).collect();
            (0..document.nodes.len()).filter(|node| !children.contains(node)).collect()
        }
    };
    let mut seen = vec![false; document.nodes.len()];
    let mut found: Vec<(usize, Option<u32>, Matrix)> = Vec::new();
    let mut open: Vec<(usize, Option<u32>)> = roots.into_iter().rev().map(|root| (root, None)).collect();
    while let Some((index, parent)) = open.pop() {
        let node = document.nodes.get(index).ok_or_else(|| format!("node {index} is not in the file"))?;
        if std::mem::replace(&mut seen[index], true) {
            return Err(format!("node {index} stands under two others"));
        }
        let under = parent.map_or(HERE, |parent| found[parent as usize].2);
        let own = found.len() as u32;
        found.push((index, parent, times(&under, &place(node))));
        open.extend(node.children.iter().rev().map(|child| (*child, Some(own))));
    }
    Ok(found)
}

fn note(object: &str, found: String, done: &str, fix: &str) -> Note {
    Note { object: object.into(), found, done: done.into(), fix: fix.into() }
}

fn plural(count: usize, one: &str, many: &str) -> String {
    if count == 1 {
        format!("1 {one}")
    } else {
        format!("{count} {many}")
    }
}

/// The extra streams the scene's primitives hold, by the file's own names.
fn extra(name: &str) -> Option<Stream> {
    let set = |prefix: &str| name.strip_prefix(prefix).and_then(|set| set.parse::<u32>().ok());
    if let Some(set) = set("TEXCOORD_") {
        return (set > 0).then_some(Stream::Uv(set));
    }
    if let Some(set) = set("COLOR_") {
        return Some(Stream::Color(set));
    }
    name.starts_with('_').then(|| Stream::Attribute(name.into()))
}

pub fn read(files: &dyn Files, out: &mut dyn Out, file: &str) -> Result<Vec<Note>, String> {
    let Open { document, beside } = open(files, file)?;
    let mut buffers = Vec::new();
    let mut sizes = BTreeMap::new();
    for (index, buffer) in document.buffers.iter().enumerate() {
        let bytes = match &buffer.uri {
            None => beside.clone().ok_or_else(|| format!("buffer {index} has no bytes in the file"))?,
            Some(text) => match uri(text)? {
                Uri::Held(bytes) => Bytes::Held(std::rc::Rc::new(bytes)),
                Uri::File(name) => Bytes::File { size: files.size(&name)?, name, from: 0 },
            },
        };
        if bytes.size() < buffer.byte_length {
            return Err(format!("buffer {index} holds {} of its {} bytes", bytes.size(), buffer.byte_length));
        }
        buffers.push(bytes);
    }
    for image in &document.images {
        if let Some(Uri::File(name)) = image.uri.as_ref().map(|text| uri(text)).transpose()? {
            sizes.insert(name.clone(), files.size(&name)?);
        }
    }
    let numbers = Numbers { files, document: &document, buffers };
    let placed = objects(&document)?;

    let mut parts: Vec<Part<'_>> = Vec::new();
    let mut extras: BTreeMap<String, Stream> = BTreeMap::new();
    let (mut lines, mut shapes) = (0, 0);
    let (mut vertices, mut indices) = (0u64, 0u64);
    for (object, (node, _, place)) in placed.iter().enumerate() {
        let Some(mesh) = document.nodes[*node].mesh else { continue };
        let mesh = document.meshes.get(mesh).ok_or_else(|| format!("mesh {mesh} is not in the file"))?;
        let turn = std::rc::Rc::new(Turn::of(place));
        for primitive in &mesh.primitives {
            let mode = primitive.mode.unwrap_or(4);
            let Some(positions) = primitive.attributes.get("POSITION").filter(|_| matches!(mode, 4..=6)) else {
                lines += 1;
                continue;
            };
            shapes += primitive.targets.len();
            let count = numbers.accessor(*positions)?.count;
            let named = match primitive.indices {
                Some(index) => numbers.accessor(index)?.count,
                None => count,
            };
            let made = if mode == 4 { named / 3 * 3 } else { named.saturating_sub(2).saturating_mul(3) };
            if count == 0 || made == 0 {
                continue;
            }
            for name in primitive.attributes.keys() {
                if let Some(stream) = extra(name) {
                    extras.insert(name.clone(), stream);
                }
            }
            let part = Part {
                primitive,
                object: object as u32,
                turn: turn.clone(),
                first_vertex: vertices,
                vertices: count,
                first_index: indices,
                named,
                indices: made,
            };
            vertices = vertices.saturating_add(count);
            indices = indices.saturating_add(made);
            parts.push(part);
        }
    }
    if parts.is_empty() {
        return Err("there is no triangle in it".into());
    }
    if vertices > u64::from(u32::MAX) || indices > u64::from(u32::MAX) {
        return Err(format!("{vertices} vertices and {indices} indices are more than a mesh holds"));
    }

    let mut pictures =
        Pictures { numbers: &numbers, beside: &sizes, taken: Vec::new(), listed: Vec::new(), refused: BTreeSet::new() };
    let mut materials: Vec<Material> =
        document.materials.iter().map(|from| material(from, &mut pictures)).collect();
    if parts.iter().any(|part| part.primitive.material.is_none_or(|index| index >= document.materials.len())) {
        materials.push(material(&JsonMaterial::default(), &mut pictures));
    }
    for material in &mut materials {
        // A use of a UV set no vertex has would name what isn't there.
        for used in [
            &mut material.base_color_picture,
            &mut material.metal_rough_picture,
            &mut material.normal_picture,
            &mut material.occlusion_picture,
            &mut material.emissive_picture,
        ] {
            let missing = |used: &PictureUse| {
                used.uv_set != 0 && !extras.contains_key(&format!("TEXCOORD_{}", used.uv_set))
            };
            if used.as_ref().is_some_and(missing) {
                *used = None;
            }
        }
    }
    let nowhere = Bounds { low: (0.0, 0.0, 0.0), high: (0.0, 0.0, 0.0) };
    let stream = |name: Stream, bytes: u64| StreamSize { name, bytes, moves: false };
    let mut streams = vec![
        stream(Stream::Vertices, vertices * VERTEX as u64),
        stream(Stream::Indices, indices * 4),
        stream(Stream::VertexObjects, vertices * 4),
    ];
    streams.extend(extras.values().map(|extra| {
        stream(extra.clone(), vertices * if matches!(extra, Stream::Uv(_)) { 8 } else { 16 })
    }));
    let description = Description {
        streams,
        groups: parts
            .iter()
            .map(|part| Group {
                object: part.object,
                material: part
                    .primitive
                    .material
                    .filter(|index| *index < document.materials.len())
                    .unwrap_or(document.materials.len()) as u32,
                first_index: part.first_index as u32,
                index_count: part.indices as u32,
                box_: nowhere,
            })
            .collect(),
        objects: placed
            .iter()
            .map(|(node, parent, place)| Object {
                name: document.nodes[*node].name.clone(),
                parent: *parent,
                transform: turned(place),
                box_: nowhere,
                visible: true,
            })
            .collect(),
        materials,
        pictures: std::mem::take(&mut pictures.listed),
        moments: None,
    };
    out.begin(&description)?;

    let of = vertices + indices;
    let mut done = 0;
    for part in &parts {
        write_vertices(&numbers, out, part, &extras, &mut done, of)?;
        write_indices(&numbers, out, part, &mut done, of)?;
    }
    for (index, (_, _, bytes)) in pictures.taken.iter().enumerate() {
        let mut at = 0;
        while at < bytes.size() {
            let length = (bytes.size() - at).min(PIECE);
            out.write_picture(index as u32, at, &bytes.read(files, at, length)?)?;
            at += length;
            going(out, done, of)?;
        }
    }

    let mut notes = Vec::new();
    let mut left = |count: usize, one: &str, many: &str, done: &str, fix: &str| {
        if count > 0 {
            notes.push(note("", plural(count, one, many), done, fix));
        }
    };
    let lamps = document.extensions.lights.as_ref().map_or(0, |held| held.lights.len());
    left(lamps, "lamp", "lamps", "left out", "light the model in Mesh View");
    left(document.cameras.len(), "camera", "cameras", "left out", "use the view's own camera");
    left(document.skins.len(), "skin", "skins", "left out; the model stands as it was built", "");
    left(document.animations.len(), "clip of movement", "clips of movement", "left out", "");
    left(shapes, "blend shape", "blend shapes", "left out", "");
    left(lines, "part of points or lines", "parts of points or lines", "left out", "give it a surface of triangles");
    let packed = "left out; their colour is the material's own";
    left(pictures.refused.len(), "picture", "pictures", packed, "export the pictures as PNG or JPEG");
    Ok(notes)
}

fn going(out: &mut dyn Out, done: u64, of: u64) -> Result<(), String> {
    if out.progress(done, of) {
        Ok(())
    } else {
        Err("it was stopped".into())
    }
}

fn write_vertices(
    numbers: &Numbers<'_>,
    out: &mut dyn Out,
    part: &Part<'_>,
    extras: &BTreeMap<String, Stream>,
    done: &mut u64,
    of: u64,
) -> Result<(), String> {
    let attribute = |name: &str| part.primitive.attributes.get(name).copied();
    let mut first = 0;
    while first < part.vertices {
        let count = (part.vertices - first).min(ELEMENTS);
        let positions = numbers.floats(attribute("POSITION").ok_or("a part has no points")?, first, count, [0.0; 3])?;
        let normals = attribute("NORMAL").map(|index| numbers.floats(index, first, count, [0.0; 3])).transpose()?;
        let tangents =
            attribute("TANGENT").map(|index| numbers.floats(index, first, count, [0.0, 0.0, 0.0, 1.0])).transpose()?;
        let uvs = attribute("TEXCOORD_0").map(|index| numbers.floats(index, first, count, [0.0; 2])).transpose()?;
        let mut bytes = vec![0u8; count as usize * VERTEX];
        for (at, vertex) in bytes.chunks_exact_mut(VERTEX).enumerate() {
            let mut put = |offset: usize, values: &[f32]| {
                for (lane, value) in values.iter().enumerate() {
                    vertex[offset + lane * 4..offset + lane * 4 + 4].copy_from_slice(&value.to_le_bytes());
                }
            };
            put(0, &part.turn.point(positions[at]));
            if let Some(normals) = &normals {
                put(16, &part.turn.direction(normals[at], true));
            }
            if let Some(tangents) = &tangents {
                let [x, y, z, w] = tangents[at];
                put(32, &part.turn.direction([x, y, z], false));
                // One turn about flips the side the third axis is on; a
                // mirrored object's flips it back.
                put(44, &[if part.turn.mirrored { w } else { -w }]);
            }
            if let Some(uvs) = &uvs {
                put(48, &uvs[at]);
            }
        }
        let from = part.first_vertex + first;
        out.write(&Stream::Vertices, from * VERTEX as u64, &bytes)?;
        let object: Vec<u8> = part.object.to_le_bytes().repeat(count as usize);
        out.write(&Stream::VertexObjects, from * 4, &object)?;
        for (name, stream) in extras {
            let held = attribute(name);
            let flat = |bytes: Vec<u8>, size: u64, out: &mut dyn Out| out.write(stream, from * size, &bytes);
            if matches!(stream, Stream::Uv(_)) {
                let values = match held {
                    Some(index) => numbers.floats(index, first, count, [0.0; 2])?,
                    None => vec![[0.0; 2]; count as usize],
                };
                flat(values.iter().flatten().flat_map(|value| value.to_le_bytes()).collect(), 8, out)?;
            } else {
                // A part with no colour of its own is white, one with no
                // attribute nothing.
                let none = if matches!(stream, Stream::Color(_)) { [1.0; 4] } else { [0.0; 4] };
                let values = match held {
                    Some(index) => numbers.floats(index, first, count, none)?,
                    None => vec![none; count as usize],
                };
                flat(values.iter().flatten().flat_map(|value| value.to_le_bytes()).collect(), 16, out)?;
            }
        }
        first += count;
        *done += count;
        going(out, *done, of)?;
    }
    Ok(())
}

fn write_indices(
    numbers: &Numbers<'_>,
    out: &mut dyn Out,
    part: &Part<'_>,
    done: &mut u64,
    of: u64,
) -> Result<(), String> {
    let mode = part.primitive.mode.unwrap_or(4);
    let named = |first: u64, count: u64| match part.primitive.indices {
        Some(index) => numbers.indices(index, first, count),
        None => Ok((first..first + count).map(|index| index as u32).collect()),
    };
    // A fan's first corner is every triangle's.
    let hub = if mode == 6 { named(0, 1)?[0] } else { 0 };
    let triangles = part.indices / 3;
    let mut first = 0;
    while first < triangles {
        let count = (triangles - first).min(ELEMENTS / 3);
        let corners = if mode == 4 { named(first * 3, count * 3)? } else { named(first, count + 2)? };
        debug_assert!(part.named >= first + count);
        let mut bytes = Vec::with_capacity(count as usize * 12);
        for triangle in 0..count as usize {
            let [a, b, c] = match mode {
                4 => [corners[triangle * 3], corners[triangle * 3 + 1], corners[triangle * 3 + 2]],
                // Every second triangle of a strip runs the other way.
                5 if (first as usize + triangle) % 2 == 1 => {
                    [corners[triangle + 1], corners[triangle], corners[triangle + 2]]
                }
                5 => [corners[triangle], corners[triangle + 1], corners[triangle + 2]],
                _ => [hub, corners[triangle + 1], corners[triangle + 2]],
            };
            let ordered = if part.turn.mirrored { [a, b, c] } else { [a, c, b] };
            for corner in ordered {
                if u64::from(corner) >= part.vertices {
                    return Err(format!("a triangle names point {corner} of {}", part.vertices));
                }
                bytes.extend((part.first_vertex as u32 + corner).to_le_bytes());
            }
        }
        out.write(&Stream::Indices, (part.first_index + first * 3) * 4, &bytes)?;
        first += count;
        *done += count * 3;
        going(out, *done, of)?;
    }
    Ok(())
}

#[cfg(test)]
#[path = "gltf_tests.rs"]
mod tests;
