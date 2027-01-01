@group(0) @binding(0) var<uniform> background: vec4<f32>;
@group(0) @binding(1) var drawn: texture_2d<f32>;
@group(0) @binding(2) var image: texture_storage_2d<rgba16float, write>;

// The model is lit in Rec.709, as its file's colors are; a module's picture is
// ACEScg, both in linear light.
const TO_ACESCG = mat3x3<f32>(
    vec3<f32>(0.6130974, 0.0701937, 0.0206156),
    vec3<f32>(0.3395231, 0.9163539, 0.1095698),
    vec3<f32>(0.0473795, 0.0134524, 0.8698151),
);

// The model over the background, or the background alone where `background.w` is 0.
@compute @workgroup_size(8, 8, 1)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    if (any(id.xy >= textureDimensions(image))) { return; }
    let here = vec2<i32>(id.xy);
    let texel = textureLoad(drawn, here, 0) * background.w;
    textureStore(image, vec2<i32>(id.xy), vec4<f32>(TO_ACESCG * texel.rgb + background.rgb * (1.0 - texel.a), 1.0));
}
