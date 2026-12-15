@group(0) @binding(0) var source: texture_2d<f32>;
struct Settings {
    params: vec4<f32>,
    // Left, top, right, bottom in device pixels. All zero for a plain composite.
    clip: vec4<f32>,
}
@group(0) @binding(1) var<uniform> settings: Settings;

@vertex
fn vertex(@builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {
    // corners at (-1, -1), (3, -1) and (-1, 3) make a triangle that covers the whole screen
    let x = f32((index << 1u) & 2u) * 2.0 - 1.0;
    let y = f32(index & 2u) * 2.0 - 1.0;

    return vec4<f32>(x, y, 0.0, 1.0);
}

// params x is the opacity, y is 1 when the source still needs its colors premultiplied
@fragment
fn composite(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    var color = textureLoad(source, vec2<i32>(position.xy), 0);

    if settings.params.y == 1.0 {
        color = vec4<f32>(color.rgb * color.a, color.a);
    }

    let clip = settings.clip;
    if clip.z > 0.0 {
        let pixel = floor(position.xy);
        let overlap = min(pixel + vec2<f32>(1.0), clip.zw) - max(pixel, clip.xy);
        color *= max(overlap.x, 0.0) * max(overlap.y, 0.0);
    }
    return color * settings.params.x;
}
