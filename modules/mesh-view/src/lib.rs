//! Mesh View: a model lit plainly, with a camera to turn it.
//!
//! One cable brings the model's buffers and its name. The buffers are drawn as
//! they stand on the card; by the name the node opens the model for its
//! materials' pictures, which arrive over a few evaluations while the model
//! already shows in its plain colours. Buffers without a name, from a module
//! that makes its own, are drawn in their first material.

#[allow(warnings)]
mod bindings;
mod plan;

use std::cell::RefCell;

use bindings::exports::sentinel::lifecycle::lifecycle::Guest;
use bindings::sentinel::buffers::buffers;
use bindings::sentinel::context::picture;
use bindings::sentinel::bundles::bundles;
use bindings::sentinel::graphics0_3_0::gpu;
use bindings::sentinel::graphics0_3_0::types::{
    self as g, Binding, BindingAccess, BindingKind, BindingLayoutEntry, BindingResource, Diagnostic, TextureFormat,
};
use bindings::sentinel::graphics0_4_0::types::{BlendMode, CullMode, DrawState, PrimitiveTopology};
use bindings::sentinel::graphics0_5_0::types::DepthMode;
use bindings::sentinel::graphics0_6_0::types::DrawCount;
use bindings::sentinel::graphics0_7_0::types::{
    Attachment, DepthAttachment, IndexSource, IndexedDraw, SamplerAsk, TextureAsk,
};
use bindings::sentinel::graphics0_7_0::{draws as passes, samplers, textures};
use bindings::sentinel::host0_16_0::output_extent;
use bindings::sentinel::host0_4_0::buffer_transfer;
use bindings::sentinel::host0_5_0::state_access;
use bindings::sentinel::mesh::meshes::{self, MeshState};
use bindings::sentinel::mesh::types::{Alpha, Description, PictureUse, Stream};
use bindings::sentinel::node_context::context;
use bindings::sentinel::state::params;
use bindings::sentinel::state::types::Value;
use plan::{Part, Plan};

const INPUT: &str = "mesh";
const OUTPUT: &str = "image";
/// The picture's size where no panel asks another.
const SIZE: (u32, u32) = (1280, 720);
/// copy-src, copy-dst, sampled, and drawn into for its smaller copies.
const PICTURE: u32 = 1 | 2 | 4 | 16;
/// The picture drawn and the one given, which a compute pass writes.
const DRAWN: u32 = 4 | 16;
const GIVEN: u32 = 1 | 4 | 8;
/// copy-src, copy-dst, storage.
const BUFFER: u32 = 4 | 8 | 128;
/// A vertex's own color, and its place and the rest, in bytes; and the most
/// of them one call sends.
const COLOR: u64 = 16;
const VERTEX: u64 = 64;
const SENT: u64 = 64 << 20;
/// The most bytes a model's pictures take here, a third more with their
/// smaller copies; past it each is made smaller.
const PICTURE_BYTES: u64 = 1 << 30;
/// How many samples a picture seen at a slant takes.
const SLANT: u8 = 8;
const LARGEST_PICTURE: u32 = 4096;
/// The evaluations between two looks at the file: about a second.
const LOOK: u32 = 60;

fn failed(code: &str, message: String) -> Diagnostic {
    Diagnostic {
        stage: "cook".into(),
        code: code.into(),
        message,
        source: None,
        binding: None,
        revision: String::new(),
        scope: g::DiagnosticScope::ActiveRevision,
        tick: None,
    }
}

fn number(name: &str, or: f64) -> f32 {
    params::get_float(name).ok().filter(|value| value.is_finite()).unwrap_or(or) as f32
}

fn chosen(name: &str) -> String {
    params::get_text(name).unwrap_or_default()
}

fn at(slot: u32, access: BindingAccess, payload: BindingResource) -> Binding {
    Binding { slot, access, payload }
}

fn entry(slot: u32, kind: BindingKind, access: BindingAccess, bytes: u64) -> BindingLayoutEntry {
    BindingLayoutEntry { slot, kind, access, texture_format: None, min_binding_size: bytes }
}

