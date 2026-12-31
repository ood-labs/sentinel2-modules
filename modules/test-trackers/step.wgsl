#include "walk.wgsl"

@compute @workgroup_size(1, 1, 1)
fn main() {
    // About eleven seconds a round at Speed 1.
    walk[0].turn = (walk[0].turn + ctx.delta * params.speed * 0.55) % 6.28318531;
}
