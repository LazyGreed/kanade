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
//   values[12]: accent-reflecting raised tint (rgb), cutoff blend amount used by the host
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

    // Bend only the material coordinates inward. Coverage, grain and the blur
    // seal stay anchored to the original outline, including concave joins.
    let balance = values[3].w;
    var normal = vec2<f32>(0.0);
    var depth = 0.0;
    var sample_p = p;
    if glass {
        normal = gradient / max(width, 1e-6);
        let reach = clamp(min_dim * 0.14, 2.0, 6.0);
        depth = 1.0 - smoothstep(0.5, reach, -d);
        let bend = reach * (0.55 + 0.25 * abs(balance)) * depth * depth;
        sample_p = clamp(p - normal * bend, -half, half);
    }

    let base_fill = values[4];
    let effects = values[11];
    var fill = base_fill.rgb;
    if effects.w > 0.0 {
        let t = clamp(0.5 + dot(sample_p, effects.xy), 0.0, 1.0);
        fill = mix(fill, values[10].rgb, t);
        if effects.z > 0.0 {
            let grain = (ign(floor(uv * size)) - 0.5) * effects.z;
            fill = clamp(fill + vec3<f32>(grain), vec3<f32>(0.0), vec3<f32>(1.0));
        }
    }
    // Flat finishes and unavailable blur keep just the outline rule.
    if !glass {
        let rule = values[7];
        let band = smoothstep(-aa, aa, d + 1.0);
        return vec4<f32>(mix(fill, rule.rgb, rule.a * band), base_fill.a * coverage);
    }
    var color = fill;
    if effects.w == 0.0 {
        color = mix(values[5].rgb, fill, smoothstep(0.0, 0.72, 0.5 + sample_p.y / max(size.y, 1e-6)));
    }

    // Cover the compositor's stepped blur boundary before lighting the bevel.
    let inset = values[0].z;
    let seal = 1.0 - smoothstep(inset, inset + 1.0, -d);
    let alpha = mix(base_fill.a, 1.0, seal);
    let cutoff = saturate(values[9].rgb + (fill - base_fill.rgb));
    color = mix(color, cutoff, seal / max(alpha, 1e-6));

    // The outline gradient also follows the concave fillet of a joined pane.
    let light = normalize(vec2<f32>(-0.45 + 0.32 * balance, -0.89));
    let facing = dot(normal, light);
    let lit = max(facing, 0.0);
    let shade = max(-facing, 0.0);
    let rim_band = inside * smoothstep(-aa, aa, d + 1.0);
    let rim = values[7];
    let edge = values[6];
    let outer = values[8];

    // The far side concentrates the displaced tint just behind the rim.
    let tint = saturate(values[12].rgb + (fill - base_fill.rgb));
    color = mix(color, tint, depth * (1.0 - rim_band) * (0.22 + 0.4 * shade + 0.14 * abs(balance)));
    color = mix(color, outer.rgb, depth * shade * (outer.a + 0.08 * max(-balance, 0.0)));
    color = mix(color, rim.rgb, rim_band * rim.a * (0.22 + 0.38 * lit));
    // A narrow reflection rides on a wider shoulder around curved corners.
    let shoulder = lit * lit;
    let glint = shoulder * shoulder * shoulder * shoulder;
    let specular = 0.18 * shoulder + glint * (0.25 + 0.20 * max(balance, 0.0));
    color = mix(color, edge.rgb, edge.a * rim_band * specular);
    color = mix(color, outer.rgb, outer.a * inside * smoothstep(-aa, aa, d + 0.5));

    let dither = (ign(uv * size) - 0.5) / 255.0;
    color = clamp(color + vec3<f32>(dither), vec3<f32>(0.0), vec3<f32>(1.0));

    return vec4<f32>(color, alpha * coverage);
}
