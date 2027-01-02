//! CITP Server on the public API: a lighting desk lists the looks of
//! a Switcher with their names and pictures, and sees which one is on air.
//!
//! It takes one cable, a Switcher's `look`, which carries the picture and
//! says which input is on air and whether a fade runs. A look is the input's
//! own number, and the DMX value that picks it: DMX In writes the desk's
//! channel to the Switcher, and this node only shows. Nothing a desk sends by
//! CITP writes a parameter, calls an action or reaches another node.
//!
//! While Serve is on it stands on the network a person picked and on no
//! other: a TCP server (`sentinel:host/tcp-server@0.43.0`) on a port the
//! system chose, and once a second a datagram to CITP's two multicast groups
//! that says where. Off, or with no network picked, it holds no socket.
//!
//! A look that has stood on air for a second with no fade is pictured once:
//! drawn small on the GPU, packed by the host in its own colours
//! (`pack-nv12`), read back without a wait and pressed to a JPEG on a worker.
//! The pictures are the node's state, 0.7 MB at most with all 64 looks, saved
//! with the project. What a desk asks for, at its size and in its format, is made of
//! them on the same worker, twenty a second for all desks.
//!
//! It was tried with a desk written for it from CITP's text, and with no real
//! one yet. With a real desk, look first at two places where the text can be
//! read in two ways:
//! - The versions this server says it speaks (`wire::server`, its list after
//!   the count of three) go out with the small number first, as the text's
//!   other numbers do. A desk that takes the large one first reads 0.1, 1.1
//!   and 2.1: it lists no looks, or speaks 1.1. The line that writes them is
//!   `writer.raw(&[version.minor(), 1])`.
//! - What is on air (`wire::on_air`) has a form in 1.0 and one in 1.2 and none
//!   in 1.1, so a desk that speaks 1.1 is told it in 1.0's. A desk that lists
//!   the looks and shows none on air may want 1.1 in the header: `Msex::V1_0`
//!   in that function's first line.

#[allow(warnings)]
mod bindings;
mod desk;
mod live;
mod shelf;
mod thumb;
mod wire;

use std::cell::RefCell;
use std::collections::{BTreeMap, VecDeque};
use std::rc::Rc;

use bindings::exports::sentinel::host0_10_0::first_report::Guest as FirstReport;
use bindings::exports::sentinel::host0_5_0::background_job::Guest as BackgroundJob;
use bindings::exports::sentinel::lifecycle::lifecycle::Guest;
use bindings::sentinel::bundles::bundles;
use bindings::sentinel::graphics::gpu;
use bindings::sentinel::graphics::types::{
    Binding, BindingAccess, BindingResource, Extent3d, SamplerFilter, SamplerWrap, TextureFormat,
};
use bindings::sentinel::host0_13_0::network_interfaces::{self, NetworkInterface};
use bindings::sentinel::host0_26_0::texture_readback_converted::{self as packed, Region};
use bindings::sentinel::host0_39_0::links::{self, LinkPhase, WriteOutcome};
use bindings::sentinel::host0_43_0::tcp_server;
use bindings::sentinel::host0_4_0::{buffer_transfer, control_ports as ports, udp};
use bindings::sentinel::host0_5_0::{background, state_access};
use bindings::sentinel::host0_6_0::parameter_options;
use bindings::sentinel::host0_8_0::evaluation;
use bindings::sentinel::node_context::context;
use bindings::sentinel::state::params;
use bindings::sentinel::state::types::Value;
use desk::{Desk, Shown};
use live::Live;
use shelf::{look_number, Change, Shelf, Watch};
use thumb::{Made, Order, Rows, BATCH, KEPT};
use wire::{Format, Picture, Server};

const LOOK: &str = "look";
const FOLDER: &str = "Looks";
const PRODUCT: &str = "Sentinel 2";
const NO_NETWORK: &str = "none";
/// CITP's groups, the newer first, and their port.
const GROUPS: [&str; 2] = ["239.224.0.180", "224.0.0.180"];
const PORT: u16 = 4809;
const SECOND_NS: u64 = 1_000_000_000;
/// The desks served at once.
const DESKS: u8 = 4;
/// What is on air is said this often.
const ON_AIR_NS: u64 = SECOND_NS / 4;
/// The pictures sent in a second, for all desks together.
const PICTURES_A_SECOND: f64 = 20.0;
/// The pictures made that are held for the next desk that asks.
const HELD_BYTES: usize = 4 * 1024 * 1024;
const READ_LIMIT: u32 = 64;
/// The live picture's frames on their way from the GPU at most: where the
/// project's frames are slow, one alone would leave out most that are due.
const UNDER_WAY: usize = 2;
/// The live picture's frames between two tries at a better quality.
const BETTER_AFTER: u64 = 30;

/// Names a server by its project and node.
const NAMESPACE: sentinel_dmx::cid::Uuid = [
    0x3d, 0x5e, 0x0c, 0x64, 0x91, 0x2b, 0x4f, 0x7a, 0xa4, 0x18, 0x6b, 0xd2, 0x07, 0xe3, 0x9c, 0x51,
];

