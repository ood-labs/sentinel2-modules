struct MeshGroup { index_start: u32, index_count: u32, material: u32, bounds_min: vec3<f32>, bounds_max: vec3<f32> }
// The middle of the whole model, and what is one unit of the view: half its longest side, or more where a corner would leave
// the picture as it turns.
struct Extent { middle: vec3<f32>, reach: f32 }

// The sphere the camera's start sees whole, with a margin: 3 away, 45 degrees up and down.
const SEEN = 1.08;

@group(0) @binding(0) var<storage, read> groups: array<MeshGroup>;
@group(0) @binding(1) var<storage, read_write> extent: Extent;

// One meter about the origin with no model.
@compute @workgroup_size(1)
fn main() {
    var low = vec3<f32>(1e30);
    var high = vec3<f32>(-1e30);
    for (var i = 0u; i < arrayLength(&groups); i++) {
        if (groups[i].index_count == 0u) { continue; }
        low = min(low, groups[i].bounds_min);
        high = max(high, groups[i].bounds_max);
    }
    if (low.x > high.x) {
        extent = Extent(vec3<f32>(0.0), 1.0);
        return;
    }
    let size = (high - low) * 0.5;
    extent = Extent((low + high) * 0.5, max(max(size.x, size.y), max(size.z, max(length(size) / SEEN, 1e-6))));
}
