//! Mesh: opens the project's 3D file, waits for it off the frame,
//! and gives its streams and its name as the members of one bundle.
//!
//! The host holds the file's one decoded copy and sends each stream to this
//! node's buffers, at most 64 MiB an evaluation, so a large model arrives over
//! a few frames while the last one stays on the cable. All of them change
//! in one evaluation, once every byte is there. A model that fails leaves the
//! last one standing and says why at the node.

#[allow(warnings)]
mod bindings;
mod place;

use std::cell::RefCell;

use bindings::exports::sentinel::lifecycle::lifecycle::Guest;
use bindings::sentinel::buffers::types::{ElementLayout, FieldLayout};
use bindings::sentinel::bundles1_0_0::bundles::{self, ControlMember};
use bindings::sentinel::bundles1_1_0::buffer_members;
use bindings::sentinel::graphics::gpu;
use bindings::sentinel::graphics::types::{
    Binding, BindingAccess, BindingKind, BindingLayoutEntry, BindingResource, CandidateId, Extent3d,
    ShaderAdmissionStatus, ShaderStage, SourceSpan,
};
use bindings::sentinel::host0_4_0::buffer_transfer;
use bindings::sentinel::host0_5_0::state_access;
use bindings::sentinel::mesh::meshes::{self, MeshState};
use bindings::sentinel::mesh::types::{Alpha, Description, PictureUse, Stream};
use bindings::sentinel::state::params;
use bindings::sentinel::state::types::Value;
use place::Place;

const OUTPUT: &str = "mesh";
/// copy-src, copy-dst and storage.
const USAGE: u32 = 4 | 8 | 128;
/// The evaluations between two looks at the file: about a second.
const LOOK: u32 = 60;
/// The bytes one call sends.
const PIECE: u64 = 16 << 20;

/// The members' elements in WGSL, as the guide shows them to a shader's author.
const SOURCE: &str = "
struct MeshVertex { position: vec3<f32>, normal: vec3<f32>, tangent: vec4<f32>, uv: vec2<f32> }
struct MeshGroup { index_start: u32, index_count: u32, material: u32, bounds_min: vec3<f32>, bounds_max: vec3<f32> }
struct MeshMaterial {
    base_color: vec4<f32>, emissive: vec3<f32>, metallic: f32,
    roughness: f32, normal_scale: f32, occlusion: f32, alpha_cutoff: f32,
    alpha: u32, two_sided: u32, base_color_picture: i32, metal_rough_picture: i32,
    normal_picture: i32, occlusion_picture: i32, emissive_picture: i32, unused: u32,
}
struct MeshObject {
    transform: mat4x4<f32>, bounds_min: vec3<f32>, parent: i32, bounds_max: vec3<f32>, visible: u32,
}
";

/// Each struct's fields with their types and offsets, and its stride.
type Fields = &'static [(&'static str, &'static str, u32, u32)];
const VERTEX: Fields = &[
    ("position", "vec3<f32>", 0, 12),
    ("normal", "vec3<f32>", 16, 12),
    ("tangent", "vec4<f32>", 32, 16),
    ("uv", "vec2<f32>", 48, 8),
];
const GROUP: Fields = &[
    ("index_start", "u32", 0, 4),
    ("index_count", "u32", 4, 4),
    ("material", "u32", 8, 4),
    ("bounds_min", "vec3<f32>", 16, 12),
    ("bounds_max", "vec3<f32>", 32, 12),
];
const MATERIAL: Fields = &[
    ("base_color", "vec4<f32>", 0, 16),
    ("emissive", "vec3<f32>", 16, 12),
    ("metallic", "f32", 28, 4),
    ("roughness", "f32", 32, 4),
    ("normal_scale", "f32", 36, 4),
    ("occlusion", "f32", 40, 4),
    ("alpha_cutoff", "f32", 44, 4),
    ("alpha", "u32", 48, 4),
    ("two_sided", "u32", 52, 4),
    ("base_color_picture", "i32", 56, 4),
    ("metal_rough_picture", "i32", 60, 4),
    ("normal_picture", "i32", 64, 4),
    ("occlusion_picture", "i32", 68, 4),
    ("emissive_picture", "i32", 72, 4),
    ("unused", "u32", 76, 4),
];
const OBJECT: Fields = &[
    ("transform", "mat4x4<f32>", 0, 64),
    ("bounds_min", "vec3<f32>", 64, 12),
    ("parent", "i32", 76, 4),
    ("bounds_max", "vec3<f32>", 80, 12),
    ("visible", "u32", 92, 4),
];

