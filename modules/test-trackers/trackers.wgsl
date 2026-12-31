#include "walk.wgsl"

// The record every tracking node reads. `fields` says what a row carries:
// bit 0 position, 1 speed, 2 orientation, 3 validity, 4 acceleration,
// 5 target, 6 time, and bit 31 that a tracker is here at all. A row whose
// `fields` is 0 is empty. Metres: x to the right, y up, z in depth.
struct TrackerRecord {
    id: u32,
    fields: u32,
    validity: f32,
    age: f32,
    position: vec3f,
    time_low: u32,
    speed: vec3f,
    time_high: u32,
    orientation: vec3f,
    acceleration: vec3f,
    target_position: vec3f,
    reserved: u32,
    name: array<u32, 8>,
}

@compute @workgroup_size(64, 1, 1)
fn main(@builtin(global_invocation_id) gid: vec3u) {
    let row = gid.x;
    if (row >= arrayLength(&trackers)) { return; }
    var one: TrackerRecord;
    if (row < u32(max(params.count, 0))) {
        // Each walks a figure of eight, the golden angle behind the last: no two
        // of the eight walk in each other's place.
        let at = walk[0].turn + f32(row) * 2.3999632;
        let rate = params.speed * 0.55;
        one.id = row + 1u;
        one.fields = 0x8000000fu;
        one.validity = 1.0;
        one.position = vec3f(0.5 * params.width * sin(at), params.height, 0.5 * params.depth * sin(2.0 * at));
        one.speed = vec3f(0.5 * params.width * cos(at) * rate, 0.0, params.depth * cos(2.0 * at) * rate);
        // An axis whose length is the turn: they face where they go.
        one.orientation = vec3f(0.0, atan2(one.speed.x, one.speed.z), 0.0);
        // "Walker 1" and up, four letters a word.
        one.name[0] = 0x6b6c6157u;
        one.name[1] = 0x00207265u + ((0x31u + row) << 24u);
    }
    trackers[row] = one;
}
