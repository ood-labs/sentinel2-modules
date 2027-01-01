struct MeshVertex { position: vec3<f32>, normal: vec3<f32>, tangent: vec4<f32>, uv: vec2<f32> }

// `flags`: 1 the file is Z up, 2 its faces are turned over, 4 its normals are made new.
struct Place { scale: f32, flags: u32, count: u32, unused: u32 }

@group(0) @binding(0) var<uniform> place: Place;
@group(0) @binding(1) var<storage, read_write> vertices: array<MeshVertex>;
@group(0) @binding(2) var<storage, read_write> indices: array<u32>;
@group(0) @binding(3) var<storage, read_write> sums: array<atomic<i32>>;

// One dispatch counts at most 65,535 groups to a side.
const ROW = 65535u * 64u;
const UNIT = 32768.0;
