// Each triangle the other way about.
@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let at = id.y * ROW + id.x;
    if (at >= place.count) { return; }
    let second = indices[at * 3u + 1u];
    indices[at * 3u + 1u] = indices[at * 3u + 2u];
    indices[at * 3u + 2u] = second;
}