fn alignment(kind: &str) -> u32 {
    match kind {
        "f32" | "u32" | "i32" => 4,
        "vec2<f32>" => 8,
        _ => 16,
    }
}

fn structure(element: &str, stride: u32, fields: Fields) -> ElementLayout {
    ElementLayout {
        source: SOURCE.into(),
        element: element.into(),
        size: stride,
        alignment: 16,
        stride,
        fields: fields
            .iter()
            .map(|(name, kind, offset, size)| FieldLayout {
                name: (*name).into(),
                wgsl_type: (*kind).into(),
                offset: *offset,
                size: *size,
                alignment: alignment(kind),
            })
            .collect(),
    }
}

fn word() -> ElementLayout {
    ElementLayout { source: String::new(), element: "u32".into(), size: 4, alignment: 4, stride: 4, fields: Vec::new() }
}

/// Where a member's bytes come from: the host's copy, or this node's own.
enum From {
    Stream(Stream),
    Bytes(Vec<u8>),
}

struct Member {
    key: &'static str,
    layout: ElementLayout,
    from: From,
    size: u64,
    sent: u64,
    buffer: u32,
}

/// The passes that stand a model otherwise than its file has it, asked for
/// when the first node is told to.
struct Passes {
    gather: Pass,
    stand: Pass,
    over: Pass,
}

enum Pass {
    Asked(CandidateId),
    Ready(u32),
}

impl Pass {
    fn ask(label: &str, main: &str) -> Result<Self, String> {
        let entry = |slot, kind, access, min_binding_size| BindingLayoutEntry {
            slot,
            kind,
            access,
            texture_format: None,
            min_binding_size,
        };
        let layout = [
            entry(0, BindingKind::UniformBuffer, BindingAccess::ReadOnly, 16),
            entry(1, BindingKind::StorageBuffer, BindingAccess::ReadWrite, 64),
            entry(2, BindingKind::StorageBuffer, BindingAccess::ReadWrite, 4),
            entry(3, BindingKind::StorageBuffer, BindingAccess::ReadWrite, 4),
        ];
        // Each file's own lines, so an error names the one it stands in.
        let (mut source, mut map, mut first) = (String::new(), Vec::new(), 1);
        for (file, text) in [("place.wgsl", include_str!("place.wgsl")), (&*format!("{label}.wgsl"), main)] {
            let source_lines: Vec<String> = text.lines().map(str::to_string).collect();
            let after = first + source_lines.len() as u32;
            source.extend(source_lines.iter().flat_map(|line| [line.as_str(), "\n"]));
            map.push(SourceSpan {
                generated_start_line: first,
                generated_end_line: after - 1,
                file: file.into(),
                source_start_line: 1,
                source_lines,
            });
            first = after;
        }
        let asked = gpu::submit_shader(label, &source, ShaderStage::Compute, &layout, None, &map);
        asked.map(Self::Asked).map_err(|error| error.message)
    }

    fn poll(&mut self) -> Result<Option<u32>, String> {
        if let Self::Asked(candidate) = self {
            match gpu::shader_status(*candidate).map_err(|error| error.message)? {
                ShaderAdmissionStatus::Pending => return Ok(None),
                ShaderAdmissionStatus::Failed(why) => return Err(why.message),
                ShaderAdmissionStatus::Ready(ready) => *self = Self::Ready(ready.handle),
            }
        }
        Ok(match self {
            Self::Ready(shader) => Some(*shader),
            Self::Asked(_) => None,
        })
    }
}

impl Passes {
    fn ask() -> Result<Self, String> {
        Ok(Self {
            gather: Pass::ask("gather normals", include_str!("gather.wgsl"))?,
            stand: Pass::ask("stand", include_str!("stand.wgsl"))?,
            over: Pass::ask("turn faces", include_str!("over.wgsl"))?,
        })
    }

    fn poll(&mut self) -> Result<Option<[u32; 3]>, String> {
        let ready = (self.gather.poll()?, self.stand.poll()?, self.over.poll()?);
        Ok(match ready {
            (Some(gather), Some(stand), Some(over)) => Some([gather, stand, over]),
            _ => None,
        })
    }
}