const USAGE_COPY_SRC: u32 = 1 << 0;
const USAGE_TEXTURE_BINDING: u32 = 1 << 2;
const USAGE_STORAGE_BINDING: u32 = 1 << 3;
/// A buffer the host packs into and a module reads back.
const BUFFER_COPY_SRC: u32 = 1 << 2;
const BUFFER_STORAGE: u32 = 1 << 7;

/// The picture made small: each texel the mean of samples over the part of the
/// look it stands for, one for every two of the look's texels each way and 64
/// at most, over black where the look is clear.
const SHRINK_WGSL: &str = r#"
@group(0) @binding(0) var source: texture_2d<f32>;
@group(0) @binding(1) var smooth_: sampler;
@group(0) @binding(2) var target_: texture_storage_2d<rgba16float, write>;

@compute @workgroup_size(8, 8, 1)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(target_);
    if (id.x >= size.x || id.y >= size.y) {
        return;
    }
    let taps = clamp((textureDimensions(source) + 2u * size - 1u) / (2u * size), vec2<u32>(1u), vec2<u32>(8u));
    var sum = vec3<f32>(0.0);
    for (var y = 0u; y < taps.y; y++) {
        for (var x = 0u; x < taps.x; x++) {
            let at = (vec2<f32>(id.xy) + (vec2<f32>(f32(x), f32(y)) + 0.5) / vec2<f32>(taps)) / vec2<f32>(size);
            sum += textureSampleLevel(source, smooth_, at, 0.0).rgb;
        }
    }
    textureStore(target_, vec2<i32>(id.xy), vec4<f32>(sum / f32(taps.x * taps.y), 1.0));
}
"#;

thread_local! {
    static NODE: RefCell<Node> = RefCell::new(Node::default());
}

#[derive(Default)]
struct Gpu {
    shader: Option<u32>,
    sampler: Option<u32>,
    looks: Small,
    live: Small,
}

/// Where one kind of picture is drawn small and packed.
#[derive(Default)]
struct Small {
    texture: Option<(u32, (u32, u32))>,
    frame: Option<(u32, u64)>,
}

impl Small {
    fn free(&mut self) {
        if let Some((texture, _)) = self.texture.take() {
            let _ = gpu::destroy_texture(texture);
        }
        if let Some((frame, _)) = self.frame.take() {
            let _ = gpu::destroy_buffer(frame);
        }
    }
}

/// A picture on its way from the GPU.
struct Read {
    ticket: u32,
    rows: Rows,
}

/// One on its way to the shelf.
struct Taking {
    number: u8,
    read: Read,
}

/// The live picture's frames: [`UNDER_WAY`] on the GPU, the oldest first, and one with the worker at most.
#[derive(Default)]
struct Streamed {
    rules: Live,
    reading: VecDeque<(live::Frame, Read)>,
    work: Option<(u32, live::Frame)>,
    /// The place of the JPEG's quality, and the frames since a better try.
    quality: (usize, u64),
    note: String,
}

enum Work {
    /// A look's JPEG.
    Keep(u8),
    /// Pictures desks asked for.
    Make(Vec<Order>),
}

struct Served {
    link: u32,
    socket: u32,
    address: String,
    name: String,
    said: u64,
}

#[derive(Clone, Debug, PartialEq)]
enum Status {
    Text(String),
    Integer(i64),
}

#[derive(Default)]
struct Node {
    shelf: Shelf,
    watch: Watch,
    gpu: Gpu,
    taking: Option<Taking>,
    work: Option<(u32, Work)>,
    /// Pictures made, the last used last; none for one that could not be.
    held: VecDeque<(Order, Option<Rc<Made>>)>,
    stream: Streamed,
    served: Option<Served>,
    desks: Vec<Desk>,
    interfaces: Option<(u64, Result<Vec<NetworkInterface>, String>)>,
    options: Option<Vec<(String, String)>>,
    id: String,
    forget: bool,
    on_air_said: u64,
    /// Pictures that may be sent now, and when that was counted.
    may_send: (f64, u64),
    sent: u64,
    ended: u64,
    unread: u64,
    note: String,
    /// Why desks may not find it, while the last datagram failed.
    unsaid: String,
    statuses: BTreeMap<&'static str, Status>,
}

fn text(name: &str) -> String {
    params::get_text(name).unwrap_or_default().trim().to_string()
}

/// Where the desk's two channels are, as CITP writes a DMX source: the Art-Net
/// net is the high part of the port address. Empty where nobody said.
fn dmx_source(protocol: &str, universe: i64, channel: i64) -> String {
    match protocol {
        "artnet" => format!("ArtNet/{}/{}/{channel}", universe >> 8, universe & 0xff),
        "sacn" => format!("BSRE1.31/{}/{channel}", universe.max(1)),
        _ => String::new(),
    }
}