/// `source` as the file it stands in, so an error names its own line.
fn lines(file: &str, source: &str) -> g::SourceMap {
    let source_lines: Vec<String> = source.lines().map(str::to_string).collect();
    vec![g::SourceSpan {
        generated_start_line: 1,
        generated_end_line: source_lines.len() as u32,
        file: file.into(),
        source_start_line: 1,
        source_lines,
    }]
}

/// A shader on its way, or ready.
enum Program {
    Asked(g::CandidateId),
    Ready(g::Shader),
}

impl Program {
    /// The shader once it is there.
    fn poll(&mut self) -> Result<Option<g::Shader>, Diagnostic> {
        if let Self::Asked(candidate) = self {
            match gpu::shader_status(*candidate)? {
                g::ShaderAdmissionStatus::Pending => return Ok(None),
                g::ShaderAdmissionStatus::Failed(why) => return Err(why),
                g::ShaderAdmissionStatus::Ready(ready) => *self = Self::Ready(ready.handle),
            }
        }
        match self {
            Self::Ready(shader) => Ok(Some(*shader)),
            Self::Asked(_) => Ok(None),
        }
    }
}

struct Programs {
    /// The samples in a pixel its two drawing shaders are made for.
    samples: u32,
    measure: Program,
    solid: Program,
    clear: Program,
    present: Program,
}

impl Programs {
    fn ask(samples: u32) -> Result<Self, Diagnostic> {
        use BindingAccess::{ReadOnly, ReadWrite, WriteOnly};
        use BindingKind::{FilteringSampler, SampledTexture, StorageBuffer, StorageTexture, UniformBuffer};
        let compute = |label: &str, source: &str, layout: &[BindingLayoutEntry]| {
            let map = lines(&format!("{label}.wgsl"), source);
            gpu::submit_shader(label, source, g::ShaderStage::Compute, layout, None, &map).map(Program::Asked)
        };
        let mut model = vec![entry(0, UniformBuffer, ReadOnly, plan::LOOK_BYTES as u64)];
        model.extend([64, 4, 16, 80, 16].iter().zip(1..).map(|(size, slot)| entry(slot, StorageBuffer, ReadOnly, *size)));
        model.push(entry(6, FilteringSampler, ReadOnly, 0));
        model.extend((7..12).map(|slot| entry(slot, SampledTexture, ReadOnly, 0)));
        model.push(entry(12, StorageBuffer, ReadOnly, COLOR));
        let draw = |label: &str, blend: BlendMode, depth: DepthMode| {
            let state = DrawState { topology: PrimitiveTopology::TriangleList, cull: CullMode::None, blend };
            let source = include_str!("model.wgsl");
            let shape = TextureFormat::Rgba16Float;
            let map = lines("model.wgsl", source);
            passes::submit_draw_shader_with(label, source, &model, shape, state, Some(depth), samples, &map)
                .map(Program::Asked)
        };
        let mut image = entry(2, StorageTexture, WriteOnly, 0);
        image.texture_format = Some(TextureFormat::Rgba16Float);
        Ok(Self {
            samples,
            measure: compute(
                "measure",
                include_str!("measure.wgsl"),
                &[entry(0, StorageBuffer, ReadOnly, 48), entry(1, StorageBuffer, ReadWrite, 16)],
            )?,
            solid: draw("model", BlendMode::None, DepthMode::TestAndWrite)?,
            clear: draw("glass", BlendMode::Premultiplied, DepthMode::TestOnly)?,
            present: compute(
                "present",
                include_str!("present.wgsl"),
                &[
                    entry(0, UniformBuffer, ReadOnly, 16),
                    entry(1, SampledTexture, ReadOnly, 0),
                    image,
                ],
            )?,
        })
    }
}

impl Programs {
    fn let_go(self) -> Result<(), Diagnostic> {
        for mut program in [self.measure, self.solid, self.clear, self.present] {
            match (program.poll(), &program) {
                (Ok(Some(shader)), _) => gpu::destroy_shader(shader)?,
                (_, Program::Asked(candidate)) => drop(gpu::cancel_shader(*candidate)),
                _ => {}
            }
        }
        Ok(())
    }
}