/// A model on its way to the cable.
struct Coming {
    mesh: u32,
    place: Place,
    /// Its members once the file is read.
    members: Option<Vec<Member>>,
}

#[derive(Default)]
struct Node {
    /// The asset last asked for, and how it is to stand.
    asset: String,
    place: Place,
    passes: Option<Passes>,
    /// The evaluations since the file was last looked at.
    looked: u32,
    /// What the last evaluation's passes summed in.
    sums: Option<u32>,
    coming: Option<Coming>,
    /// The mesh on the cable, and the name it was opened by.
    shown: Option<(u32, String)>,
    error: String,
    /// The words last written at the node.
    said: Vec<(&'static str, Value)>,
    /// What the shown model is.
    facts: Facts,
}

thread_local! {
    static NODE: RefCell<Node> = RefCell::default();
}

fn put(bytes: &mut Vec<u8>, values: &[f32]) {
    bytes.extend(values.iter().flat_map(|value| value.to_le_bytes()));
}

fn corners(low: (f32, f32, f32), high: (f32, f32, f32)) -> ([f32; 3], [f32; 3]) {
    ([low.0, low.1, low.2], [high.0, high.1, high.2])
}

fn groups(what: &Description, place: &Place) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(what.groups.len() * 48);
    for group in &what.groups {
        let (low, high) = corners(group.box_.low, group.box_.high);
        let (low, high) = place.bounds(low, high);
        for value in [group.first_index, group.index_count, group.material, 0] {
            bytes.extend(value.to_le_bytes());
        }
        put(&mut bytes, &low);
        put(&mut bytes, &[0.0]);
        put(&mut bytes, &high);
        put(&mut bytes, &[0.0]);
    }
    bytes
}

fn materials(what: &Description) -> Vec<u8> {
    let picture = |used: &Option<PictureUse>| used.as_ref().map_or(-1, |used| used.picture as i32);
    let mut bytes = Vec::with_capacity(what.materials.len() * 80);
    for material in &what.materials {
        let ((r, g, b, a), (er, eg, eb)) = (material.base_color, material.emissive);
        put(&mut bytes, &[r, g, b, a, er, eg, eb, material.metallic]);
        put(&mut bytes, &[material.roughness, material.normal_scale, material.occlusion, material.alpha_cutoff]);
        let alpha = match material.alpha {
            Alpha::Opaque => 0,
            Alpha::Mask => 1,
            Alpha::Blend => 2,
        };
        let words = [
            alpha,
            i32::from(material.two_sided),
            picture(&material.base_color_picture),
            picture(&material.metal_rough_picture),
            picture(&material.normal_picture),
            picture(&material.occlusion_picture),
            picture(&material.emissive_picture),
            0,
        ];
        bytes.extend(words.iter().flat_map(|word| word.to_le_bytes()));
    }
    bytes
}

fn objects(what: &Description, place: &Place) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(what.objects.len() * 96);
    for object in &what.objects {
        let (low, high) = corners(object.box_.low, object.box_.high);
        let (low, high) = place.bounds(low, high);
        put(&mut bytes, &place.transform(&object.transform));
        put(&mut bytes, &low);
        bytes.extend(object.parent.map_or(-1, |parent| parent as i32).to_le_bytes());
        put(&mut bytes, &high);
        bytes.extend(u32::from(object.visible).to_le_bytes());
    }
    bytes
}

impl Coming {
    /// Each member with a buffer of its size, or none and why.
    fn members(&self) -> Result<Vec<Member>, String> {
        let what = meshes::describe(self.mesh)?;
        let size = |stream: &dyn Fn(&Stream) -> bool| {
            what.streams.iter().find(|held| stream(&held.name)).map_or(0, |held| held.bytes)
        };
        let member = |key, layout, from, size| Member { key, layout, from, size, sent: 0, buffer: 0 };
        let own = |key, layout, bytes: Vec<u8>| {
            let size = bytes.len() as u64;
            member(key, layout, From::Bytes(bytes), size)
        };
        let mut members = vec![
            member(
                "vertices",
                structure("MeshVertex", 64, VERTEX),
                From::Stream(Stream::Vertices),
                size(&|name| matches!(name, Stream::Vertices)),
            ),
            member("indices", word(), From::Stream(Stream::Indices), size(&|name| matches!(name, Stream::Indices))),
            member(
                "vertex_objects",
                word(),
                From::Stream(Stream::VertexObjects),
                size(&|name| matches!(name, Stream::VertexObjects)),
            ),
            own("groups", structure("MeshGroup", 48, GROUP), groups(&what, &self.place)),
            own("materials", structure("MeshMaterial", 80, MATERIAL), materials(&what)),
            own("objects", structure("MeshObject", 96, OBJECT), objects(&what, &self.place)),
        ];
        for at in 0..members.len() {
            match gpu::allocate_buffer(members[at].size, USAGE) {
                Ok(buffer) => members[at].buffer = buffer,
                Err(error) => {
                    free(&members[..at]);
                    return Err(format!("the model's {} do not fit: {}", members[at].key, error.message));
                }
            }
        }
        Ok(members)
    }

