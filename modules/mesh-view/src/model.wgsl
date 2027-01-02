struct MeshVertex { position: vec3<f32>, normal: vec3<f32>, tangent: vec4<f32>, uv: vec2<f32> }
struct MeshMaterial {
    base_color: vec4<f32>, emissive: vec3<f32>, metallic: f32,
    roughness: f32, normal_scale: f32, occlusion: f32, alpha_cutoff: f32,
    alpha: u32, two_sided: u32, base_color_picture: i32, metal_rough_picture: i32,
    normal_picture: i32, occlusion_picture: i32, emissive_picture: i32, unused: u32,
}
struct Extent { middle: vec3<f32>, reach: f32 }

// `eye.w` is 1 where the camera counts in the model's own size. `right.w` and `up.w` are how far the picture moves left
// and up for where within a pixel it is looked at, of 2 across.
struct Look {
    right: vec4<f32>, up: vec4<f32>, forward: vec4<f32>, eye: vec4<f32>,
    // The height a meter ahead shows, half; the picture's width by its height; the near and far planes.
    lens: vec4<f32>,
    // The lamp, its turn from the camera in radians, the room's light, and the samples in a pixel.
    light: vec4<f32>,
    // This draw's first run and its runs, a bit for each picture it has, the sixth for the vertices' own colors, and from
    // the ninth on for each picture that reads as linear light, and 1 where it's drawn from the index buffer.
    draw: vec4<u32>,
    // How each picture lies: its scale and its offset, and its turn.
    places: array<vec4<f32>, 5>,
    turns: array<vec4<f32>, 5>,
}

// Where a run of this draw's vertices begins, where its indices do, and its material.
struct Run { first: u32, index: u32, material: u32, unused: u32 }

@group(0) @binding(0) var<uniform> look: Look;
@group(0) @binding(1) var<storage, read> vertices: array<MeshVertex>;
@group(0) @binding(2) var<storage, read> indices: array<u32>;
@group(0) @binding(3) var<storage, read> runs: array<Run>;
@group(0) @binding(4) var<storage, read> materials: array<MeshMaterial>;
@group(0) @binding(5) var<storage, read> extent: Extent;
@group(0) @binding(6) var wrap: sampler;
@group(0) @binding(7) var base_picture: texture_2d<f32>;
@group(0) @binding(8) var metal_rough_picture: texture_2d<f32>;
@group(0) @binding(9) var normal_picture: texture_2d<f32>;
@group(0) @binding(10) var occlusion_picture: texture_2d<f32>;
@group(0) @binding(11) var emissive_picture: texture_2d<f32>;
@group(0) @binding(12) var<storage, read> colors: array<vec4<f32>>;

struct Point {
    @builtin(position) at: vec4<f32>,
    @location(0) place: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) tangent: vec4<f32>,
    @location(3) uv: vec2<f32>,
    @location(4) @interpolate(flat) material: u32,
    @location(5) color: vec4<f32>,
}

@vertex
fn vs_main(@builtin(vertex_index) i: u32) -> Point {
    // Drawn from the index buffer, its one run. Else the last run that begins at or before this vertex.
    var low = look.draw.x;
    var high = look.draw.x + look.draw.y;
    while (low + 1u < high) {
        let middle = (low + high) / 2u;
        if (runs[middle].first <= i) { low = middle; } else { high = middle; }
    }
    let run = runs[low];
    var at = i;
    if (look.draw.w == 0u) { at = indices[run.index + i - run.first]; }
    let vertex = vertices[at];
    var place = vertex.position;
    if (look.eye.w > 0.0) { place = (place - extent.middle) / extent.reach; }
    let seen = place - look.eye.xyz;
    let ahead = dot(look.forward.xyz, seen);
    let near = look.lens.z;
    let far = look.lens.w;
    var out: Point;
    out.at = vec4<f32>(dot(look.right.xyz, seen) / (look.lens.x * look.lens.y) - look.right.w * ahead,
                       dot(look.up.xyz, seen) / look.lens.x + look.up.w * ahead,
                       far * (ahead - near) / (far - near), ahead);
    out.place = place;
    out.normal = vertex.normal;
    out.tangent = vertex.tangent;
    out.uv = vertex.uv;
    out.material = run.material;
    out.color = vec4<f32>(1.0);
    if (has(5u)) { out.color = colors[at]; }
    return out;
}

const PI = 3.14159265;

// One light's part of a surface: Lambert, and GGX with Smith's shadowing.
fn lit(n: vec3<f32>, v: vec3<f32>, l: vec3<f32>, color: vec3<f32>, metallic: f32, rough: f32) -> vec3<f32> {
    let nl = max(dot(n, l), 0.0);
    let nv = max(dot(n, v), 1e-4);
    let h = normalize(l + v);
    let nh = max(dot(n, h), 0.0);
    let a = max(rough * rough, 0.002);
    let d = nh * nh * (a * a - 1.0) + 1.0;
    let k = (rough + 1.0) * (rough + 1.0) / 8.0;
    let f0 = mix(vec3<f32>(0.04), color, metallic);
    let f = f0 + (1.0 - f0) * pow(1.0 - max(dot(h, v), 0.0), 5.0);
    let shine = a * a / (PI * d * d) / (4.0 * (nl * (1.0 - k) + k) * (nv * (1.0 - k) + k));
    return (color * (1.0 - metallic) * (1.0 - f) / PI + f * shine) * nl * PI;
}

