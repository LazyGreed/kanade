// Kanade's Satellites as one liquid shape with the Island's body (src/pane/blob.rs): the
// dots beside the body, each smoothly united with it and with the dots before it, so a dot that
// comes out of the body pulls a neck that thins and snaps as it parts. Drawn under the body, and
// only outside it, apart from the dots themselves: the body's own fill is the pane's.
// The runtime gives uv (0 to 1 across the rect), size in logical pixels and `values`:
//   values[0]: the body's rect: x, y, width, height, in the rect's own pixels
//   values[1]: the body's radius, the neck's reach, the gap at which the neck is gone, the dots' count
//   values[2]: the color at the body, rgba
//   values[3]: the color at a dot, rgba
//   values[4] to [9]: a dot, nearest the body first: its center, radius, opacity
// It never reads the clock, so dots at rest draw no frames of their own.

const MOST = 6;
fn rounded(p: vec2<f32>, half: vec2<f32>, r: f32) -> f32 {
    return continuous_distance(p, half, r);
}

fn body(p: vec2<f32>) -> f32 {
    let rect = values[0];

    return rounded(p - (rect.xy + rect.zw * 0.5), rect.zw * 0.5, values[1].x);
}

// C2-continuous cubic polynomial smooth minimum for organic liquid metaball neck blending.
// Beyond `k`, the contours separate with zero value, slope, or curvature discontinuity.
fn liquid_union(a: f32, b: f32, k: f32) -> f32 {
    if k <= 1e-4 {
        return min(a, b);
    }
    let h = max(k - abs(a - b), 0.0) / k;
    return min(a, b) - h * h * h * k * (1.0 / 6.0);
}

// DPI-aware subpixel coverage from a signed distance, crisp on both 1x and HiDPI displays.
fn cover(d: f32) -> f32 {
    let aa = clamp(fwidth(d) * 0.75, 0.35, 1.0);
    return smoothstep(-aa, aa, -d);
}

// Deterministic interleaved gradient noise for 8-bit anti-banding (no clock, zero idle frames).
fn dither(pos: vec2<f32>) -> f32 {
    let f = fract(52.9829189 * fract(dot(pos, vec2<f32>(0.06711056, 0.00583715))));
    return (f - 0.5) / 255.0;
}

@fragment
fn main(@location(0) uv: vec2<f32>) -> @location(0) vec4<f32> {
    let p = uv * size;
    let count = min(i32(values[1].w), MOST);

    let from_body = body(p);
    var d = from_body;

    // how far the nearest dot is, the opacity of the neck, and the dots drawn as they are
    var nearest = 1.0e5;
    var nearest_opacity = 0.0;
    var neck_opacity = 0.0;
    var dots = 0.0;

    for (var i = 0; i < count; i++) {
        let bud = values[4 + i];
        let center = bud.xy;
        let own = distance(p, center) - bud.z;

        // how far this dot is from what it joins: the body and the dots before it
        var apart = body(center);

        for (var j = 0; j < i; j++) {
            let earlier = values[4 + j];

            apart = min(apart, distance(center, earlier.xy) - earlier.z);
        }

        // Organic surface-tension falloff: holds a plump meniscus while near the body, then
        // pinches thin and snaps cleanly to zero at the resting gap.
        let sep = clamp((apart - bud.z) / max(values[1].z, 1e-4), 0.0, 1.0);
        let tension = 1.0 - smoothstep(0.0, 1.0, sep);
        let elastic = tension * tension * (1.4 - 0.4 * tension);
        let reach = values[1].y * elastic * bud.w;

        d = liquid_union(d, own, reach * 0.92);
        dots = max(dots, cover(own) * bud.w);

        // a neck is as opaque as the dots near it, each fading out over a reach from its edge, so it
        // never changes at once where one dot's nearness passes to another's
        neck_opacity = max(neck_opacity, bud.w * (1.0 - smoothstep(0.0, max(values[1].y, 1e-4), own)));

        if own < nearest {
            nearest = own;
            nearest_opacity = bud.w;
        }
    }

    // inside a dot, and at its edge, only that dot's own opacity counts, so a faint dot is not drawn
    // at its neighbour's; the neck's shared opacity takes over over a reach from its edge
    neck_opacity = mix(nearest_opacity, neck_opacity, clamp(nearest / max(values[1].y, 1e-4), 0.0, 1.0));

    // the neck lies outside the body, which draws its own fill
    let body_mask = cover(from_body);
    let shape_mask = cover(d);
    let neck = shape_mask * (1.0 - body_mask) * neck_opacity;
    let alpha = max(dots, neck);

    // the body's color where the shape leaves the body, the dot's where it reaches the dot
    var far = 1.0;

    if nearest > 0.0 {
        let near = max(from_body, 0.0);
        far = near / max(near + nearest, 1e-4);
    }

    let blend = smoothstep(0.0, 1.0, far);
    var color = mix(values[2].rgb, values[3].rgb, blend);

    // Subtle Dynamic Island machined-glass inner specular rim matching `pane.wgsl`'s overhead light.
    let grad = vec2<f32>(dpdx(d), dpdy(d));
    let normal = grad / max(length(grad), 1e-5);
    let light = normalize(vec2<f32>(-0.45, -0.89));
    let lit = max(dot(normal, light), 0.0);
    let spec = lit * lit * lit;
    let bounce = max(dot(normal, -light), 0.0) * 0.14;
    let rim_band = shape_mask * (1.0 - cover(d + 1.15)) * (1.0 - body_mask);
    let rim_glow = (0.045 + 0.075 * lit + 0.065 * spec + 0.02 * bounce) * rim_band;

    color = mix(color, vec3<f32>(1.0), clamp(rim_glow, 0.0, 0.22));
    color = clamp(color + vec3<f32>(dither(p)), vec3<f32>(0.0), vec3<f32>(1.0));

    return vec4<f32>(color, alpha);
}