    /// Sends what this evaluation takes; true once every byte is there.
    fn send(&mut self) -> Result<bool, String> {
        let Some(members) = &mut self.members else { return Ok(false) };
        for member in members {
            while member.sent < member.size {
                let length = (member.size - member.sent).min(PIECE);
                let sent = match &member.from {
                    From::Stream(stream) => {
                        meshes::upload(self.mesh, stream, 0.0, member.sent, length, member.buffer, member.sent)
                    }
                    From::Bytes(bytes) => {
                        let piece = &bytes[member.sent as usize..(member.sent + length) as usize];
                        buffer_transfer::write(member.buffer, member.sent, piece)
                    }
                };
                match sent {
                    Ok(()) => member.sent += length,
                    Err(error) if error.code == "would-block" => return Ok(false),
                    Err(error) => return Err(error.message),
                }
            }
        }
        Ok(true)
    }
}

impl Coming {
    /// Stands the model as the node asks, on the card; the sums it was made
    /// with, to be let go of once the work is on its way.
    fn stand(&self, [gather, stand, over]: [u32; 3]) -> Result<Option<u32>, String> {
        let member = |key: &str| self.members.iter().flatten().find(|member| member.key == key);
        let (Some(vertices), Some(indices)) = (member("vertices"), member("indices")) else { return Ok(None) };
        let (points, triangles) = (vertices.size / 64, indices.size / 12);
        let room = if self.place.normals { points * 12 } else { 4 };
        let sums = gpu::allocate_buffer(room, USAGE).map_err(|error| error.message)?;
        let run = |shader, count| {
            let held = |slot, handle| Binding {
                slot,
                access: BindingAccess::ReadWrite,
                payload: BindingResource::BufferHandle(handle),
            };
            let bindings = [
                Binding {
                    slot: 0,
                    access: BindingAccess::ReadOnly,
                    payload: BindingResource::UniformData(self.place.bytes(count)),
                },
                held(1, vertices.buffer),
                held(2, indices.buffer),
                held(3, sums),
            ];
            let (width, height) = place::workgroups(count);
            gpu::dispatch_compute(shader, &bindings, Extent3d { width, height, depth: 1 }).map_err(|error| error.message)
        };
        let done = (|| {
            if self.place.normals {
                run(gather, triangles)?;
            }
            run(stand, points)?;
            if self.place.over {
                run(over, triangles)?;
            }
            Ok(())
        })();
        done.map(|()| Some(sums)).inspect_err(|_: &String| {
            let _ = gpu::destroy_buffer(sums);
        })
    }
}

fn free(members: &[Member]) {
    for member in members {
        let _ = gpu::destroy_buffer(member.buffer);
    }
}

fn give(members: &[Member]) -> Result<(), String> {
    for member in members {
        let count = member.size / u64::from(member.layout.stride);
        buffer_members::give(OUTPUT, member.key, member.buffer, count, &member.layout).map_err(|error| error.message)?;
    }
    Ok(())
}

impl Node {
    fn drop_coming(&mut self) {
        if let Some(coming) = self.coming.take() {
            free(coming.members.as_deref().unwrap_or_default());
            if self.shown.as_ref().is_none_or(|(shown, _)| *shown != coming.mesh) {
                meshes::close(coming.mesh);
            }
        }
    }

    fn fail(&mut self, why: String) {
        self.drop_coming();
        self.error = why;
    }

