// Kanade's pane, under a body's content (src/pane/): clean single-rim frosted
// glass with overhead sheen, subtle outer separation, and fast single-IGN anti-banding dither.
// The runtime gives uv (0 to 1 across the body), size in logical pixels and `values` (16 vec4s):
//   values[0]: radius, translucent glass flag (1 when blurred), blur inset, united flag (1 when joined)
//   values[1], [2] and [3].xy, when values[0].w is 1, a body united with a second one, as the Island
//   with the Dock, the whole rect being the two's bounds: the body's rect, the second
//   rect, then the second's radius and the fillet radius
//   values[3].z: standalone Dock tray clip coverage, independent of the join
//   values[3].w: wallpaper edge balance, positive for light, negative for shade
//   values[4]: the fill, plain rgba, reached ~72% of the way down
//   values[5]: the fill at the top, lifted in OKLCH lightness for overhead sheen
//   values[6]: the top specular lip, rgba softly blended along the upper 1 px rim
//   values[7]: the single 1 px luminous inner bevel rim around the outline
//   values[8]: subtle outer dark separation (attenuated in src/pane/mod.rs), outermost half-pixel
//   values[9]: opaque glass color at the blur cutoff
//   values[10]: gradient endpoint
//   values[11]: projection per logical pixel (xy), grain amplitude, effects enabled
// Every pane takes this path, one rounded rect or two united, so a standalone body has the same
// outline, light and bevel as a merged one. It never reads the clock, and it reads nothing behind
// it, so a body at rest draws no frames of its own.

// Shared with shell clips, blur spans, Satellite joins and shadows.
fn rounded(p: vec2<f32>, half: vec2<f32>, r: f32) -> f32 {
    return continuous_distance(p, half, r);
}

// the exact circular fillet of two distances: where both contours are within `blend`, their edges
// meet in an arc of radius `blend`, tangent to both, its deepest point (sqrt(2) - 1) * blend from
// their crossing; beyond that arc's band the nearer one alone
fn united(a: f32, b: f32, blend: f32) -> f32 {
    if abs(a - b) >= blend {
        return min(a, b);
    }

    return max(blend, min(a, b)) - length(max(vec2<f32>(blend) - vec2<f32>(a, b), vec2<f32>(0.0)));
}

// signed distance to the body's outline at `p`, from the center of the rect holding it
fn outline(p: vec2<f32>, half: vec2<f32>, radius: f32) -> f32 {
    if values[0].w < 0.5 {
        return rounded(p, half, radius);
    }

    let first = values[1];
    let second = values[2];
    let a = rounded(p - (first.xy + first.zw * 0.5 - half), first.zw * 0.5, radius);
    let b = rounded(p - (second.xy + second.zw * 0.5 - half), second.zw * 0.5, values[3].x);

    return united(a, b, values[3].y);
}

// deterministic interleaved gradient noise (no clock, zero idle frames)
fn ign(pos: vec2<f32>) -> f32 {
    return fract(52.9829189 * fract(dot(pos, vec2<f32>(0.06711056, 0.00583715))));
}

@fragment
fn main(@location(0) uv: vec2<f32>) -> @location(0) vec4<f32> {
    let min_dim = min(size.x, size.y);
    let radius = min(values[0].x, min_dim * 0.5);
    let half = size * 0.5;
    let p = uv * size - half;
    let d = outline(p, half, radius);
    let glass = values[0].y > 0.5;
    let gradient = vec2<f32>(dpdx(d), dpdy(d));
    let width = select(abs(gradient.x) + abs(gradient.y), length(gradient), glass);
    let aa = max(width * 0.5, 0.5);
    let inside = smoothstep(-aa, aa, -d);
    if inside <= 0.0 {
        return vec4<f32>(0.0);
    }

    // Match the tray's former clip without attenuating the rim twice.
    var coverage = inside;
    if values[3].z > 0.5 {
        coverage *= clamp(0.5 - d / max(length(gradient), 1e-6), 0.0, 1.0);
    }

    let base_fill = values[4];
    let effects = values[11];
    var fill = base_fill.rgb;
    if effects.w > 0.0 {
        let t = clamp(0.5 + dot(p, effects.xy), 0.0, 1.0);
        fill = mix(fill, values[10].rgb, t);
        if effects.z > 0.0 {
            let grain = (ign(floor(uv * size)) - 0.5) * effects.z;
            fill = clamp(fill + vec3<f32>(grain), vec3<f32>(0.0), vec3<f32>(1.0));
        }
    }
    // Flat finishes skip lighting and dither. Only Paper draws a one-pixel rule.
    if values[6].a == 0.0 && !glass {
        let rule = values[7];
        let band = smoothstep(-aa, aa, d + 1.0);
        return vec4<f32>(mix(fill, rule.rgb, rule.a * band), base_fill.a * coverage);
    }
    var color = fill;
    if effects.w == 0.0 {
        color = mix(values[5].rgb, fill, smoothstep(0.0, 0.72, uv.y));
    }

    // Subtle overhead sheen near the top edge on translucent glass; opaque finishes stay calm.
    if effects.w == 0.0 && (glass || base_fill.a < 0.95) {
        let sheen = (1.0 - smoothstep(0.0, 0.35, uv.y)) * 0.04;
        color = mix(color, vec3<f32>(1.0), sheen);
    }

    // Single 1 px luminous inner rim + subtle top-edge highlight, reusing `aa` with no extra SDF.
    let rim_band = inside * smoothstep(-aa, aa, d + 1.0);
    let top_edge = 1.0 - smoothstep(0.0, min(radius + 2.0, size.y * 0.35), uv.y * size.y);
    let rim = values[7];
    let edge = values[6];
    color = mix(color, rim.rgb, rim.a * rim_band * (0.45 + 0.55 * top_edge));
    color = mix(color, edge.rgb, edge.a * 0.45 * rim_band * top_edge);

    // Whisper-subtle outer dark separation along the outermost half-pixel without boosting opacity.
    let outer = values[8];
    let outer_hair = inside * smoothstep(-aa, aa, d + 0.5);
    color = mix(color, outer.rgb, outer.a * outer_hair);

    var alpha = base_fill.a;
    if glass {
        // Cover the compositor's stepped blur boundary, then fade inward in premultiplied space.
        let inset = values[0].z;
        let seal = 1.0 - smoothstep(inset, inset + 1.0, -d);
        alpha = mix(base_fill.a, 1.0, seal);
        let cutoff = values[9].rgb + (fill - base_fill.rgb);
        color = mix(color, cutoff, seal / max(alpha, 1e-6));
        if effects.w == 0.0 {
            // Shade the lower bevel across the seal without drawing another rim.
            let lower = smoothstep(0.65, 1.0, uv.y) * (1.0 - smoothstep(0.0, 6.0, -d));
            color = mix(color, outer.rgb, outer.a * lower);
        }
    }

    // Keep the correction visible across the opaque blur seal, inside the same rim.
    let balance = values[3].w;
    let light = select(outer.rgb, edge.rgb, balance > 0.0);
    let weight = select(1.0 - top_edge, top_edge, balance > 0.0);
    color = mix(color, light, 0.08 * abs(balance) * rim_band * (0.4 + 0.6 * weight));

    let dither = (ign(uv * size) - 0.5) / 255.0;
    color = clamp(color + vec3<f32>(dither), vec3<f32>(0.0), vec3<f32>(1.0));

    return vec4<f32>(color, alpha * coverage);
}
