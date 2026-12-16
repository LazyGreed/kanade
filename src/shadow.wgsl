// Single-pass combined ambient + contact signed-distance Gaussian elevation shadow with clean
// anti-aliased continuous-corner cutout and fast single-IGN anti-banding dither.
// No clock, images, radius banks or orientation switches.
//   values[0]: [reach_x, reach_y, body_w, body_h]
//   values[1]: [radius, ambient_sigma, ambient_drop_y, contact_sigma]
//   values[2]: [ambient_r, ambient_g, ambient_b, ambient_alpha]
//   values[3]: [contact_r, contact_g, contact_b, contact_alpha]
//   values[4].x: contact drop as a fraction of the ambient drop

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

    let ambient_sigma = max(values[1].y, 0.001);
    let drop_y = values[1].z;
    let contact_sigma = max(values[1].w, 0.001);

    let d_key = continuous_distance(p - vec2<f32>(0.0, drop_y), half, radius);
    let a_amb = values[2].a * outside * gaussian_tail(d_key / ambient_sigma);
    // Interpolate the two existing distances to lower the contact without a third SDF.
    let contact = mix(edge, d_key, values[4].x);
    let a_con = values[3].a * outside * gaussian_tail(contact / contact_sigma);

    // Porter-Duff source-over composite of contact shadow over ambient shadow in one pass.
    let raw_alpha = a_con + a_amb * (1.0 - a_con);
    let rgb = mix(values[2].rgb, values[3].rgb, a_con / max(raw_alpha, 1e-5));

    // Mask dither outside the visible tail so transparent bounding-box corners remain exact 0.0.
    let dither = select(0.0, (ign(uv * size) - 0.5) / 255.0, raw_alpha > 0.001);
    let alpha = clamp(raw_alpha + dither, 0.0, 1.0);
    return vec4<f32>(rgb, alpha);
}
