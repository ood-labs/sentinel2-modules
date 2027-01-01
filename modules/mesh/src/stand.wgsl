fn turned(v: vec3<f32>) -> vec3<f32> {
    if ((place.flags & 1u) == 0u) { return v; }
    return vec3<f32>(v.x, -v.z, v.y);
}

// Each vertex where the node puts it.
@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let at = id.y * ROW + id.x;
    if (at >= place.count) { return; }
    var vertex = vertices[at];
    if ((place.flags & 4u) != 0u) {
        let sum = vec3<f32>(f32(atomicLoad(&sums[at * 3u])), f32(atomicLoad(&sums[at * 3u + 1u])), f32(atomicLoad(&sums[at * 3u + 2u])));
        if (dot(sum, sum) > 0.0) { vertex.normal = normalize(sum); }
    }
    vertex.position = turned(vertex.position) * place.scale;
    vertex.normal = turned(vertex.normal);
    vertex.tangent = vec4<f32>(turned(vertex.tangent.xyz), vertex.tangent.w);
    if ((place.flags & 2u) != 0u) {
        // The third axis stays where the picture puts it.
        vertex.normal = -vertex.normal;
        vertex.tangent.w = -vertex.tangent.w;
    }
    vertices[at] = vertex;
}
