// macOS dual-tier signed-distance Gaussian elevation shadow (tight contact umbra + wide ambient/key
// bloom) with clean anti-aliased continuous-corner cutout and zero-leak TPDF anti-banding dither.
// No clock, images, radius banks or orientation switches.
//   values[0]: [reach_x, reach_y, body_w, body_h]
//   values[1]: [radius, sigma, drop_y, tier_flag (0 = ambient/key, 1 = contact)]
//   values[2]: [r, g, b, alpha]

fn gaussian_tail(z: f32) -> f32 {
    let a = min(abs(z), 6.0);
    let t = 1.0 / (1.0 + 0.2316419 * a);
    let tail = 0.3989422804
        * exp(-0.5 * a * a)
        * t
        * (0.31938153
            + t * (-0.356563782
                + t * (1.781477937 + t * (-1.821255978 + t * 1.330274429))));
    return select(tail, 1.0 - tail, z < 0.0);
}

fn ign(pos: vec2<f32>) -> f32 {
    return fract(52.9829189 * fract(dot(pos, vec2<f32>(0.06711056, 0.00583715))));
}

// Triangular-PDF (TPDF) dithering in [-1/255, +1/255] eliminates 8-bit shadow alpha banding.
fn tpdf_dither(pos: vec2<f32>) -> f32 {
    return (ign(pos) - ign(pos + vec2<f32>(17.0, 59.0))) / 255.0;
}

@fragment
fn main(@location(0) uv: vec2<f32>) -> @location(0) vec4<f32> {
    let rect = values[0];
    let half = rect.zw * 0.5;
    let p = uv * size - rect.xy - half;
    let radius = min(values[1].x, min(half.x, half.y));
    let edge = continuous_distance(p, half, radius);
    let aa = max(fwidth(edge) * 0.5, 0.5);
    let outside = smoothstep(-aa, aa, edge);
    if outside <= 0.0 {
        return vec4<f32>(0.0);
    }

    let sigma = max(values[1].y, 0.001);
    let drop_y = values[1].z;
    let is_contact = values[1].w > 0.5;

    // Evaluate one shifted SDF per pass and reuse `edge` for the omnidirectional component.
    let d_key = continuous_distance(p - vec2<f32>(0.0, drop_y), half, radius);
    var weight: f32;
    if is_contact {
        // Tight macOS contact shadow: crisp umbra hugging the rounded outline + short downward drop.
        let tight = gaussian_tail(d_key / sigma);
        let umbra = gaussian_tail(edge / max(sigma * 0.55, 0.001));
        weight = 0.65 * tight + 0.35 * umbra;
    } else {
        // Wide macOS elevation shadow: directional key drop blended with soft omnidirectional halo.
        let key_tail = gaussian_tail(d_key / sigma);
        let halo_tail = gaussian_tail(edge / (sigma * 1.15));
        weight = 0.72 * key_tail + 0.28 * halo_tail;
    }

    let raw_alpha = values[2].a * outside * weight;
    // Mask dither outside the visible tail so transparent bounding-box corners remain exact 0.0.
    let dither_offset = select(0.0, tpdf_dither(uv * size), raw_alpha > 0.001);
    let alpha = clamp(raw_alpha + dither_offset, 0.0, 1.0);
    return vec4<f32>(values[2].rgb, alpha);
}
