// Kanade's pane, under a body's content (src/pane/, ADR 0050, ADR 0156): macOS-grade frosted
// vibrancy, directional overhead specular bevel, crisp outer contrast hairline, and TPDF anti-banding.
// The runtime gives uv (0 to 1 across the body), size in logical pixels and `values` (16 vec4s):
//   values[0]: radius, translucent glass flag (1 when blurred), reserved, united flag (1 when joined)
//   values[1] to [3], only when values[0].w is 1, a body united with a second one, as the Island
//   with the Dock (ADR 0031), the whole rect being the two's bounds: the body's rect, the second
//   rect, then the second's radius and the fillet radius
//   values[4]: the fill, plain rgba, reached ~72% of the way down
//   values[5]: the fill at the top, lifted in OKLCH lightness for overhead sheen
//   values[6]: the top specular lip, rgba laid over the inner bevel along the top of the outline
//   values[7]: the inner bevel rim, rgba laid over the 1 px inside the outer hairline
//   values[8]: the outer hairline border, rgba laid over the outermost 1 px for legibility on any backdrop
// Every pane takes this path, one rounded rect or two united, so a standalone body has the same
// outline, light and bevel as a merged one. It never reads the clock, and it reads nothing behind
// it (ADR 0121), so a body at rest draws no frames of its own.

// Pre-normalized overhead key light (slight top-left bias, matching macOS top-down specular bevels).
const LIGHT_DIR: vec2<f32> = vec2<f32>(-0.24253563, -0.9701425);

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

// DPI-aware subpixel coverage from a signed distance
fn cover(d: f32) -> f32 {
    let aa = max(fwidth(d) * 0.5, 0.5);
    return smoothstep(aa, -aa, d);
}

// deterministic interleaved gradient noise (no clock, zero idle frames)
fn ign(pos: vec2<f32>) -> f32 {
    return fract(52.9829189 * fract(dot(pos, vec2<f32>(0.06711056, 0.00583715))));
}

// Triangular-PDF (TPDF) dithering in [-1/255, +1/255] eliminates 8-bit gradient banding.
fn tpdf_dither(pos: vec2<f32>) -> f32 {
    return (ign(pos) - ign(pos + vec2<f32>(17.0, 59.0))) / 255.0;
}

@fragment
fn main(@location(0) uv: vec2<f32>) -> @location(0) vec4<f32> {
    let min_dim = min(size.x, size.y);
    let radius = min(values[0].x, min_dim * 0.5);
    let half = size * 0.5;
    let p = uv * size - half;
    let d = outline(p, half, radius);
    let inside = cover(d);

    // Outward normal from the distance field (zero backdrop read, NaN-safe at rest).
    let gradient = vec2<f32>(dpdx(d), dpdy(d));
    let normal = gradient * inverseSqrt(max(dot(gradient, gradient), 1e-10));
    let ndl = dot(normal, LIGHT_DIR);
    let lit = max(ndl, 0.0);

    // Machined-glass specular highlight + subtle opposite-side ambient bounce.
    let spec = lit * lit * lit;
    let bounce = max(-ndl, 0.0) * 0.18;

    var base_fill = values[4];
    var top_rgb = values[5].rgb;
    let is_glass = values[0].y > 0.5 || base_fill.a < 0.95;

    // Gentle vibrancy saturation balance on translucent glass so tinted surfaces stay luminous over blur.
    if is_glass {
        let luma_base = dot(base_fill.rgb, vec3<f32>(0.2126, 0.7152, 0.0722));
        let luma_top = dot(top_rgb, vec3<f32>(0.2126, 0.7152, 0.0722));
        base_fill = vec4<f32>(
            clamp(mix(vec3<f32>(luma_base), base_fill.rgb, 1.12), vec3<f32>(0.0), vec3<f32>(1.0)),
            base_fill.a,
        );
        top_rgb = clamp(mix(vec3<f32>(luma_top), top_rgb, 1.12), vec3<f32>(0.0), vec3<f32>(1.0));
    }

    // Smoothstep vertical gradient avoids any visible crease where the top lift settles into base fill.
    var color = mix(top_rgb, base_fill.rgb, smoothstep(0.0, 0.72, uv.y));

    // Subtle refractive inner Fresnel glint + soft overhead sheen on translucent glass; opaque stays calm.
    if is_glass {
        let band_w = min(11.0, min_dim * 0.18);
        let f = 1.0 - smoothstep(0.0, band_w, -d);
        // Branch-free polynomial approximation to f^2.2 (zero pow() transcendentals).
        let fresnel = f * f * (0.82 + 0.18 * f);
        let sheen = (1.0 - smoothstep(0.0, 0.42, uv.y)) * 0.055;
        let inner_glow = fresnel * (0.035 + 0.085 * lit + 0.04 * bounce);

        color = mix(color, vec3<f32>(1.0), clamp(inner_glow + sheen, 0.0, 0.15));
    }

    // Two-ring macOS border: outermost 1 px contrast hairline + inner 1 px luminous bevel.
    let inner_1 = cover(d + 1.0);
    let inner_2 = cover(d + 2.0);
    let outer_ring = inside * (1.0 - inner_1);
    let inner_ring = inner_1 * (1.0 - inner_2);

    // Inner 1 px luminous bevel, brightest along the lit upper edge with gentle ambient bounce below.
    let rim = values[7];
    let rim_weight = clamp(0.30 + 0.46 * lit + 0.34 * spec + bounce, 0.0, 1.0);
    color = mix(color, rim.rgb, rim.a * inner_ring * rim_weight);

    // Top 1 px specular lip riding cleanly inside the outer hairline along top edges and united fillets.
    let edge = values[6];
    let lower = cover(outline(p - vec2<f32>(0.0, 1.0), half, radius) + 1.0);
    let edge_weight = clamp(0.24 + 0.50 * lit + 0.32 * spec, 0.0, 1.0);
    color = mix(color, edge.rgb, edge.a * inner_1 * (1.0 - lower) * edge_weight);

    // Crisp outer 1 px contrast hairline for legibility against both light and dark wallpapers.
    let outer = values[8];
    let outer_mix = outer.a * outer_ring;
    color = mix(color, outer.rgb, outer_mix);
    let out_alpha = base_fill.a + outer_mix * (1.0 - base_fill.a);

    color = clamp(color + vec3<f32>(tpdf_dither(uv * size)), vec3<f32>(0.0), vec3<f32>(1.0));

    return vec4<f32>(color, out_alpha * inside);
}