/// What stays from one evaluation to the next.
struct Kept {
    programs: Programs,
    wrap: g::Sampler,
    /// One texel, bound where a material has no picture; the shader leaves it out.
    blank: g::Texture,
    extent: g::Buffer,
    canvas: Option<Canvas>,
}

/// The picture given, the model drawn, its depth, and with smooth edges the
/// texture of 4 samples it's drawn in.
struct Canvas {
    size: (u32, u32),
    samples: u32,
    given: g::Texture,
    depth: g::Texture,
    drawn: g::Texture,
    smooth: Option<g::Texture>,
}

impl Canvas {
    fn new(size: (u32, u32), samples: u32) -> Result<Self, Diagnostic> {
        let texture = |format, usage, samples| {
            let size = g::Extent3d { width: size.0, height: size.1, depth: 1 };
            textures::allocate_texture_with(TextureAsk { size, format, usage, levels: 1, samples })
        };
        Ok(Self {
            size,
            samples,
            given: texture(TextureFormat::Rgba16Float, GIVEN, 1)?,
            depth: texture(TextureFormat::Depth32Float, 16, samples)?,
            drawn: texture(TextureFormat::Rgba16Float, DRAWN, 1)?,
            smooth: (samples > 1).then(|| texture(TextureFormat::Rgba16Float, 16, samples)).transpose()?,
        })
    }

    fn let_go(self) -> Result<(), Diagnostic> {
        self.smooth.into_iter().chain([self.drawn, self.given, self.depth]).try_for_each(gpu::destroy_texture)
    }
}

/// The model opened by its name, for its materials and their pictures.
struct Model {
    asset: String,
    mesh: Option<u32>,
    /// What to draw of it, and its runs' buffer.
    plan: Option<(Plan, g::Buffer)>,
    /// The plan waits for no more words of the model.
    settled: bool,
    /// Each picture's texture, its bytes there or still to come, and whether
    /// it's a color, read as linear light.
    pictures: Vec<(g::Texture, bool, bool)>,
    /// The colors its vertices have of their own: their buffer, the bytes
    /// there and all of them.
    colors: Option<(g::Buffer, u64, u64)>,
    /// The evaluations since its file was last looked at.
    looked: u32,
}

impl Model {
    /// One whose file does not open is drawn plain: its buffers are here, and
    /// the Mesh says what is wrong with the file.
    fn open(asset: String) -> Self {
        let mesh = Some(&asset).filter(|asset| !asset.is_empty()).and_then(|asset| meshes::open(asset).ok());
        Self { asset, mesh, plan: None, settled: mesh.is_none(), pictures: Vec::new(), colors: None, looked: 0 }
    }

    /// Whether its file is another by now, and read.
    fn changed(&mut self) -> bool {
        self.looked += 1;
        if self.looked < LOOK || self.asset.is_empty() {
            return false;
        }
        self.looked = 0;
        let Ok(now) = meshes::open(&self.asset) else { return false };
        if Some(now) == self.mesh {
            return false;
        }
        match meshes::state(now) {
            MeshState::Ready => true,
            MeshState::Loading(_) => false,
            MeshState::Failed(_) => {
                meshes::close(now);
                false
            }
        }
    }

    fn close(self) {
        if let Some((_, runs)) = self.plan {
            let _ = gpu::destroy_buffer(runs);
        }
        for (picture, ..) in self.pictures {
            let _ = gpu::destroy_texture(picture);
        }
        if let Some((colors, ..)) = self.colors {
            let _ = gpu::destroy_buffer(colors);
        }
        if let Some(mesh) = self.mesh {
            meshes::close(mesh);
        }
    }

