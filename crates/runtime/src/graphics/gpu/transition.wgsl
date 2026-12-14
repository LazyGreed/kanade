
@group(2) @binding(0) var incoming: texture_2d<f32>;
@group(2) @binding(1) var incoming_sampler: sampler;

// Transition quads use the color row for the linear transform and shape.xz for translation.
@vertex
fn transition_vertex(@builtin(vertex_index) vertex: u32, @builtin(instance_index) index: u32) -> Corner {
    let q = quads[index];
    let uv = quad_corner(vertex);
    let local = q.rect.xy + uv * q.rect.zw;
    return project(mat2x2f(q.color.xy, q.color.zw) * local + q.shape.xz, uv, index);
}

fn cover(box_size: vec2f, pixels: vec2u) -> vec2f {
    let ratio = box_size / vec2f(pixels);
    return ratio / max(ratio.x, ratio.y);
}

fn cell_seed(cell: vec2f) -> vec3f {
    let p = fract(cell.xyx * vec3f(0.131, 0.173, 0.197));
    let q = p + dot(p, p.yzx + 17.71);
    return fract((q.xxy + q.yzz) * q.zyx);
}

// Each colony has its own start time. A warped lattice lets neighbouring fronts merge.
fn contagion(point: vec2f, reach: f32, t: f32) -> vec2f {
    let p = point * 6.0 + 0.16 * sin(point.yx * 23.0) + 0.045 * sin(point * 97.0);
    var arrival = length(p) * 0.26;
    for (var y = -1; y <= 1; y++) {
        for (var x = -1; x <= 1; x++) {
            let cell = floor(p) + vec2f(f32(x), f32(y));
            let seed = cell_seed(cell);
            let center = cell + 0.15 + seed.xy * 0.7;
            let delay = 0.06 + 0.30 * seed.z + 0.28 * length(center) / (6.0 * reach);
            arrival = min(arrival, delay + 0.35 * length(p - center));
        }
    }
    let phase = t * 1.18 - 0.045 - arrival;
    return vec2f(smoothstep(-0.02, 0.02, phase), 1.0 - smoothstep(0.0, 0.044, abs(phase)));
}

fn detail(uv: vec2f, lod: f32) -> vec4f {
    return textureSampleLevel(incoming, incoming_sampler, uv, lod);
}

// Estimate the backdrop from the visible corners. Contrast against it and a soft
// center bias prioritize the subject even when its interior has little texture.
fn outline(uv: vec2f, span: vec2f, texel: vec2f, lod: f32, color: vec4f, t: f32) -> vec2f {
    let at = (uv - 0.5) * span + 0.5;
    let x = vec2f(texel.x, 0.0);
    let y = vec2f(0.0, texel.y);
    let gx = detail(at + x, lod) - detail(at - x, lod);
    let gy = detail(at + y, lod) - detail(at - y, lod);
    let edge = smoothstep(0.055, 0.32, sqrt(dot(gx, gx) + dot(gy, gy)));
    let lo = 0.5 - span * 0.46;
    let hi = 1.0 - lo;
    let background = (detail(lo, lod + 3.0) + detail(hi, lod + 3.0)
        + detail(vec2f(lo.x, hi.y), lod + 3.0) + detail(vec2f(hi.x, lo.y), lod + 3.0)) * 0.25;
    let central = 1.0 - smoothstep(0.15, 0.58, length(uv - 0.5));
    let subject = smoothstep(0.2, 0.8, length(color - background) + central * 0.36);
    let sweep = 0.7 * uv.y + 0.3 * uv.x;
    let trace = edge * (0.16 + 0.84 * subject) * smoothstep(0.0, 0.07, t - sweep * 0.26);
    let start = mix(0.55, 0.32, subject) + sweep * 0.15;
    let fill = smoothstep(start, start + mix(0.29, 0.16, subject), t);
    return vec2f(max(trace, fill), trace * (1.0 - fill));
}

fn flow_noise(p: vec2f) -> vec2f {
    let i = floor(p);
    let f = fract(p);
    let w = f * f * (3.0 - 2.0 * f);
    let a = mix(cell_seed(i).xy, cell_seed(i + vec2f(1.0, 0.0)).xy, w.x);
    let b = mix(cell_seed(i + vec2f(0.0, 1.0)).xy, cell_seed(i + 1.0).xy, w.x);
    return mix(a, b, w.y) - 0.5;
}