fn has(picture: u32) -> bool { return (look.draw.z & (1u << picture)) != 0u; }

fn placed(uv: vec2<f32>, picture: u32) -> vec2<f32> {
    let turn = look.turns[picture].x;
    let scaled = uv * look.places[picture].xy;
    return vec2<f32>(cos(turn) * scaled.x + sin(turn) * scaled.y, cos(turn) * scaled.y - sin(turn) * scaled.x)
        + look.places[picture].zw;
}

fn light(color: vec3<f32>, picture: u32) -> vec3<f32> {
    if ((look.draw.z & (256u << picture)) != 0u) { return color; }
    return select(pow((color + 0.055) / 1.055, vec3<f32>(2.4)), color / 12.92, color <= vec3<f32>(0.04045));
}

struct Seen { @location(0) color: vec4<f32>, @builtin(sample_mask) covered: u32 }

@fragment
fn fs_main(point: Point, @builtin(front_facing) front: bool) -> Seen {
    // The pictures are read before anything is thrown away or skipped, so each reads its neighbours alike.
    let base = textureSample(base_picture, wrap, placed(point.uv, 0u));
    let metal_rough = textureSample(metal_rough_picture, wrap, placed(point.uv, 1u));
    let bump = textureSample(normal_picture, wrap, placed(point.uv, 2u)).xyz * 2.0 - 1.0;
    let shade = textureSample(occlusion_picture, wrap, placed(point.uv, 3u)).r;
    let glow = textureSample(emissive_picture, wrap, placed(point.uv, 4u)).rgb;
    let along = dpdx(point.place);
    let down = dpdy(point.place);
    let uv = placed(point.uv, 2u);
    let uv_along = dpdx(uv);
    let uv_down = dpdy(uv);
    let cut = fwidth(base.a);

    let held = materials[min(point.material, arrayLength(&materials) - 1u)];
    var color = held.base_color * point.color;
    if (has(0u)) { color *= vec4<f32>(light(base.rgb, 0u), base.a); }
    // An edge cut out by a picture covers as many of the pixel's samples as the cut leaves of it.
    var covered = 15u;
    if (held.alpha == 1u) {
        let left = clamp((color.a - held.alpha_cutoff) / max(cut, 1e-4) + 0.5, 0.0, 1.0);
        covered = (1u << u32(round(left * look.light.w))) - 1u;
        if (covered == 0u) { discard; }
    }
    var metallic = held.metallic;
    var rough = held.roughness;
    if (has(1u)) {
        metallic *= metal_rough.b;
        rough *= metal_rough.g;
    }
    metallic = clamp(metallic, 0.0, 1.0);
    rough = clamp(rough, 0.045, 1.0);
    var open = 1.0;
    if (has(3u)) { open = 1.0 + held.occlusion * (shade - 1.0); }
    var emissive = held.emissive;
    if (has(4u)) { emissive *= light(glow, 4u); }

    let v = normalize(look.eye.xyz - point.place);
    var n = normalize(point.normal);
    if (has(2u)) {
        var t = point.tangent.xyz;
        var side = point.tangent.w;
        if (dot(t, t) < 1e-8) {
            // Buffers without tangents: the way the picture runs across the surface, its green up it.
            let turned = sign(uv_along.x * uv_down.y - uv_along.y * uv_down.x);
            t = (along * uv_down.y - down * uv_along.y) * turned;
            side = select(-1.0, 1.0, dot(cross(n, t), along * uv_down.x - down * uv_along.x) * turned > 0.0);
        }
        t = t - n * dot(n, t);
        if (dot(t, t) > 1e-20) {
            t = normalize(t);
            let b = cross(n, t) * side;
            n = normalize(t * bump.x * held.normal_scale + b * bump.y * held.normal_scale + n * bump.z);
        }
    }
    // A face seen from behind is lit as it is seen.
    if (dot(n, v) < 0.0 && !front) { n = -n; }

    let turn = look.light.y;
    let key = normalize(look.right.xyz * sin(turn) + look.up.xyz * 0.7 - look.forward.xyz * cos(turn));
    var shine = lit(n, v, key, color.rgb, metallic, rough) * look.light.x;
    // A plain room round it: light above, dark below, and a metal shows it.
    let sky = mix(vec3<f32>(0.25, 0.24, 0.23), vec3<f32>(1.0, 1.02, 1.06), n.y * 0.5 + 0.5);
    let r = reflect(-v, n);
    let room = mix(vec3<f32>(0.3), vec3<f32>(1.1), smoothstep(-0.3 - rough, 0.3 + rough, r.y));
    let f0 = mix(vec3<f32>(0.04), color.rgb, metallic);
    let edge = f0 + (max(vec3<f32>(1.0 - rough), f0) - f0) * pow(1.0 - max(dot(n, v), 0.0), 5.0);
    shine += (color.rgb * (1.0 - metallic) * sky + edge * room) * look.light.z * open;
    let alpha = select(1.0, color.a, held.alpha == 2u);
    return Seen(vec4<f32>((shine + emissive) * alpha, alpha), covered);
}