    /// The plan for a mesh of `indices` indices: the model's own where it is
    /// that model, else all of it in one material.
    fn planned(&mut self, indices: u64) -> Result<(), Diagnostic> {
        let state = self.mesh.map(|mesh| (mesh, meshes::state(mesh)));
        let waits = matches!(state, Some((_, MeshState::Loading(_))));
        let current = self.plan.as_ref().is_some_and(|(plan, _)| plan.indices == indices);
        if current && (self.settled || waits) {
            return Ok(());
        }
        // A model that no longer reads is drawn plain: its buffers are here,
        // and the Mesh says what is wrong with the file.
        let described = match state {
            Some((mesh, MeshState::Ready)) => Some(meshes::describe(mesh).map_err(|why| failed("model", why))?),
            _ => None,
        };
        self.settled = !waits;
        let plan = match &described {
            Some(what) => Plan::of(&parts(what), indices),
            None => Plan::whole(indices),
        };
        let bytes = plan.run_bytes();
        let runs = gpu::allocate_buffer(bytes.len() as u64, BUFFER)?;
        buffer_transfer::write(runs, 0, &bytes).map_err(|why| failed(&why.code, why.message))?;
        if let Some((_, before)) = self.plan.replace((plan, runs)) {
            gpu::destroy_buffer(before)?;
        }
        if let (Some(what), true) = (&described, self.colors.is_none()) {
            // The first set, white at each vertex the file gave none.
            let bytes = |name: fn(&Stream) -> bool| {
                what.streams.iter().find(|held| name(&held.name)).map_or(0, |held| held.bytes)
            };
            let colors = bytes(|name| matches!(name, Stream::Color(0)));
            if colors > 0 && colors / COLOR == bytes(|name| matches!(name, Stream::Vertices)) / VERTEX {
                self.colors = Some((gpu::allocate_buffer(colors, BUFFER)?, 0, colors));
            }
        }
        if let (Some(what), true) = (&described, self.pictures.is_empty()) {
            let sizes: Vec<(u32, u32)> = what.pictures.iter().map(|picture| (picture.width, picture.height)).collect();
            let colors = colors(what);
            for (index, (width, height)) in plan::fitted(&sizes, LARGEST_PICTURE, PICTURE_BYTES).into_iter().enumerate()
            {
                let size = g::Extent3d { width, height, depth: 1 };
                let color = colors.contains(&(index as u32));
                let format = if color { TextureFormat::Bgra8UnormSrgb } else { TextureFormat::Rgba8Unorm };
                let ask = TextureAsk { size, format, usage: PICTURE, levels: 0, samples: 1 };
                self.pictures.push((textures::allocate_texture_with(ask)?, false, color));
            }
        }
        Ok(())
    }

    /// Sends the colors and pictures still to come, as far as this evaluation
    /// takes them.
    fn send(&mut self) -> Result<(), Diagnostic> {
        let Some(mesh) = self.mesh else { return Ok(()) };
        if let Some((buffer, sent, bytes)) = &mut self.colors {
            while sent < bytes {
                let length = (*bytes - *sent).min(SENT);
                match meshes::upload(mesh, &Stream::Color(0), 0.0, *sent, length, *buffer, *sent) {
                    Ok(()) => *sent += length,
                    Err(why) if why.code == "would-block" => return Ok(()),
                    Err(why) => return Err(failed(&why.code, why.message)),
                }
            }
        }
        for (index, (texture, sent, _)) in self.pictures.iter_mut().enumerate().filter(|(_, (_, sent, _))| !*sent) {
            match meshes::upload_picture(mesh, index as u32, *texture) {
                Ok(()) => {
                    // A picture of one texel is its own smallest copy.
                    match textures::fill_levels(*texture) {
                        Err(why) if why.code != "texture-levels" => return Err(why),
                        _ => *sent = true,
                    }
                }
                Err(why) if why.code == "would-block" => return Ok(()),
                Err(why) => return Err(failed(&why.code, why.message)),
            }
        }
        Ok(())
    }

    /// The colors of the `vertices` on the cable, once they are all here.
    fn colored(&self, vertices: u64) -> Option<g::Buffer> {
        self.colors.filter(|(_, sent, bytes)| sent == bytes && *bytes == vertices * COLOR).map(|(colors, ..)| colors)
    }