/// The names a person typed, by look.
fn names() -> Result<Vec<String>, String> {
    #[derive(serde::Deserialize)]
    struct Row {
        #[serde(default)]
        name: String,
    }
    let typed = params::get_text("looks").unwrap_or_default();
    if typed.trim().is_empty() {
        return Ok(Vec::new());
    }
    let rows: Vec<Row> = serde_json::from_str(&typed).map_err(|error| format!("the looks' names can't be read ({error})"))?;
    Ok(rows.into_iter().map(|row| row.name).collect())
}

/// Which look the bundle on the input shows, and none while a fade runs or
/// where it names none.
fn on_air() -> (Option<u8>, bool) {
    let read = |key: &str| match bundles::read(LOOK, key) {
        Ok(Some(Value::Text(text))) => Some(text),
        Ok(Some(Value::JsonEncoded(json))) => serde_json::from_str(&json).ok(),
        _ => None,
    };
    let number = read("std.transition.to").as_deref().and_then(look_number);
    (number, read("std.transition.phase").as_deref() == Some("fading"))
}

/// This server's id: one node in one project has one, across saves; a copy of
/// the node, and another project, have their own.
fn own_id() -> Option<String> {
    let children = state_access::list("params", 1).ok()?;
    let node = children.first()?.path.strip_prefix("/sentinel/modules/")?.rsplit_once("/params/")?.0.to_string();
    let project = match state_access::get("/sentinel/project/id").ok()??.value {
        Value::Text(id) if !id.is_empty() => id,
        _ => return None,
    };
    let id = sentinel_dmx::cid::uuid_v5(&NAMESPACE, format!("{project}/{node}").as_bytes());
    let hex: String = id.iter().map(|byte| format!("{byte:02x}")).collect();
    Some(format!("{}-{}-{}-{}-{}", &hex[..8], &hex[8..12], &hex[12..16], &hex[16..20], &hex[20..]))
}

impl Gpu {
    /// Draws the look small, to be kept.
    fn take(&mut self, number: u8) -> Result<Taking, String> {
        let extent = context::input_extent(LOOK).map_err(|error| error.message)?.ok_or("the look has no picture yet")?;
        let read = self.draw(false, thumb::fitted((extent.width, extent.height), KEPT), KEPT)?;
        Ok(Taking { number, read })
    }

    /// Draws the look at `size`, `within` at most, and asks for its bytes.
    fn draw(&mut self, live: bool, (width, height): (u32, u32), within: (u32, u32)) -> Result<Read, String> {
        let look = gpu::get_input_texture(LOOK).map_err(|error| error.message)?;
        let shader = match self.shader {
            Some(shader) => shader,
            None => *self.shader.insert(gpu::register_shader("citp-server", SHRINK_WGSL).map_err(|error| error.message)?),
        };
        let sampler = match self.sampler {
            Some(sampler) => sampler,
            None => *self.sampler.insert(
                gpu::allocate_sampler(SamplerFilter::Linear, SamplerWrap::ClampToEdge).map_err(|error| error.message)?,
            ),
        };
        let to = if live { &mut self.live } else { &mut self.looks };
        let small = match to.texture {
            Some((small, size)) if size == (width, height) => small,
            other => {
                if let Some((old, _)) = other {
                    let _ = gpu::destroy_texture(old);
                    to.texture = None;
                }
                let usage = USAGE_STORAGE_BINDING | USAGE_TEXTURE_BINDING | USAGE_COPY_SRC;
                let small = gpu::allocate_texture(Extent3d { width, height, depth: 1 }, TextureFormat::Rgba16Float, usage)
                    .map_err(|error| error.message)?;
                to.texture = Some((small, (width, height)));
                small
            }
        };
        // Every size here packs into the largest one's rows.
        let most = u64::from(within.0.next_multiple_of(256)) * u64::from(within.1) * 3 / 2;
        let frame = match to.frame {
            Some((frame, _)) => frame,
            None => {
                let frame = gpu::allocate_buffer(most, BUFFER_STORAGE | BUFFER_COPY_SRC).map_err(|error| error.message)?;
                to.frame = Some((frame, 0));
                frame
            }
        };
        let read = BindingAccess::ReadOnly;
        let bindings = [
            Binding { slot: 0, access: read, payload: BindingResource::TextureHandle(look) },
            Binding { slot: 1, access: read, payload: BindingResource::SamplerHandle(sampler) },
            Binding { slot: 2, access: BindingAccess::WriteOnly, payload: BindingResource::TextureHandle(small) },
        ];
        let groups = Extent3d { width: width.div_ceil(8), height: height.div_ceil(8), depth: 1 };
        gpu::dispatch_compute(shader, &bindings, groups).map_err(|error| error.message)?;
        let layout = packed::pack_nv12(small, frame, Region { x: 0, y: 0, width, height }).map_err(|error| error.message)?;
        let generation = to.frame.map_or(1, |(_, generation)| generation + 1);
        to.frame = Some((frame, generation));
        let ticket = buffer_transfer::read_request(frame, 0, layout.size, generation).map_err(|error| error.message)?;
        let rows = Rows { width, height, pitch: layout.pitch, uv_offset: layout.uv_offset as u32 };
        Ok(Read { ticket, rows })
    }
}