// Keep the diffusion field fixed so reversing time retraces the same capillaries.
fn ink(point: vec2f, reach: f32, t: f32) -> f32 {
    let warp = flow_noise(point * 3.4 + 7.3);
    let p = point + 0.24 * warp;
    let veins = flow_noise(p * 7.0 + 2.7);
    let fibers = flow_noise(p * 29.0 + veins * 1.8);
    // Fine channels feed into larger veins, then bleed into the surrounding paper.
    let vein = abs(veins.x + 0.18 * fibers.x);
    let branch = min(vein, abs(fibers.y) + 0.32 * vein);
    let wick = 1.0 - smoothstep(0.0, 0.16, branch);
    let stain = 0.68 * warp.y + 0.34 * veins.y + 0.08 * fibers.x - 0.21 * wick;
    let distance = length(point) / reach;
    let arrival = 0.52 * distance + smoothstep(0.0, 0.22, distance) * (0.30 + stain);
    let phase = t * 1.12 - 0.06 - smoothstep(-0.12, 1.12, arrival);
    return smoothstep(-0.055, 0.055, phase);
}

// Blend adjacent powers of two on a fixed grid. A continuously resizing grid
// would move every tile boundary as the image breaks up and reforms.
fn pixelate(uv: vec2f, size: vec2f, first: vec2f, last: vec2f, dx: vec2f, dy: vec2f, t: f32) -> vec4f {
    let levels = clamp(round(log2(min(size.x, size.y) / 32.0)), 1.0, 6.0);
    let level = levels * smoothstep(0.0, 0.22, min(t, 1.0 - t));
    let side = exp2(floor(level));
    let cell = floor(uv * size / side);
    let small = select((cell + 0.5) * side / size, uv, side == 1.0);
    let large = (floor(cell * 0.5) + 0.5) * (2.0 * side) / size;
    let step_mix = smoothstep(0.0, 1.0, fract(level));
    if t < 0.22 {
        let a = textureSampleGrad(picture, picture_sampler, 0.5 + (small - 0.5) * first, dx * first, dy * first);
        let b = textureSampleGrad(picture, picture_sampler, 0.5 + (large - 0.5) * first, dx * first, dy * first);
        return mix(a, b, step_mix);
    }
    if t > 0.78 {
        let a = textureSampleGrad(incoming, incoming_sampler, 0.5 + (small - 0.5) * last, dx * last, dy * last);
        let b = textureSampleGrad(incoming, incoming_sampler, 0.5 + (large - 0.5) * last, dx * last, dy * last);
        return mix(a, b, step_mix);
    }
    let delay = 0.22 + 0.40 * cell_seed(cell + 1.0).z;
    let a = textureSampleGrad(picture, picture_sampler, 0.5 + (small - 0.5) * first, dx * first, dy * first);
    let b = textureSampleGrad(incoming, incoming_sampler, 0.5 + (small - 0.5) * last, dx * last, dy * last);
    return mix(a, b, smoothstep(delay, delay + 0.16, t));
}

// Estimate local contrast on a coarse lattice, then interpolate the weights.
// Per-pixel edge weights would tear fine details under sideways motion.
fn contrast(center: vec4f, right: vec4f, below: vec4f) -> f32 {
    let x = right - center;
    let y = below - center;
    return smoothstep(0.06, 0.6, sqrt(dot(x, x) + dot(y, y)));
}

fn saliency(uv: vec2f, aspect: vec2f, span: vec2f) -> f32 {
    let grid = aspect * 18.0;
    let step_uv = span / grid;
    let at = ((floor(uv * grid) - 0.25) / grid - 0.5) * span + 0.5;
    let lod = log2(max(1.0, step_uv.x * f32(textureDimensions(incoming).x) * 0.5));
    let f = fract(uv * grid);
    let w = f * f * (3.0 - 2.0 * f);
    let x = vec2f(step_uv.x, 0.0);
    let y = vec2f(0.0, step_uv.y);
    let right = detail(at + x, lod);
    let below = detail(at + y, lod);
    let diagonal = detail(at + step_uv, lod);
    let a = contrast(detail(at, lod), right, below);
    let b = contrast(right, detail(at + 2.0 * x, lod), diagonal);
    let c = contrast(below, diagonal, detail(at + 2.0 * y, lod));
    let d = contrast(diagonal, detail(at + step_uv + x, lod), detail(at + step_uv + y, lod));
    let edge = mix(mix(a, b, w.x), mix(c, d, w.x), w.y);
    let central = 1.0 - smoothstep(0.08, 0.57, length(uv - 0.5));
    return 0.6 * central + 0.4 * edge;
}

