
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
    let start = mix(0.68, 0.32, subject) + sweep * 0.15;
    let fill = smoothstep(start, start + 0.16, t);
    return vec2f(max(trace, fill), trace * (1.0 - fill));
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
    }
    let a = textureSampleGrad(picture, picture_sampler, 0.5 + (uv - 0.5 + offset) * first, dx * first, dy * first);
    let b = textureSampleGrad(incoming, incoming_sampler, 0.5 + (uv - 0.5 - offset) * last, dx * last, dy * last);
    if effect == 2u {
        let step_uv = vec2f(length(vec2f(dx.x, dy.x)), length(vec2f(dx.y, dy.y))) * last;
        let footprint = step_uv * vec2f(textureDimensions(incoming));
        blend = outline(uv, last, step_uv * 1.35, log2(max(1.0, max(footprint.x, footprint.y))), b, t);
    }
    let color = mix(a, b, blend.x);
    let lit = mix(color.rgb, vec3f(color.a), 0.82 * blend.y);
    let flags = u32(q.shape.y);
    let d = rounded_rectangle(uv * size, vec4f(0.0, 0.0, size), q.radius, (flags & 1u) != 0u);
    let mask = coverage(d / max(fwidth(d), 0.0001)) * clip_coverage(corner.point, q, flags);
    return vec4f(lit, color.a) * mask;
}