    /// What it still waits for, or that it's whole.
    fn status(&self) -> &'static str {
        match () {
            _ if self.colors.is_some_and(|(_, sent, bytes)| sent < bytes) => "loading colors",
            _ if self.pictures.iter().any(|(_, sent, _)| !*sent) => "loading pictures",
            _ => "ready",
        }
    }

    /// The texture to read, whether it's there, and whether it reads as
    /// linear light.
    fn picture(&self, used: Option<u32>, blank: g::Texture) -> (g::Texture, bool, bool) {
        let held = used.and_then(|index| self.pictures.get(index as usize)).filter(|(_, sent, _)| *sent);
        held.map_or((blank, false, false), |held| *held)
    }
}

/// The pictures its materials use as colors alone.
fn colors(what: &Description) -> Vec<u32> {
    let of = |color: bool| -> Vec<u32> {
        let used = what.materials.iter().flat_map(|held| match color {
            true => vec![&held.base_color_picture, &held.emissive_picture],
            false => vec![&held.metal_rough_picture, &held.normal_picture, &held.occlusion_picture],
        });
        used.flatten().map(|used| used.picture).collect()
    };
    let numbers = of(false);
    of(true).into_iter().filter(|picture| !numbers.contains(picture)).collect()
}

/// The model's groups with what each needs drawn.
fn parts(what: &Description) -> Vec<Part> {
    let used = |picture: &Option<PictureUse>| {
        // The first set of picture coordinates is the one on the cable.
        picture.as_ref().filter(|picture| picture.uv_set == 0).map(|picture| plan::Picture {
            index: picture.picture,
            place: [picture.scale.0, picture.scale.1, picture.offset.0, picture.offset.1],
            turn: picture.turn,
        })
    };
    let of = |group: &bindings::sentinel::mesh::types::Group| {
        let material = what.materials.get(group.material as usize);
        Part {
            index: group.first_index,
            count: group.index_count,
            material: group.material,
            clear: material.is_some_and(|material| matches!(material.alpha, Alpha::Blend)),
            pictures: material.map_or_else(Default::default, |material| {
                [
                    used(&material.base_color_picture),
                    used(&material.metal_rough_picture),
                    used(&material.normal_picture),
                    used(&material.occlusion_picture),
                    used(&material.emissive_picture),
                ]
            }),
        }
    };
    what.groups.iter().map(of).collect()
}

/// The Background parameter's color, near black while it reads none.
fn background() -> [f32; 3] {
    let text = context::parameter_json("background").unwrap_or_default();
    let mut lanes = text.trim_matches(['[', ']', ' ']).split(',').map(|lane| lane.trim().parse::<f32>().ok());
    let mut next = || lanes.next().flatten().filter(|value| value.is_finite());
    match (next(), next(), next()) {
        (Some(red), Some(green), Some(blue)) => [red, green, blue],
        _ => [0.02, 0.022, 0.026],
    }
}

/// The camera as the picture's own drags and keys move it: orbiting, the eye
/// is its target less the way it looks times its distance. Position and
/// Target Z count toward the audience, the other way from the model's.
fn camera((width, height): (u32, u32)) -> plan::Camera {
    let yaw = number("camera_yaw", 30.0).to_radians();
    let pitch = number("camera_pitch", -15.0).to_radians().clamp(-1.5533, 1.5533);
    let forward = [yaw.sin() * pitch.cos(), pitch.sin(), yaw.cos() * pitch.cos()];
    let mut eye = [number("camera_pos_x", 0.0), number("camera_pos_y", 0.6), -number("camera_pos_z", 3.0)];
    if chosen("camera_mode") != "fly" {
        let away = number("camera_distance", 3.0).clamp(0.01, 1000.0);
        let target =
            [number("camera_target_x", 0.0), number("camera_target_y", 0.0), -number("camera_target_z", 0.0)];
        eye = std::array::from_fn(|axis| target[axis] - forward[axis] * away);
    }
    let near = number("camera_near", 0.01).max(0.001);
    plan::Camera {
        right: [yaw.cos(), 0.0, -yaw.sin()],
        forward,
        eye,
        whole: chosen("view") != "Free",
        slope: (number("camera_fov", 45.0).clamp(10.0, 120.0).to_radians() * 0.5).tan(),
        aspect: width as f32 / height.max(1) as f32,
        near,
        far: number("camera_far", 100.0).max(near * 2.0),
        light: number("light", 0.7),
        turn: number("light_turn", 35.0).to_radians(),
        fill: number("fill", 0.35),
        within: picture::offset().map_or([0.0; 2], |(x, y)| [x / width.max(1) as f32, y / height.max(1) as f32]),
    }
}