@fragment
fn transition_fragment(corner: Corner) -> @location(0) vec4f {
    let q = quads[corner.index];
    let uv = corner.source;
    let size = q.rect.zw;
    let origin = q.source.xy;
    let t = q.source.z;
    let effect = u32(q.source.w);
    let aspect = size / min(size.x, size.y);
    let point = (uv - origin) * aspect;
    let reach = length(max(origin, 1.0 - origin) * aspect);
    let dx = dpdx(uv);
    let dy = dpdy(uv);
    let first = cover(size, textureDimensions(picture));
    let last = cover(size, textureDimensions(incoming));
    let flags = u32(q.shape.y);
    let d = rounded_rectangle(uv * size, vec4f(0.0, 0.0, size), q.radius, (flags & 1u) != 0u);
    let mask = coverage(d / max(fwidth(d), 0.0001)) * clip_coverage(corner.point, q, flags);
    if effect == 6u {
        return pixelate(uv, size, first, last, dx, dy, t) * mask;
    }
    var offset = vec2f(0.0);
    var blend = vec2f(t, 0.0);
    if effect == 1u {
        blend = contagion(point, reach, t);
    } else if effect == 3u {
        let distance = length(point);
        let wake = t * (reach + 0.24) - 0.12 - distance;
        let wave = sin(62.0 * wake) * exp(-5.0 * abs(wake)) * smoothstep(-0.10, 0.02, wake);
        offset = point / max(distance, 0.001) * (0.028 * wave * (1.0 - t)) / aspect;
        blend.x = smoothstep(-0.10, 0.10, wake + wave * 0.035);
    } else if effect == 4u {
        let drift = point * vec2f(4.0, 2.4) - vec2f(0.0, t * 1.7);
        let current = flow_noise(drift + 4.7);
        let eddy = flow_noise(drift * 2.3 + current * 1.4);
        let flow = current + eddy * 0.38;
        let phase = t * 1.52 - 0.26 - uv.y + 0.24 * flow.y;
        let pull = (1.0 - smoothstep(0.0, 0.32, abs(phase))) * smoothstep(0.0, 0.16, min(t, 1.0 - t));
        let margin = smoothstep(vec2f(0.0), vec2f(0.15), min(uv, 1.0 - uv) * aspect);
        offset = vec2f(flow.x * 0.072, -0.07 + flow.y * 0.055) * pull * margin / aspect;
        blend.x = smoothstep(-0.085, 0.085, phase);
    } else if effect == 5u {
        blend.x = ink(point, reach, t);
    } else if effect == 7u {
        let grain = flow_noise(point * 6.0 + 3.4);
        let ash = flow_noise(point * 28.0 + grain);
        let fleck = cell_seed(floor(point * 290.0)).x;
        let fray = 0.16 * grain.x + 0.065 * ash.y + 0.014 * (fleck - 0.5);
        let phase = t * 1.32 - 0.16 - length(point) / reach + fray;
        blend.x = smoothstep(-0.004, 0.004, phase);
        blend.y = 1.0 - smoothstep(0.0, 0.027, abs(phase + 0.006));
    } else if effect == 8u {
        let subject = saliency(uv, aspect, last);
        let travel = 4.0 * t * (1.0 - t);
        let pan = vec2f(0.026, -0.009) + (origin - 0.5) * 0.028;
        offset = pan * (0.25 + subject) * travel * (4.0 * uv * (1.0 - uv)) / aspect;
        blend.x = smoothstep(0.0, 1.0, t + (subject - 0.5) * 0.42 * travel);
    } else if effect == 9u {
        blend.x = smoothstep(-0.02, 0.02, t * 1.04 - 0.02 - uv.x);
    } else if effect == 10u || effect == 11u {
        let radius = length(point) / reach;
        let arrival = select(radius, 1.0 - radius, effect == 11u);
        blend.x = smoothstep(-0.01, 0.01, t * 1.02 - 0.01 - arrival);
    }
    let a = textureSampleGrad(picture, picture_sampler, 0.5 + (uv - 0.5 + offset) * first, dx * first, dy * first);
    let b = textureSampleGrad(incoming, incoming_sampler, 0.5 + (uv - 0.5 - offset) * last, dx * last, dy * last);
    if effect == 12u {
        // Simple moves each channel toward its target at a constant rate.
        return clamp(b, a - t, a + t) * mask;
    }
    if effect == 2u {
        let step_uv = vec2f(length(vec2f(dx.x, dy.x)), length(vec2f(dx.y, dy.y))) * last;
        let footprint = step_uv * vec2f(textureDimensions(incoming));
        blend = outline(uv, last, step_uv * 1.35, log2(max(1.0, max(footprint.x, footprint.y))), b, t);
    }
    let color = mix(a, b, blend.x);
    var lit = mix(color.rgb, vec3f(color.a), 0.82 * blend.y);
    if effect == 7u {
        let ember = mix(vec3f(0.13, 0.025, 0.01), vec3f(1.0, 0.26, 0.025), smoothstep(0.3, 0.8, blend.y));
        let hot = mix(ember, vec3f(1.0, 0.88, 0.49), smoothstep(0.86, 1.0, blend.y));
        lit = mix(color.rgb, hot * color.a, smoothstep(0.0, 0.52, blend.y));
    }
    return vec4f(lit, color.a) * mask;
}