/// How far the multicast goes: the picked network and no further, and from this computer's own address nowhere else.
fn ttl(address: &str) -> u8 {
    u8::from(!address.parse::<std::net::Ipv4Addr>().is_ok_and(|address| address.is_loopback()))
}

/// Why it doesn't serve: the word Sentinel shows on the card, its short cause, and the whole of it.
struct Stop {
    word: &'static str,
    cause: &'static str,
    words: String,
}

impl Stop {
    fn new(word: &'static str, cause: &'static str, words: impl Into<String>) -> Self {
        Self { word, cause, words: words.into() }
    }

    /// The host said no, or could not.
    fn host(code: &str, message: String) -> Self {
        match code {
            "capability-denied" => Self::new("blocked", "not permitted", message),
            _ => Self::new("unavailable", "can't listen", message),
        }
    }
}

impl Node {
    fn status(&mut self, leaf: &'static str, status: Status) {
        if self.statuses.get(leaf) == Some(&status) {
            return;
        }
        let value = match &status {
            Status::Text(text) => Value::Text(text.clone()),
            Status::Integer(number) => Value::Integer(*number),
        };
        if state_access::set(&format!("status/{leaf}"), &value).is_ok() {
            self.statuses.insert(leaf, status);
        }
    }

    fn tell(&mut self, change: &Change) {
        if !change.is_none() {
            for desk in &mut self.desks {
                desk.changed(change, &self.shelf);
            }
        }
    }

    /// Takes a picture that is due, and what the GPU and the worker finished.
    fn pictures(&mut self, on_air: Option<u8>, now: u64) {
        if self.taking.is_none() && !matches!(self.work, Some((_, Work::Keep(_)))) {
            if let Some(number) = self.watch.due(on_air, &self.shelf, now) {
                match self.gpu.take(number) {
                    Ok(taking) => self.taking = Some(taking),
                    Err(why) => self.note = format!("Look {number} isn't pictured: {why}"),
                }
            }
        }
        self.finish_work();
        if self.work.is_some() {
            return;
        }
        if let Some(taking) = self.taking.take() {
            match buffer_transfer::read_poll(taking.read.ticket) {
                Ok(None) => self.taking = Some(taking),
                Ok(Some(read)) => {
                    let _ = buffer_transfer::read_release(taking.read.ticket);
                    let job = thumb::keep_job(taking.read.rows, &read.bytes);
                    self.submit(job, Work::Keep(taking.number));
                }
                Err(error) => {
                    let _ = buffer_transfer::read_release(taking.read.ticket);
                    self.note = format!("Look {} isn't pictured: {}", taking.number, error.message);
                }
            }
        }
        if self.work.is_none() {
            self.make();
        }
    }

    fn submit(&mut self, job: Vec<u8>, work: Work) {
        match background::submit(&job) {
            Ok(handle) => self.work = Some((handle, work)),
            Err(error) => self.note = format!("A picture isn't made: {}", error.message),
        }
    }

    fn finish_work(&mut self) {
        let Some((handle, work)) = self.work.take() else { return };
        let done = match background::poll(handle) {
            Ok(background::JobState::Pending) => {
                self.work = Some((handle, work));
                return;
            }
            Ok(background::JobState::Done(bytes)) => Ok(bytes),
            Ok(background::JobState::Cancelled) => Err("it was stopped".to_string()),
            Ok(background::JobState::Failed(error)) | Err(error) => Err(error.message),
        };
        match work {
            Work::Keep(number) => match done {
                Ok(jpeg) => {
                    self.note.clear();
                    let change = self.shelf.picture(number, jpeg);
                    self.tell(&change);
                }
                Err(why) => self.note = format!("Look {number} isn't pictured: {why}"),
            },
            Work::Make(orders) => {
                let mut made = done.and_then(|bytes| thumb::made(&bytes)).unwrap_or_else(|why| {
                    self.note = format!("A picture isn't made: {why}");
                    Vec::new()
                });
                made.truncate(orders.len());
                let mut made = made.into_iter();
                for order in orders {
                    self.held.push_back((order, made.next().map(Rc::new)));
                }
                let size = |held: &VecDeque<(Order, Option<Rc<Made>>)>| -> usize {
                    held.iter().map(|(_, made)| 64 + made.as_ref().map_or(0, |made| made.bytes.len())).sum()
                };
                while size(&self.held) > HELD_BYTES {
                    self.held.pop_front();
                }
            }
        }
    }