#[derive(Default)]
struct Node {
    kept: Option<Kept>,
    model: Option<Model>,
    said: Option<String>,
}

impl Node {
    fn kept(held: &mut Option<Kept>, samples: u32) -> Result<&mut Kept, Diagnostic> {
        if held.is_none() {
            let blank = gpu::allocate_texture(
                g::Extent3d { width: 1, height: 1, depth: 1 },
                TextureFormat::Rgba8Unorm,
                PICTURE,
            )?;
            *held = Some(Kept {
                programs: Programs::ask(samples)?,
                wrap: samplers::allocate_sampler_with(SamplerAsk {
                    min: g::SamplerFilter::Linear,
                    mag: g::SamplerFilter::Linear,
                    between_levels: g::SamplerFilter::Linear,
                    wrap_u: g::SamplerWrap::Repeat,
                    wrap_v: g::SamplerWrap::Repeat,
                    anisotropy: SLANT,
                    level_min: 0.0,
                    level_max: 32.0,
                })?,
                blank,
                extent: gpu::allocate_buffer(16, BUFFER)?,
                canvas: None,
            });
        }
        held.as_mut().ok_or_else(|| failed("gpu", "nothing was kept".into()))
    }

    fn run(&mut self) -> Result<&'static str, Diagnostic> {
        let samples = if chosen("smoothing") == "Off" { 1 } else { 4 };
        let kept = Self::kept(&mut self.kept, samples)?;
        if kept.programs.samples != samples {
            // The last picture stands until the shaders for the other number are there.
            let before = std::mem::replace(&mut kept.programs, Programs::ask(samples)?);
            before.let_go()?;
        }
        let shaders = (
            kept.programs.measure.poll()?,
            kept.programs.solid.poll()?,
            kept.programs.clear.poll()?,
            kept.programs.present.poll()?,
        );
        let (Some(measure), Some(solid), Some(clear), Some(present)) = shaders else { return Ok("preparing") };

        let size = output_extent::asked(OUTPUT).filter(|(width, height)| *width > 0 && *height > 0).unwrap_or(SIZE);
        if kept.canvas.as_ref().is_none_or(|held| (held.size, held.samples) != (size, samples)) {
            let made = Canvas::new(size, samples)?;
            gpu::set_output_texture(OUTPUT, made.given)?;
            if let Some(before) = kept.canvas.replace(made) {
                before.let_go()?;
            }
        }
        let Some(Canvas { given, depth, drawn, smooth, .. }) = &kept.canvas else { return Ok("preparing") };
        let (wrap, blank, extent) = (kept.wrap, kept.blank, kept.extent);

        let asset = match bundles::read(INPUT, "asset") {
            Ok(Some(Value::Text(asset))) => asset,
            _ => String::new(),
        };
        if self.model.as_mut().is_none_or(|model| model.asset != asset || model.changed()) {
            if let Some(before) = self.model.take() {
                before.close();
            }
            self.model = Some(Model::open(asset));
        }
        let Some(model) = &mut self.model else { return Ok("idle") };