    /// Looks at the file anew every [`LOOK`] evaluations: one changed on disk
    /// or that came back is read again, and the host answers the number it is
    /// open under while it is the same.
    fn look_again(&mut self) {
        self.looked += 1;
        if self.looked < LOOK || self.asset.is_empty() || self.coming.is_some() {
            return;
        }
        self.looked = 0;
        match meshes::open(&self.asset) {
            Ok(mesh) if self.error.is_empty() && self.shown.as_ref().is_some_and(|(shown, _)| *shown == mesh) => {}
            Ok(mesh) => {
                self.error.clear();
                self.coming = Some(Coming { mesh, place: self.place, members: None });
            }
            // The last model stays, and the node says what became of its file.
            Err(why) => self.error = why,
        }
    }

    fn run(&mut self) {
        if let Some(sums) = self.sums.take() {
            let _ = gpu::destroy_buffer(sums);
        }
        let asset = params::get_text("asset").unwrap_or_default();
        let place = asked_place();
        if asset != self.asset || place != self.place {
            self.asset = asset;
            self.place = place;
            self.error.clear();
            self.drop_coming();
            if self.asset.is_empty() {
                for key in ["vertices", "indices", "vertex_objects", "groups", "materials", "objects"] {
                    let _ = buffer_members::take_back(OUTPUT, key);
                }
                if let Some((shown, _)) = self.shown.take() {
                    meshes::close(shown);
                }
                self.facts = Facts::default();
            } else {
                match meshes::open(&self.asset) {
                    Ok(mesh) => self.coming = Some(Coming { mesh, place, members: None }),
                    Err(why) => self.error = why,
                }
            }
        }
        self.look_again();
        if !self.place.plain() && self.passes.is_none() {
            match Passes::ask() {
                Ok(passes) => self.passes = Some(passes),
                Err(why) => return self.fail(why),
            }
        }
        let Some(mut coming) = self.coming.take() else { return };
        if coming.members.is_none() {
            match meshes::state(coming.mesh) {
                MeshState::Loading(_) => {
                    self.coming = Some(coming);
                    return;
                }
                MeshState::Failed(why) => {
                    self.coming = Some(coming);
                    return self.fail(why);
                }
                MeshState::Ready => match coming.members() {
                    Ok(members) => coming.members = Some(members),
                    Err(why) => {
                        self.coming = Some(coming);
                        return self.fail(why);
                    }
                },
            }
        }
        let mut sums = None;
        let done = coming.send().and_then(|sent| {
            if !sent {
                return Ok(false);
            }
            if !coming.place.plain() {
                let passes = self.passes.as_mut().ok_or("the passes that stand a model were not asked for")?;
                let Some(ready) = passes.poll()? else { return Ok(false) };
                sums = coming.stand(ready)?;
            }
            give(coming.members.as_deref().unwrap_or_default())?;
            Ok(true)
        });
        self.sums = sums;
        match done {
            Ok(true) => {
                // What was shown before is closed; its buffers stay with
                // whoever still reads them.
                let shown = self.shown.replace((coming.mesh, self.asset.clone()));
                if let Some((before, _)) = shown.filter(|(before, _)| *before != coming.mesh) {
                    meshes::close(before);
                }
                self.facts = Facts::of(coming.mesh, &coming.place);
            }
            Ok(false) => self.coming = Some(coming),
            Err(why) => {
                self.coming = Some(coming);
                self.fail(why);
            }
        }
    }

    /// The model's name beside its buffers, by which its pictures are opened;
    /// said each evaluation, as a value on a bundle stands for one.
    fn name(&self) {
        if let Some((_, asset)) = &self.shown {
            let member = ControlMember { key: "asset".into(), value: Value::Text(asset.clone()) };
            let _ = bundles::publish(OUTPUT, &[member]);
        }
    }