    /// Hands the worker the next pictures desks wait for, each desk's first
    /// ones first.
    fn make(&mut self) {
        let mut orders: Vec<Order> = Vec::new();
        let most = self.desks.iter().map(|desk| desk.asks().count()).max().unwrap_or(0);
        'full: for place in 0..most {
            for ask in self.desks.iter().filter_map(|desk| desk.asks().nth(place)) {
                if orders.len() == BATCH {
                    break 'full;
                }
                if !orders.contains(&ask.order) && !self.held.iter().any(|(order, _)| *order == ask.order) {
                    orders.push(ask.order.clone());
                }
            }
        }
        if orders.is_empty() {
            return;
        }
        let with: Vec<(Order, Vec<u8>)> =
            orders.iter().map(|order| (order.clone(), self.shelf.jpeg(order.number).unwrap_or_default().to_vec())).collect();
        self.submit(thumb::make_job(&with), Work::Make(orders));
    }

    /// The live picture, while a desk asks for it: what the GPU and the worker
    /// finished goes on, then the frame that is due is drawn. Never waited for.
    fn stream(&mut self, on: bool, now: u64) {
        let stream = &mut self.stream;
        let here = |desk: u32| self.desks.iter().any(|one| one.id == desk);
        stream.rules.keep(now, here);
        if !on || self.served.is_none() {
            stream.rules.stop();
        }
        if stream.rules.desks() == 0 {
            // What was under way for nobody is let go.
            for (_, read) in stream.reading.drain(..) {
                let _ = buffer_transfer::read_release(read.ticket);
            }
            if let Some((handle, _)) = stream.work.take() {
                let _ = background::cancel(handle);
            }
            self.gpu.live.free();
            stream.note.clear();
            return;
        }
        self.send_frame();
        let stream = &mut self.stream;
        if stream.work.is_none() {
            if let Some((frame, read)) = stream.reading.pop_front() {
                match buffer_transfer::read_poll(read.ticket) {
                    Ok(None) => stream.reading.push_front((frame, read)),
                    Ok(Some(bytes)) => {
                        let _ = buffer_transfer::read_release(read.ticket);
                        let asked = |format: Format| frame.forms.iter().any(|(form, _)| *form == format);
                        let (place, tried) = stream.quality;
                        let from = if tried >= BETTER_AFTER { place.saturating_sub(1) } else { place };
                        stream.quality.1 = if tried >= BETTER_AFTER { 0 } else { tried + 1 };
                        let job = thumb::stream_job(read.rows, &bytes.bytes, asked(Format::Jpeg), asked(Format::Rgb8), from);
                        match background::submit(&job) {
                            Ok(handle) => stream.work = Some((handle, frame)),
                            Err(error) => stream.note = error.message,
                        }
                    }
                    Err(error) => {
                        let _ = buffer_transfer::read_release(read.ticket);
                        stream.note = error.message;
                    }
                }
            }
        }
        let Ok(Some(extent)) = context::input_extent(LOOK) else { return };
        let busy = stream.reading.len() >= UNDER_WAY;
        if let Some(frame) = stream.rules.next((extent.width, extent.height), busy, now) {
            match self.gpu.draw(true, frame.size, live::MOST) {
                Ok(read) => stream.reading.push_back((frame, read)),
                Err(why) => stream.note = why,
            }
        }
    }

    /// Sends the frame the worker finished, in each form it was asked for, to
    /// both groups.
    fn send_frame(&mut self) {
        let stream = &mut self.stream;
        let (Some((handle, frame)), Some(served)) = (stream.work.take(), &self.served) else { return };
        let done = match background::poll(handle) {
            Ok(background::JobState::Pending) => {
                stream.work = Some((handle, frame));
                return;
            }
            Ok(background::JobState::Done(bytes)) => thumb::streamed(&bytes),
            Ok(background::JobState::Cancelled) => Err("it was stopped".to_string()),
            Ok(background::JobState::Failed(error)) | Err(error) => Err(error.message),
        };
        let (place, jpeg, rgb) = match done {
            Ok(done) => done,
            Err(why) => {
                stream.note = why;
                return;
            }
        };
        if place != stream.quality.0 {
            stream.quality = (place, 0);
        }
        let mut bytes = 0;
        stream.note.clear();
        for (format, msex) in &frame.forms {
            let Some(made) = (if *format == Format::Jpeg { &jpeg } else { &rgb }) else { continue };
            let picture = Picture { format: *format, width: made.width, height: made.height, bytes: &made.bytes };
            let message = wire::frame(*msex, &self.id, &picture);
            for group in GROUPS {
                match udp::send(served.socket, &udp::Endpoint { address: group.into(), port: PORT }, &message) {
                    Ok(_) => bytes += message.len(),
                    Err(error) => stream.note = error.message,
                }
            }
        }
        stream.rules.went(&frame, bytes);
    }

    fn refresh_interfaces(&mut self, now: u64) {
        if self.interfaces.as_ref().is_none_or(|(at, _)| now.saturating_sub(*at) >= SECOND_NS) {
            self.interfaces = Some((now, network_interfaces::local_interfaces().map_err(|error| error.message)));
        }
    }

    fn listed(&self) -> &[NetworkInterface] {
        self.interfaces.as_ref().and_then(|(_, list)| list.as_deref().ok()).unwrap_or_default()
    }

    /// The address on the network a person picked, or why there is none.
    fn address_of(&self, network: &str) -> Result<String, Stop> {
        if network.is_empty() || network == NO_NETWORK {
            return Err(Stop::new("idle", "no network picked", "Pick the desk's network in Network"));
        }
        if let Some((_, Err(why))) = &self.interfaces {
            return Err(Stop::new("unavailable", "networks unread", format!("This computer's networks can't be read ({why})")));
        }
        let chosen = self.listed().iter().find(|interface| interface.name == network);
        let chosen = chosen
            .ok_or_else(|| Stop::new("unavailable", "network gone", format!("{network} isn't on this computer now; it serves again when it's back")))?;
        if !chosen.up {
            return Err(Stop::new("unavailable", "network down", format!("{network} is down; it serves again when it's up")));
        }
        let address = chosen.ipv4.first().map(|address| address.address.clone());
        address.ok_or_else(|| Stop::new("unavailable", "no address", format!("{network} has no IPv4 address")))
    }

    /// Publishes Network's choices as they change; one that left stays.
    fn publish_networks(&mut self, chosen: &str) {
        if !matches!(self.interfaces, Some((_, Ok(_)))) {
            return;
        }
        let mut entries = vec![(NO_NETWORK.to_string(), "Pick a network".to_string())];
        for interface in self.listed() {
            let Some(address) = interface.ipv4.first() else { continue };
            let label = if interface.loopback { "This computer only" } else { interface.name.as_str() };
            entries.push((interface.name.clone(), format!("{label} ({})", address.address)));
        }
        if !chosen.is_empty() && !entries.iter().any(|(value, _)| value == chosen) {
            entries.push((chosen.to_string(), format!("{chosen} (not on this computer now)")));
        }
        if self.options.as_ref() == Some(&entries) {
            return;
        }
        let wit: Vec<_> = entries
            .iter()
            .map(|(value, label)| parameter_options::OptionEntry { value: value.clone(), label: label.clone() })
            .collect();
        if parameter_options::set_options("network", &wit).is_ok() {
            self.options = Some(entries);
        }
    }

    fn close(&mut self) {
        if let Some(served) = self.served.take() {
            let _ = links::close(served.link);
            let _ = udp::close(served.socket);
        }
        self.desks.clear();
        self.unsaid.clear();
    }

    /// Stands on `address` under `name`, or says why it can't.
    fn stand(&mut self, address: String, name: &str) -> Result<(), Stop> {
        if self.served.as_ref().is_some_and(|served| served.address == address && served.name == name) {
            return Ok(());
        }
        self.close();
        let options = tcp_server::ListenOptions { address: address.clone(), port: 0, peers: DESKS };
        let link = tcp_server::listen_on(&options).map_err(|error| Stop::host(&error.code, error.message))?;
        let options = udp::BindOptions {
            local: udp::Endpoint { address: address.clone(), port: 0 },
            reuse_address: false,
            broadcast: false,
            multicast_interface: address.clone(),
            multicast_ttl: ttl(&address),
            multicast_loopback: true,
        };
        let socket = udp::bind(&options).map_err(|error| {
            let _ = links::close(link);
            Stop::host(&error.code, error.message)
        })?;
        self.served = Some(Served { link, socket, address, name: name.to_string(), said: 0 });
        Ok(())
    }

    /// Serves the desks. Answers where it stands, or why it doesn't.
    fn serve(&mut self, now: u64, on_air: Option<u8>, size: (u16, u16), live: bool) -> Result<String, Stop> {
        let stopped = |message: String| Stop::new("unavailable", "not listening", message);
        let Some(served) = &mut self.served else { return Err(Stop::new("idle", "", "Starting")) };
        let state = links::state(served.link).map_err(|error| stopped(error.message))?;
        let at = tcp_server::listening(served.link).map_err(|error| stopped(error.message))?;
        let (Some(at), LinkPhase::Open) = (at, state.phase) else {
            self.desks.clear();
            return Err(stopped(if state.words.is_empty() { "Starting".into() } else { state.words }));
        };
        if now.saturating_sub(served.said) >= SECOND_NS {
            served.said = now;
            let said = wire::location(at.port, &served.name, "Running");
            self.unsaid.clear();
            for group in GROUPS {
                if let Err(error) = udp::send(served.socket, &udp::Endpoint { address: group.into(), port: PORT }, &said) {
                    self.unsaid = format!("Desks may not find it: {}", error.message);
                }
            }
        }
        let version = |part: &str| part.parse().unwrap_or(0);
        let version = [version(env!("CARGO_PKG_VERSION_MAJOR")), version(env!("CARGO_PKG_VERSION_MINOR")), version(env!("CARGO_PKG_VERSION_PATCH"))];
        let dmx = dmx_source(
            &text("dmx_protocol"),
            params::get_int("dmx_universe").unwrap_or(0),
            params::get_int("dmx_channel").unwrap_or(1),
        );
        let shown = Shown {
            server: Server { id: &self.id, product: PRODUCT, version, dmx: &dmx },
            name: &served.name,
            folder: FOLDER,
            shelf: &self.shelf,
            on_air,
            size,
            live: live && size.0 > 0,
        };
        self.desks.retain(|desk| state.peers.iter().any(|peer| peer.id == desk.id));
        for peer in &state.peers {
            if !self.desks.iter().any(|desk| desk.id == peer.id) {
                self.desks.push(Desk::new(peer.id, peer.address.clone(), now, &shown));
            }
        }
        let mut gone: Vec<u32> = Vec::new();
        loop {
            let batch = links::read(served.link, READ_LIMIT).map_err(|error| stopped(error.message))?;
            if batch.chunks.is_empty() {
                break;
            }
            for chunk in batch.chunks {
                let Some(desk) = self.desks.iter_mut().find(|desk| desk.id == chunk.peer && !gone.contains(&desk.id)) else { continue };
                // Bytes were lost, or it isn't CITP: its messages can't be told apart any more.
                if chunk.gap || desk.hear(&chunk.bytes, &shown).is_err() {
                    gone.push(desk.id);
                }
            }
        }
        for desk in &mut self.desks {
            for ask in desk.take_streams() {
                self.stream.rules.ask(desk.id, &ask, now);
            }
        }
        if now.saturating_sub(self.on_air_said) >= ON_AIR_NS {
            self.on_air_said = now;
            self.desks.iter_mut().for_each(|desk| desk.say_on_air(&shown));
        }
        let (tokens, at_ns) = self.may_send;
        let passed = now.saturating_sub(at_ns) as f64 / SECOND_NS as f64;
        let mut may = (tokens + passed * PICTURES_A_SECOND).min(PICTURES_A_SECOND);
        for desk in &mut self.desks {
            while may >= 1.0 {
                let Some(ask) = desk.next_ask() else { break };
                let Some((_, made)) = self.held.iter().find(|(order, _)| *order == ask.order) else { break };
                let made = made.clone();
                desk.send_picture(made.as_deref());
                may -= 1.0;
                self.sent += u64::from(made.is_some());
            }
            while let Some(bytes) = desk.first_waiting() {
                match links::write(served.link, bytes, desk.id) {
                    Ok(WriteOutcome::Queued | WriteOutcome::TooLong) => desk.sent(),
                    _ => break,
                }
            }
            if desk.reads_nothing() {
                gone.push(desk.id);
            }
        }
        self.may_send = (may, now);
        let silent = Desk::silent_one(&self.desks, usize::from(DESKS), now).filter(|id| !gone.contains(id));
        gone.extend(silent);
        for id in gone {
            let _ = tcp_server::drop_peer(served.link, id);
            self.desks.retain(|desk| desk.id != id);
            self.ended += 1;
        }
        self.unread = self.unread.max(self.desks.iter().map(|desk| desk.cut_short).sum());
        Ok(format!("{}:{}", at.address, at.port))
    }

    fn evaluate(&mut self) {
        let Ok(clock) = ports::clock() else { return };
        let now = clock.monotonic_ns;
        let on = params::get_bool("serve").unwrap_or(false);
        let live = on && params::get_bool("live_picture").unwrap_or(false);
        let network = text("network");
        self.refresh_interfaces(now);
        self.publish_networks(&network);
        let _ = evaluation::report_demand(&if on { vec![LOOK.to_string()] } else { Vec::new() }, &[]);
        if self.id.is_empty() {
            self.id = own_id().unwrap_or_default();
        }
        let (shown, fading) = if on { on_air() } else { (None, false) };
        let mut number = shown;
        let mut notes = Vec::new();
        if std::mem::take(&mut self.forget) {
            let change = self.shelf.forget();
            self.tell(&change);
        }
        match names() {
            Ok(names) => {
                // A Switcher holds its last picture on a number with no
                // look, so a number past the names typed is no look.
                number = number.filter(|number| names.is_empty() || usize::from(*number) < names.len());
                let change = self.shelf.list(&names, number);
                self.tell(&change);
            }
            Err(why) => notes.push(why),
        }
        self.pictures(number.filter(|_| !fading), now);
        let size = match context::input_extent(LOOK) {
            Ok(Some(extent)) if on => (extent.width.min(65_535) as u16, extent.height.min(65_535) as u16),
            _ => (0, 0),
        };
        let name = Some(text("server_name")).filter(|name| !name.is_empty()).unwrap_or_else(|| PRODUCT.into());
        let served = if !on {
            self.close();
            Err(Stop::new("idle", "", "Off: Serve shows the looks to a lighting desk"))
        } else if self.id.is_empty() {
            Err(Stop::new("idle", "", "Starting"))
        } else {
            match self.address_of(&network) {
                Ok(address) => self.stand(address, &name).and_then(|()| self.serve(now, number, size, live)),
                Err(why) => {
                    self.close();
                    Err(why)
                }
            }
        };
        self.stream(live, now);
        self.say(on, served, shown.is_none(), notes);
    }

    /// What a person reads on the card, and the counts.
    fn say(&mut self, on: bool, served: Result<String, Stop>, nothing_shown: bool, mut notes: Vec<String>) {
        let called: Vec<String> = self.desks.iter().map(Desk::called).collect();
        let message = match &served {
            Err(stop) => stop.words.clone(),
            Ok(_) if called.is_empty() => String::from("No desk yet"),
            Ok(_) => called.join(", "),
        };
        if served.is_ok() {
            let (count, pictures) = (self.shelf.count(), self.shelf.pictures());
            if nothing_shown {
                notes.push(String::from("cable a Switcher's Look here"));
            } else {
                notes.push(format!("{pictures} of {count} looks pictured"));
            }
        }
        if on && !self.note.is_empty() {
            notes.push(self.note.clone());
        }
        let watching = self.stream.rules.desks();
        if watching > 0 {
            let desks = if watching == 1 { "1 desk".to_string() } else { format!("{watching} desks") };
            let less = if self.stream.rules.held_back { ", less often than asked: the network has no more room for it" } else { "" };
            notes.push(format!("live picture to {desks}{less}"));
            if !self.stream.note.is_empty() {
                notes.push(format!("the live picture isn't sent: {}", self.stream.note));
            }
        }
        let line = std::iter::once(message).chain(notes).collect::<Vec<_>>().join("; ");
        // The host draws this one as the word's cause; the whole of it is in the message.
        let message = if served.is_ok() && !self.unsaid.is_empty() { format!("{line}; {}", self.unsaid) } else { line.clone() };
        let (word, cause) = match &served {
            Ok(_) if !self.unsaid.is_empty() => ("live", "desks may not find it"),
            Ok(_) => ("live", ""),
            Err(stop) => (stop.word, stop.cause),
        };
        // The host draws a word with its cause on the card, so the card's own line speaks where there is none, and while it serves.
        self.status("card", Status::Text(if word == "live" || cause.is_empty() { line } else { String::new() }));
        self.status("message", Status::Text(message.clone()));
        self.status("state", Status::Text(word.into()));
        self.status("state_detail", Status::Text(message));
        self.status("state_cause", Status::Text(cause.into()));
        self.status("listening", Status::Text(served.unwrap_or_default()));
        self.status("desks", Status::Integer(called.len() as i64));
        self.status("desk_names", Status::Text(called.join(", ")));
        self.status("looks", Status::Integer(self.shelf.count() as i64));
        self.status("pictured", Status::Integer(self.shelf.pictures() as i64));
        self.status("pictures_sent", Status::Integer(self.sent as i64));
        let rules = &self.stream.rules;
        let (watching, sent, left_out, bytes) = (watching as i64, rules.sent as i64, rules.left_out as i64, rules.bytes_a_second as i64);
        self.status("live_desks", Status::Integer(watching));
        self.status("live_frames_sent", Status::Integer(sent));
        self.status("live_frames_left_out", Status::Integer(left_out));
        self.status("live_bytes_a_second", Status::Integer(bytes));
        self.status("desks_let_go", Status::Integer(self.ended as i64));
        self.status("messages_cut_short", Status::Integer(self.unread as i64));
    }
}