        let linked = |key: &str| {
            let held = buffers::input(&format!("{INPUT}.{key}"));
            held.ok().flatten().filter(|held| held.count > 0)
        };
        let held = (linked("vertices"), linked("indices"), linked("groups"), linked("materials"));
        let mut status = "idle";
        let read = |slot, handle| at(slot, BindingAccess::ReadOnly, BindingResource::BufferHandle(handle));
        let shown = |slot, texture| at(slot, BindingAccess::ReadOnly, BindingResource::TextureHandle(texture));
        let mut draws = Vec::new();
        if let (Some(vertices), Some(indices), Some(groups), Some(materials)) = held {
            model.planned(indices.count)?;
            model.send()?;
            let once = g::Extent3d { width: 1, height: 1, depth: 1 };
            let whole = at(1, BindingAccess::ReadWrite, BindingResource::BufferHandle(extent));
            gpu::dispatch_compute(measure, &[read(0, groups.handle), whole], once)?;
            let camera = camera(size);
            let colors = model.colored(vertices.count);
            if let Some((plan, runs)) = &model.plan {
                for draw in &plan.draws {
                    let found = draw.pictures.map(|used| model.picture(used.map(|used| used.index), blank));
                    let look = camera.look(draw, found.map(|held| held.1), found.map(|held| held.2), samples, colors.is_some());
                    let mut bindings = vec![
                        at(0, BindingAccess::ReadOnly, BindingResource::UniformData(look)),
                        read(1, vertices.handle),
                        read(2, indices.handle),
                        read(3, *runs),
                        read(4, materials.handle),
                        read(5, extent),
                        at(6, BindingAccess::ReadOnly, BindingResource::SamplerHandle(wrap)),
                    ];
                    bindings.extend(found.iter().zip(7..).map(|((texture, ..), slot)| shown(slot, *texture)));
                    // Without colors of its own the shader reads none, and any buffer stands there.
                    bindings.push(read(12, colors.unwrap_or(extent)));
                    let offset = draw.index.map(|index| u64::from(index) * 4);
                    draws.push(IndexedDraw {
                        shader: if draw.clear { clear } else { solid },
                        bindings,
                        indices: offset.map(|offset| IndexSource { buffer: indices.handle, offset, wide: true }),
                        count: DrawCount::Number(draw.vertices),
                        instances: DrawCount::Number(1),
                    });
                }
            }
            status = model.status();
        }
        // With nothing to draw the background stands alone, and the picture
        // drawn last is left out.
        let shows = if draws.is_empty() { 0.0 } else { 1.0 };
        if !draws.is_empty() {
            let target = Attachment { texture: smooth.unwrap_or(*drawn), resolve_to: smooth.map(|_| *drawn) };
            passes::draw_list_with(target, Some(DepthAttachment { texture: *depth, clear: true }), &draws)?;
        }
        let [red, green, blue] = background();
        let background = [red, green, blue, shows].iter().flat_map(|value: &f32| value.to_le_bytes()).collect();
        let groups = g::Extent3d { width: size.0.div_ceil(8), height: size.1.div_ceil(8), depth: 1 };
        let mut bindings = vec![at(0, BindingAccess::ReadOnly, BindingResource::UniformData(background))];
        bindings.push(shown(1, *drawn));
        bindings.push(at(2, BindingAccess::WriteOnly, BindingResource::TextureHandle(*given)));
        gpu::dispatch_compute(present, &bindings, groups)?;
        Ok(status)
    }
}

struct Component;

thread_local! {
    static NODE: RefCell<Node> = RefCell::default();
}

impl Guest for Component {
    fn init() {}

    fn process(state: Vec<u8>) -> Vec<u8> {
        NODE.with_borrow_mut(|node| {
            let now = match node.run() {
                Ok(status) => status.to_string(),
                Err(why) => {
                    let _ = gpu::report_diagnostic(&why);
                    "error".to_string()
                }
            };
            if node.said.as_ref() != Some(&now) {
                let _ = state_access::set("status/status", &Value::Text(now.clone()));
                node.said = Some(now);
            }
        });
        state
    }

    fn on_event(_name: String, _payload: Vec<u8>) {}
}

bindings::export!(Component with_types_in bindings);