    /// Writes what the node says of itself where it changed.
    fn say(&mut self) {
        let status = match (&self.coming, self.error.is_empty(), &self.shown) {
            (_, false, _) => "error",
            (Some(_), ..) => "loading",
            (None, _, Some(_)) => "ready",
            _ => "idle",
        };
        // The card's word and its cause: a file that can't be read, or what
        // its reader found.
        let waits = self.coming.as_ref().filter(|coming| coming.members.is_none());
        let waits = waits.and_then(|coming| match meshes::state(coming.mesh) {
            MeshState::Loading(_) => meshes::notes(coming.mesh).into_iter().next(),
            _ => None,
        });
        let (state, cause, detail) = if !self.error.is_empty() {
            ("unavailable", "model not read".to_string(), self.error.clone())
        } else if let Some(waits) = waits {
            ("stalled", waits.found.clone(), waits.found)
        } else if self.shown.is_some() {
            ("live", self.facts.cause.clone(), self.facts.notes.clone())
        } else {
            ("idle", String::new(), String::new())
        };
        let facts = &self.facts;
        let now = [
            ("status/status", Value::Text(status.into())),
            ("status/error", Value::Text(self.error.clone())),
            ("status/state", Value::Text(state.into())),
            ("status/state_cause", Value::Text(cause)),
            ("status/state_detail", Value::Text(detail)),
            ("status/size", Value::Text(facts.size.clone())),
            ("status/triangles", Value::Integer(facts.triangles)),
            ("status/vertices", Value::Integer(facts.vertices)),
            ("status/objects", Value::Integer(facts.objects)),
            ("status/materials", Value::Integer(facts.materials)),
        ];
        for (leaf, value) in &now {
            if !self.said.iter().any(|(said, held)| said == leaf && same(held, value)) {
                let _ = state_access::set(leaf, value);
            }
        }
        self.said = now.into();
    }
}

fn same(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Text(a), Value::Text(b)) => a == b,
        (Value::Integer(a), Value::Integer(b)) => a == b,
        _ => false,
    }
}

fn asked_place() -> Place {
    let on = |name: &str| params::get_bool(name).unwrap_or(false);
    let scale = params::get_float("scale").ok().filter(|scale| scale.is_finite() && *scale > 0.0).unwrap_or(1.0);
    Place {
        scale: scale as f32,
        z_up: params::get_text("up_axis").is_ok_and(|axis| axis == "Z"),
        over: on("turn_faces"),
        normals: on("new_normals"),
    }
}

/// What the shown model is, in the words and numbers its node says.
#[derive(Default)]
struct Facts {
    size: String,
    triangles: i64,
    vertices: i64,
    objects: i64,
    materials: i64,
    /// What its reader found, short for the card, and the whole of it.
    cause: String,
    notes: String,
}

impl Facts {
    fn of(mesh: u32, place: &Place) -> Self {
        let Ok(what) = meshes::describe(mesh) else { return Self::default() };
        let mut around = ([f32::INFINITY; 3], [f32::NEG_INFINITY; 3]);
        for group in what.groups.iter().filter(|group| group.index_count > 0) {
            let (low, high) = corners(group.box_.low, group.box_.high);
            let (low, high) = place.bounds(low, high);
            for axis in 0..3 {
                around.0[axis] = around.0[axis].min(low[axis]);
                around.1[axis] = around.1[axis].max(high[axis]);
            }
        }
        let side = |axis: usize| (around.1[axis] - around.0[axis]).max(0.0);
        let held = |wanted: fn(&Stream) -> bool| {
            what.streams.iter().find(|stream| wanted(&stream.name)).map_or(0, |stream| stream.bytes as i64)
        };
        let notes = meshes::notes(mesh);
        let whole = |note: &bindings::sentinel::mesh::types::Note| {
            let named = if note.object.is_empty() { String::new() } else { format!("{}: ", note.object) };
            let parts = [&note.found, &note.done, &note.fix];
            let parts: Vec<&str> = parts.into_iter().map(String::as_str).filter(|part| !part.is_empty()).collect();
            format!("{named}{}", parts.join("; "))
        };
        Self {
            size: format!("{:.2} x {:.2} x {:.2} m", side(0), side(1), side(2)),
            triangles: held(|name| matches!(name, Stream::Indices)) / 12,
            vertices: held(|name| matches!(name, Stream::Vertices)) / 64,
            objects: what.objects.len() as i64,
            materials: what.materials.len() as i64,
            cause: match notes.as_slice() {
                [] => String::new(),
                [one] => one.found.clone(),
                [first, rest @ ..] => format!("{}, and {} more", first.found, rest.len()),
            },
            notes: notes.iter().map(whole).collect::<Vec<_>>().join("\n"),
        }
    }
}

struct Component;

impl Guest for Component {
    fn init() {}

    fn process(state: Vec<u8>) -> Vec<u8> {
        NODE.with_borrow_mut(|node| {
            node.run();
            node.name();
            node.say();
        });
        state
    }

    fn on_event(_name: String, _payload: Vec<u8>) {}
}

bindings::export!(Component with_types_in bindings);