struct Component;

impl Guest for Component {
    fn init() {}

    fn process(state: Vec<u8>) -> Vec<u8> {
        NODE.with(|node| {
            let mut node = node.borrow_mut();
            // The first state of an instance, or one the host put in its place.
            if node.shelf.kept() != state {
                node.shelf = Shelf::read(&state);
            }
            node.evaluate();
            node.shelf.kept().to_vec()
        })
    }

    fn on_event(name: String, _payload: Vec<u8>) {
        NODE.with(|node| {
            let mut node = node.borrow_mut();
            match name.as_str() {
                "action:picture" => node.watch.ask(),
                "action:forget_pictures" => node.forget = true,
                _ => {}
            }
        });
    }
}

impl FirstReport for Component {
    /// Off, it reads nothing, so the looks are held as though it were gone.
    fn report(_state: Vec<u8>) {
        let on = params::get_bool("serve").unwrap_or(false);
        let _ = evaluation::report_demand(&if on { vec![LOOK.to_string()] } else { Vec::new() }, &[]);
    }
}

impl BackgroundJob for Component {
    fn run(input: Vec<u8>) -> Result<Vec<u8>, String> {
        thumb::run(&input)
    }
}

bindings::export!(Component with_types_in bindings);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_dmx_source_is_written_as_the_specification_writes_it() {
        assert_eq!(dmx_source("artnet", 0, 1), "ArtNet/0/0/1");
        assert_eq!(dmx_source("artnet", 0x0312, 7), "ArtNet/3/18/7");
        assert_eq!(dmx_source("sacn", 1, 1), "BSRE1.31/1/1");
        assert_eq!(dmx_source("sacn", 0, 1), "BSRE1.31/1/1", "sACN counts from 1");
        assert_eq!(dmx_source("none", 4, 1), "");
    }

    #[test]
    fn on_this_computer_alone_no_multicast_leaves_it() {
        assert_eq!((ttl("127.0.0.1"), ttl("127.0.0.9")), (0, 0));
        assert_eq!((ttl("192.0.2.20"), ttl("10.0.0.4")), (1, 1), "the picked network, and no router's other side");
    }
}
