// Dual-layer signed-distance Gaussian edge shadow (contact + ambient bloom) with anti-banding dither.
// No clock, images, radius banks or orientation switches.
fn gaussian_tail(z: f32) -> f32 {
    let a = abs(z);
    let t = 1.0 / (1.0 + 0.2316419 * a);
    let tail = 0.3989422804 * exp(-0.5 * a * a) * t * (0.31938153 + t * (-0.356563782 + t * (1.781477937 + t * (-1.821255978 + t * 1.330274429))));
    return select(tail, 1.0 - tail, z < 0.0);
}

fn dither(pos: vec2<f32>) -> f32 {
    let f = fract(52.9829189 * fract(dot(pos, vec2<f32>(0.06711056, 0.00583715))));
    return (f - 0.5) / 255.0;
}

@fragment
fn main(@location(0) uv: vec2<f32>) -> @location(0) vec4<f32> {
    let rect = values[0];
    let half = rect.zw * 0.5;
    let p = uv * size - rect.xy - half;
    let radius = values[1].x;
    let edge = continuous_distance(p, half, radius);
    let aa = max(fwidth(edge) * 0.5, 0.5);
    let outside = 1.0 - smoothstep(aa, -aa, edge);
    if outside <= 0.0 {
        return vec4<f32>(0.0);
    }

    let sigma = max(values[1].y, 0.001);
    let drop_y = values[1].z;

    // Tight contact shadow grounds the surface edge; wider ambient tail gives floating depth.
    let d_contact = continuous_distance(p - vec2<f32>(0.0, drop_y * 0.35), half, radius);
    let d_ambient = continuous_distance(p - vec2<f32>(0.0, drop_y), half, radius);
    let contact = gaussian_tail(d_contact / max(sigma * 0.38, 0.001));
    let ambient = gaussian_tail(d_ambient / sigma);

    let raw_alpha = values[2].a * outside * (0.38 * contact + 0.62 * ambient);
    let alpha = clamp(raw_alpha + dither(uv * size), 0.0, 1.0);
    return vec4<f32>(values[2].rgb, alpha);
}
