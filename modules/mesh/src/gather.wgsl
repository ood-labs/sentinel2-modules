fn corner(a: vec3<f32>, b: vec3<f32>, c: vec3<f32>) -> f32 {
    let u = b - a;
    let v = c - a;
    let long = length(u) * length(v);
    if (long < 1e-30) { return 0.0; }
    return acos(clamp(dot(u, v) / long, -1.0, 1.0));
}

// Each triangle's direction onto its three corners, by their angles.
@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let at = id.y * ROW + id.x;
    if (at >= place.count) { return; }
    var named = vec3<u32>(indices[at * 3u], indices[at * 3u + 1u], indices[at * 3u + 2u]);
    var points = array<vec3<f32>, 3>(vertices[named.x].position, vertices[named.y].position, vertices[named.z].position);
    let across = cross(points[1] - points[0], points[2] - points[0]);
    let long = length(across);
    if (long < 1e-30) { return; }
    for (var i = 0u; i < 3u; i++) {
        var share = across / long * corner(points[i], points[(i + 1u) % 3u], points[(i + 2u) % 3u]) * UNIT;
        for (var lane = 0u; lane < 3u; lane++) {
            atomicAdd(&sums[named[i] * 3u + lane], i32(round(share[lane])));
        }
    }
}
