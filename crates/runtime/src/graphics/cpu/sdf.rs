use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use tiny_skia::{
    BlendMode, FilterQuality, Mask, Pixmap, PixmapPaint, Transform as SkiaTransform,
};

use crate::graphics::continuous::{self, ContinuousCorner};
use crate::graphics::{Area, Transform, VALUE_ROWS};

const CACHE_LIMIT: usize = 64;
const MAX_SDF_CACHE: usize = 16;
const MAX_CACHED_SDF_PIXELS: u64 = 524_288;

const fn fnv1a_64(bytes: &[u8]) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    let mut i = 0;
    while i < bytes.len() {
        hash ^= bytes[i] as u64;
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        i += 1;
    }
    hash
}

const PANE_HASH: u64 = fnv1a_64(include_str!("../../../../../src/pane.wgsl").as_bytes());
const BLOB_HASH: u64 = fnv1a_64(include_str!("../../../../../src/blob.wgsl").as_bytes());
const SHADOW_HASH: u64 = fnv1a_64(include_str!("../../../../../src/shadow.wgsl").as_bytes());

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum BuiltinShader {
    Pane,
    Blob,
    Shadow,
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct SdfCacheKey {
    kind: BuiltinShader,
    area_w: u32,
    area_h: u32,
    sx: u32,
    ky: u32,
    kx: u32,
    sy: u32,
    rel_x: u32,
    rel_y: u32,
    bw: u32,
    bh: u32,
    values: [[u32; 4]; VALUE_ROWS],
}

struct SdfCache {
    generation: u64,
    entries: VecDeque<(SdfCacheKey, Arc<Pixmap>)>,
    hits: u64,
}

impl SdfCache {
    fn new() -> Self {
        Self {
            generation: 0,
            entries: VecDeque::new(),
            hits: 0,
        }
    }

    fn sync_generation(&mut self) {
        let generation = crate::memory::generation();
        if self.generation != generation {
            self.generation = generation;
            self.entries.clear();
        }
    }

    fn get(&mut self, key: &SdfCacheKey) -> Option<Arc<Pixmap>> {
        self.sync_generation();
        let pos = self.entries.iter().position(|(k, _)| k == key)?;
        let entry = self.entries.remove(pos)?;
        let pixmap = Arc::clone(&entry.1);
        self.entries.push_back(entry);
        self.hits += 1;
        Some(pixmap)
    }

    fn insert(&mut self, key: SdfCacheKey, pixmap: Arc<Pixmap>) {
        self.sync_generation();
        if let Some(pos) = self.entries.iter().position(|(k, _)| k == &key) {
            self.entries.remove(pos);
        } else if self.entries.len() >= MAX_SDF_CACHE {
            self.entries.pop_front();
        }
        self.entries.push_back((key, pixmap));
    }
}

thread_local! {
    static IDENTIFIED: RefCell<HashMap<PathBuf, Option<BuiltinShader>>> =
        RefCell::new(HashMap::new());
    static SDF_CACHE: RefCell<SdfCache> = RefCell::new(SdfCache::new());
}

#[cfg(test)]
pub(crate) fn cache_hits() -> u64 {
    SDF_CACHE.with_borrow(|cache| cache.hits)
}

#[cfg(test)]
pub(crate) fn clear_cache() {
    SDF_CACHE.with_borrow_mut(|cache| {
        cache.entries.clear();
        cache.hits = 0;
    });
}

pub(crate) fn identify_source(source: &str) -> Option<BuiltinShader> {
    let body = source.strip_prefix(continuous::WGSL).unwrap_or(source);
    match fnv1a_64(body.as_bytes()) {
        PANE_HASH => Some(BuiltinShader::Pane),
        BLOB_HASH => Some(BuiltinShader::Blob),
        SHADOW_HASH => Some(BuiltinShader::Shadow),
        _ => None,
    }
}

pub(crate) fn identify(path: &Path) -> Option<BuiltinShader> {
    if let Some(cached) = IDENTIFIED.with_borrow(|cache| cache.get(path).copied()) {
        return cached;
    }

    let result = fs::read_to_string(path)
        .ok()
        .and_then(|source| identify_source(&source));

    IDENTIFIED.with_borrow_mut(|cache| {
        if cache.len() >= CACHE_LIMIT {
            cache.clear();
        }
        cache.insert(path.to_path_buf(), result);
    });

    result
}

#[derive(Clone, Copy)]
struct ContinuousRect {
    half_x: f32,
    half_y: f32,
    radius: f32,
    corner: Option<ContinuousCorner>,
}

impl ContinuousRect {
    fn new(half_x: f32, half_y: f32, radius: f32) -> Self {
        let corner = if radius <= 0.001 || half_x <= 0.0 || half_y <= 0.0 {
            None
        } else {
            let r = radius.min(half_x.min(half_y));
            Some(ContinuousCorner::new(r, half_x, half_y))
        };
        Self {
            half_x,
            half_y,
            radius,
            corner,
        }
    }

    #[inline]
    fn distance(self, px: f32, py: f32) -> f32 {
        let qx = self.half_x - px.abs();
        let qy = self.half_y - py.abs();
        match self.corner {
            Some(corner) if self.radius > 0.001 => corner.distance(qx, qy),
            _ => -qx.min(qy),
        }
    }
}

#[inline]
fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let denom = edge1 - edge0;
    let t = if denom.abs() <= 1e-12 {
        if x < edge0 { 0.0 } else { 1.0 }
    } else {
        ((x - edge0) / denom).clamp(0.0, 1.0)
    };
    t * t * (3.0 - 2.0 * t)
}

#[inline]
fn wgsl_fract(x: f32) -> f32 {
    x - x.floor()
}

#[inline]
fn mix(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

#[inline]
fn mix3(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [
        mix(a[0], b[0], t),
        mix(a[1], b[1], t),
        mix(a[2], b[2], t),
    ]
}

#[inline]
fn ign(x: f32, y: f32) -> f32 {
    wgsl_fract(52.982_918_9 * wgsl_fract(x * 0.067_110_56 + y * 0.005_837_15))
}

#[inline]
fn united(a: f32, b: f32, blend: f32) -> f32 {
    if (a - b).abs() >= blend {
        return a.min(b);
    }
    let dx = (blend - a).max(0.0);
    let dy = (blend - b).max(0.0);
    blend.max(a.min(b)) - dx.hypot(dy)
}

#[inline]
fn liquid_union(a: f32, b: f32, k: f32) -> f32 {
    if k <= 1e-4 {
        return a.min(b);
    }
    let h = (k - (a - b).abs()).max(0.0) / k;
    a.min(b) - h * h * h * k * (1.0 / 6.0)
}

#[inline]
fn gaussian_tail(z: f32) -> f32 {
    let a = z.abs().min(6.0);
    let t = 1.0 / (1.0 + 0.231_641_9 * a);
    let tail = 0.398_942_280_4
        * (-0.5 * a * a).exp()
        * t
        * (0.319_381_53
            + t * (-0.356_563_782
                + t * (1.781_477_937 + t * (-1.821_255_978 + t * 1.330_274_429))));
    if z < 0.0 { 1.0 - tail } else { tail }
}

// Blends a straight (non-premultiplied) RGBA float color over a premultiplied RGBA8 pixel.
#[inline]
fn blend_straight_over(dst: &mut [u8], r: f32, g: f32, b: f32, a: f32) {
    let a = a.clamp(0.0, 1.0);
    if a <= 0.0 {
        return;
    }
    let sr = (r.clamp(0.0, 1.0) * a * 255.0 + 0.5) as u32;
    let sg = (g.clamp(0.0, 1.0) * a * 255.0 + 0.5) as u32;
    let sb = (b.clamp(0.0, 1.0) * a * 255.0 + 0.5) as u32;
    let sa = (a * 255.0 + 0.5) as u32;

    if sa >= 255 {
        dst[0] = sr.min(255) as u8;
        dst[1] = sg.min(255) as u8;
        dst[2] = sb.min(255) as u8;
        dst[3] = 255;
        return;
    }

    let inv_a = 255 - sa;
    dst[0] = (sr + (u32::from(dst[0]) * inv_a + 127) / 255).min(255) as u8;
    dst[1] = (sg + (u32::from(dst[1]) * inv_a + 127) / 255).min(255) as u8;
    dst[2] = (sb + (u32::from(dst[2]) * inv_a + 127) / 255).min(255) as u8;
    dst[3] = (sa + (u32::from(dst[3]) * inv_a + 127) / 255).min(255) as u8;
}

struct DeviceBounds {
    x0: i32,
    y0: i32,
    x1: i32,
    y1: i32,
}

fn raw_transformed_bounds(area: Area, transform: Transform) -> Option<DeviceBounds> {
    if area.width <= 0.0 || area.height <= 0.0 {
        return None;
    }
    let corners = [
        transform.map(area.x, area.y),
        transform.map(area.x + area.width, area.y),
        transform.map(area.x, area.y + area.height),
        transform.map(area.x + area.width, area.y + area.height),
    ];
    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    for (cx, cy) in corners {
        if !cx.is_finite() || !cy.is_finite() {
            return None;
        }
        min_x = min_x.min(cx);
        min_y = min_y.min(cy);
        max_x = max_x.max(cx);
        max_y = max_y.max(cy);
    }

    let x0 = min_x.floor() as i32;
    let y0 = min_y.floor() as i32;
    let x1 = max_x.ceil() as i32;
    let y1 = max_y.ceil() as i32;
    if x0 >= x1 || y0 >= y1 {
        return None;
    }
    Some(DeviceBounds { x0, y0, x1, y1 })
}

fn clamp_bounds(bounds: &DeviceBounds, width: u32, height: u32) -> Option<DeviceBounds> {
    if width == 0 || height == 0 {
        return None;
    }
    let x0 = bounds.x0.clamp(0, width as i32);
    let y0 = bounds.y0.clamp(0, height as i32);
    let x1 = bounds.x1.clamp(0, width as i32);
    let y1 = bounds.y1.clamp(0, height as i32);
    if x0 >= x1 || y0 >= y1 {
        return None;
    }
    Some(DeviceBounds { x0, y0, x1, y1 })
}

fn pad_values(values: &[[f32; 4]]) -> [[f32; 4]; VALUE_ROWS] {
    let mut rows = [[0.0; 4]; VALUE_ROWS];
    for (dst, src) in rows.iter_mut().zip(values) {
        *dst = *src;
    }
    rows
}

fn values_bits(values: &[[f32; 4]; VALUE_ROWS]) -> [[u32; 4]; VALUE_ROWS] {
    let mut out = [[0u32; 4]; VALUE_ROWS];
    for (dst, src) in out.iter_mut().zip(values) {
        *dst = [
            src[0].to_bits(),
            src[1].to_bits(),
            src[2].to_bits(),
            src[3].to_bits(),
        ];
    }
    out
}

fn blend_premul_masked(
    dst_pixmap: &mut Pixmap,
    src_pixmap: &Pixmap,
    src_x0: i32,
    src_y0: i32,
    mask: &Mask,
    mask_x0: i32,
    mask_y0: i32,
) {
    let pw = dst_pixmap.width() as i32;
    let ph = dst_pixmap.height() as i32;
    let sw = src_pixmap.width() as i32;
    let sh = src_pixmap.height() as i32;
    let mw = mask.width() as i32;
    let mh = mask.height() as i32;

    let x0 = 0.max(src_x0).max(mask_x0);
    let y0 = 0.max(src_y0).max(mask_y0);
    let x1 = pw.min(src_x0 + sw).min(mask_x0 + mw);
    let y1 = ph.min(src_y0 + sh).min(mask_y0 + mh);
    if x0 >= x1 || y0 >= y1 {
        return;
    }

    let pw_u = dst_pixmap.width() as usize;
    let sw_u = src_pixmap.width() as usize;
    let mw_u = mask.width() as usize;
    let src = src_pixmap.data();
    let mdata = mask.data();
    let dst = dst_pixmap.data_mut();

    for py in y0..y1 {
        let dst_row = py as usize * pw_u;
        let src_row = (py - src_y0) as usize * sw_u;
        let mask_row = (py - mask_y0) as usize * mw_u;
        for px in x0..x1 {
            let m = u32::from(mdata[mask_row + (px - mask_x0) as usize]);
            if m == 0 {
                continue;
            }
            let soff = (src_row + (px - src_x0) as usize) * 4;
            let sa_raw = u32::from(src[soff + 3]);
            if sa_raw == 0 {
                continue;
            }
            let (sr, sg, sb, sa) = if m == 255 {
                (
                    u32::from(src[soff]),
                    u32::from(src[soff + 1]),
                    u32::from(src[soff + 2]),
                    sa_raw,
                )
            } else {
                (
                    (u32::from(src[soff]) * m + 127) / 255,
                    (u32::from(src[soff + 1]) * m + 127) / 255,
                    (u32::from(src[soff + 2]) * m + 127) / 255,
                    (sa_raw * m + 127) / 255,
                )
            };
            if sa == 0 {
                continue;
            }
            let doff = (dst_row + px as usize) * 4;
            if sa >= 255 {
                dst[doff] = sr.min(255) as u8;
                dst[doff + 1] = sg.min(255) as u8;
                dst[doff + 2] = sb.min(255) as u8;
                dst[doff + 3] = 255;
            } else {
                let inv_a = 255 - sa;
                dst[doff] = (sr + (u32::from(dst[doff]) * inv_a + 127) / 255).min(255) as u8;
                dst[doff + 1] =
                    (sg + (u32::from(dst[doff + 1]) * inv_a + 127) / 255).min(255) as u8;
                dst[doff + 2] =
                    (sb + (u32::from(dst[doff + 2]) * inv_a + 127) / 255).min(255) as u8;
                dst[doff + 3] =
                    (sa + (u32::from(dst[doff + 3]) * inv_a + 127) / 255).min(255) as u8;
            }
        }
    }
}

pub(crate) fn render(
    kind: BuiltinShader,
    pixmap: &mut Pixmap,
    values: &[[f32; 4]],
    area: Area,
    transform: Transform,
    scoped_mask: Option<(i32, i32, &Mask)>,
) {
    let Some(raw) = raw_transformed_bounds(area, transform) else {
        return;
    };
    let Some(clamped) = clamp_bounds(&raw, pixmap.width(), pixmap.height()) else {
        return;
    };
    let v = pad_values(values);

    let raw_w = (raw.x1 - raw.x0) as u32;
    let raw_h = (raw.y1 - raw.y0) as u32;
    let raw_pixels = u64::from(raw_w) * u64::from(raw_h);

    if raw_pixels <= MAX_CACHED_SDF_PIXELS {
        let (ox, oy) = transform.map(area.x, area.y);
        let key = SdfCacheKey {
            kind,
            area_w: area.width.to_bits(),
            area_h: area.height.to_bits(),
            sx: transform.sx.to_bits(),
            ky: transform.ky.to_bits(),
            kx: transform.kx.to_bits(),
            sy: transform.sy.to_bits(),
            rel_x: (raw.x0 as f32 - ox).to_bits(),
            rel_y: (raw.y0 as f32 - oy).to_bits(),
            bw: raw_w,
            bh: raw_h,
            values: values_bits(&v),
        };

        let cached = SDF_CACHE
            .with_borrow_mut(|cache| cache.get(&key))
            .or_else(|| {
                let shifted = Transform {
                    tx: transform.tx - raw.x0 as f32,
                    ty: transform.ty - raw.y0 as f32,
                    ..transform
                };
                let inv = shifted.invert()?;
                let mut local = Pixmap::new(raw_w, raw_h)?;
                let local_bounds = DeviceBounds {
                    x0: 0,
                    y0: 0,
                    x1: raw_w as i32,
                    y1: raw_h as i32,
                };
                match kind {
                    BuiltinShader::Pane => render_pane(&mut local, &v, area, inv, local_bounds, None),
                    BuiltinShader::Blob => render_blob(&mut local, &v, area, inv, local_bounds, None),
                    BuiltinShader::Shadow => {
                        render_shadow(&mut local, &v, area, inv, local_bounds, None)
                    }
                }
                let arc = Arc::new(local);
                SDF_CACHE.with_borrow_mut(|cache| cache.insert(key, Arc::clone(&arc)));
                Some(arc)
            });

        if let Some(cached) = cached {
            if let Some((mx0, my0, mask)) = scoped_mask {
                blend_premul_masked(pixmap, &cached, raw.x0, raw.y0, mask, mx0, my0);
            } else {
                let paint = PixmapPaint {
                    opacity: 1.0,
                    blend_mode: BlendMode::SourceOver,
                    quality: FilterQuality::Nearest,
                };
                pixmap.draw_pixmap(
                    raw.x0,
                    raw.y0,
                    (*cached).as_ref(),
                    &paint,
                    SkiaTransform::identity(),
                    None,
                );
            }
            return;
        }
    }

    let Some(inv) = transform.invert() else {
        return;
    };
    let direct_mask = scoped_mask.and_then(|(mx0, my0, m)| {
        if mx0 == 0 && my0 == 0 && m.width() == pixmap.width() && m.height() == pixmap.height() {
            Some(m)
        } else {
            None
        }
    });
    match kind {
        BuiltinShader::Pane => render_pane(pixmap, &v, area, inv, clamped, direct_mask),
        BuiltinShader::Blob => render_blob(pixmap, &v, area, inv, clamped, direct_mask),
        BuiltinShader::Shadow => render_shadow(pixmap, &v, area, inv, clamped, direct_mask),
    }
}

fn render_pane(
    pixmap: &mut Pixmap,
    values: &[[f32; 4]; VALUE_ROWS],
    area: Area,
    inv: Transform,
    bounds: DeviceBounds,
    mask: Option<&Mask>,
) {
    let size_x = area.width;
    let size_y = area.height;
    let min_dim = size_x.min(size_y);
    let radius = values[0][0].min(min_dim * 0.5);
    let half_x = size_x * 0.5;
    let half_y = size_y * 0.5;
    let glass = values[0][1] > 0.5;
    let is_united = values[0][3] >= 0.5;

    let single_rect = ContinuousRect::new(half_x, half_y, radius);
    let first = values[1];
    let second = values[2];
    let first_off = [
        first[0] + first[2] * 0.5 - half_x,
        first[1] + first[3] * 0.5 - half_y,
    ];
    let second_off = [
        second[0] + second[2] * 0.5 - half_x,
        second[1] + second[3] * 0.5 - half_y,
    ];
    let first_rect = ContinuousRect::new(first[2] * 0.5, first[3] * 0.5, radius);
    let second_rect = ContinuousRect::new(second[2] * 0.5, second[3] * 0.5, values[3][0]);
    let fillet = values[3][1];

    let outline = |px: f32, py: f32| -> f32 {
        if !is_united {
            single_rect.distance(px, py)
        } else {
            let a = first_rect.distance(px - first_off[0], py - first_off[1]);
            let b = second_rect.distance(px - second_off[0], py - second_off[1]);
            united(a, b, fillet)
        }
    };

    let bw = (bounds.x1 - bounds.x0) as usize;
    let bh = (bounds.y1 - bounds.y0) as usize;
    let gw = bw + 2;
    let gh = bh + 2;

    // Evaluate SDF once per pixel (plus 1-pixel halo) for exact central-difference derivatives.
    let mut dist = vec![0.0_f32; gw * gh];
    for gy in 0..gh {
        let py = (bounds.y0 + gy as i32 - 1) as f32 + 0.5;
        let row_offset = gy * gw;
        for gx in 0..gw {
            let px = (bounds.x0 + gx as i32 - 1) as f32 + 0.5;
            let (lx, ly) = inv.map(px, py);
            let p_x = (lx - area.x) - half_x;
            let p_y = (ly - area.y) - half_y;
            dist[row_offset + gx] = outline(p_x, p_y);
        }
    }

    let balance = values[3][3];
    let tray_clip = values[3][2] > 0.5;
    let base_fill = values[4];
    let top_fill = values[5];
    let edge_col = values[6];
    let rim_col = values[7];
    let outer_col = values[8];
    let cutoff_col = values[9];
    let grad_end = values[10];
    let effects = values[11];
    let tint_col = values[12];
    let inset = values[0][2];

    let light_x = -0.45 + 0.32 * balance;
    let light_y = -0.89_f32;
    let light_len = light_x.hypot(light_y).max(1e-6);
    let light = [light_x / light_len, light_y / light_len];

    let reach = (min_dim * 0.14).clamp(2.0, 6.0);
    let pix_width = pixmap.width() as usize;
    let mask_data = mask.map(Mask::data);
    let data = pixmap.data_mut();

    for ly_idx in 0..bh {
        let py_i = bounds.y0 as usize + ly_idx;
        let py = py_i as f32 + 0.5;
        let gy = ly_idx + 1;
        for lx_idx in 0..bw {
            let px_i = bounds.x0 as usize + lx_idx;
            let pixel_idx = py_i * pix_width + px_i;
            let mask_cov = match mask_data {
                Some(md) => {
                    let m = md[pixel_idx];
                    if m == 0 {
                        continue;
                    }
                    f32::from(m) / 255.0
                }
                None => 1.0,
            };

            let px = px_i as f32 + 0.5;
            let (lx, ly) = inv.map(px, py);
            let uv_x = (lx - area.x) / size_x;
            let uv_y = (ly - area.y) / size_y;
            if !(0.0..=1.0).contains(&uv_x) || !(0.0..=1.0).contains(&uv_y) {
                continue;
            }

            let gx = lx_idx + 1;
            let d = dist[gy * gw + gx];
            let dpdx = 0.5 * (dist[gy * gw + (gx + 1)] - dist[gy * gw + (gx - 1)]);
            let dpdy = 0.5 * (dist[(gy + 1) * gw + gx] - dist[(gy - 1) * gw + gx]);
            let grad_len = dpdx.hypot(dpdy);
            let width = if glass {
                grad_len
            } else {
                dpdx.abs() + dpdy.abs()
            };
            let aa = (width * 0.5).max(0.5);
            let inside = smoothstep(-aa, aa, -d);
            if inside <= 0.0 {
                continue;
            }

            let mut coverage = inside;
            if tray_clip {
                coverage *= (0.5 - d / grad_len.max(1e-6)).clamp(0.0, 1.0);
            }

            let p_x = uv_x * size_x - half_x;
            let p_y = uv_y * size_y - half_y;

            let mut normal = [0.0_f32; 2];
            let mut depth = 0.0_f32;
            let mut sample_x = p_x;
            let mut sample_y = p_y;
            if glass {
                let denom = width.max(1e-6);
                normal = [dpdx / denom, dpdy / denom];
                depth = 1.0 - smoothstep(0.5, reach, -d);
                let bend = reach * (0.55 + 0.25 * balance.abs()) * depth * depth;
                sample_x = (p_x - normal[0] * bend).clamp(-half_x, half_x);
                sample_y = (p_y - normal[1] * bend).clamp(-half_y, half_y);
            }

            let mut fill = [base_fill[0], base_fill[1], base_fill[2]];
            if effects[3] > 0.0 {
                let t = (0.5 + sample_x * effects[0] + sample_y * effects[1]).clamp(0.0, 1.0);
                fill = mix3(fill, [grad_end[0], grad_end[1], grad_end[2]], t);
                if effects[2] > 0.0 {
                    let grain = (ign((uv_x * size_x).floor(), (uv_y * size_y).floor()) - 0.5)
                        * effects[2];
                    fill = [
                        (fill[0] + grain).clamp(0.0, 1.0),
                        (fill[1] + grain).clamp(0.0, 1.0),
                        (fill[2] + grain).clamp(0.0, 1.0),
                    ];
                }
            }

            let (out_rgb, out_a) = if !glass {
                let band = smoothstep(-aa, aa, d + 1.0);
                let rgb = mix3(fill, [rim_col[0], rim_col[1], rim_col[2]], rim_col[3] * band);
                (rgb, base_fill[3] * coverage)
            } else {
                let mut color = fill;
                if effects[3] == 0.0 {
                    let t = smoothstep(0.0, 0.72, 0.5 + sample_y / size_y.max(1e-6));
                    color = mix3([top_fill[0], top_fill[1], top_fill[2]], fill, t);
                }

                let seal = 1.0 - smoothstep(inset, inset + 1.0, -d);
                let alpha = mix(base_fill[3], 1.0, seal);
                let delta = [
                    fill[0] - base_fill[0],
                    fill[1] - base_fill[1],
                    fill[2] - base_fill[2],
                ];
                let cutoff = [
                    (cutoff_col[0] + delta[0]).clamp(0.0, 1.0),
                    (cutoff_col[1] + delta[1]).clamp(0.0, 1.0),
                    (cutoff_col[2] + delta[2]).clamp(0.0, 1.0),
                ];
                color = mix3(color, cutoff, seal / alpha.max(1e-6));

                let facing = normal[0] * light[0] + normal[1] * light[1];
                let lit = facing.max(0.0);
                let shade = (-facing).max(0.0);
                let rim_band = inside * smoothstep(-aa, aa, d + 1.0);

                let tint = [
                    (tint_col[0] + delta[0]).clamp(0.0, 1.0),
                    (tint_col[1] + delta[1]).clamp(0.0, 1.0),
                    (tint_col[2] + delta[2]).clamp(0.0, 1.0),
                ];
                color = mix3(
                    color,
                    tint,
                    depth * (1.0 - rim_band) * (0.22 + 0.4 * shade + 0.14 * balance.abs()),
                );
                color = mix3(
                    color,
                    [outer_col[0], outer_col[1], outer_col[2]],
                    depth * shade * (outer_col[3] + 0.08 * (-balance).max(0.0)),
                );
                color = mix3(
                    color,
                    [rim_col[0], rim_col[1], rim_col[2]],
                    rim_band * rim_col[3] * (0.22 + 0.38 * lit),
                );
                let shoulder = lit * lit;
                let glint = shoulder * shoulder * shoulder * shoulder;
                let specular = 0.18 * shoulder + glint * (0.25 + 0.20 * balance.max(0.0));
                color = mix3(
                    color,
                    [edge_col[0], edge_col[1], edge_col[2]],
                    edge_col[3] * rim_band * specular,
                );
                color = mix3(
                    color,
                    [outer_col[0], outer_col[1], outer_col[2]],
                    outer_col[3] * inside * smoothstep(-aa, aa, d + 0.5),
                );

                let dither = (ign(uv_x * size_x, uv_y * size_y) - 0.5) / 255.0;
                color = [
                    (color[0] + dither).clamp(0.0, 1.0),
                    (color[1] + dither).clamp(0.0, 1.0),
                    (color[2] + dither).clamp(0.0, 1.0),
                ];

                (color, alpha * coverage)
            };

            let off = pixel_idx * 4;
            blend_straight_over(
                &mut data[off..off + 4],
                out_rgb[0],
                out_rgb[1],
                out_rgb[2],
                out_a * mask_cov,
            );
        }
    }
}

fn render_blob(
    pixmap: &mut Pixmap,
    values: &[[f32; 4]; VALUE_ROWS],
    area: Area,
    inv: Transform,
    bounds: DeviceBounds,
    mask: Option<&Mask>,
) {
    const MOST: usize = 6;

    let size_x = area.width;
    let size_y = area.height;
    let rect = values[0];
    let body_cx = rect[0] + rect[2] * 0.5;
    let body_cy = rect[1] + rect[3] * 0.5;
    let body_rect = ContinuousRect::new(rect[2] * 0.5, rect[3] * 0.5, values[1][0]);

    let count = (values[1][3] as i32).clamp(0, MOST as i32) as usize;
    let neck_reach = values[1][1];
    let gap_max = values[1][2].max(1e-4);

    // Precompute per-bud reach once (depends only on bud positions, not on pixel).
    let mut bud_k = [0.0_f32; MOST];
    for i in 0..count {
        let bud = values[4 + i];
        let mut apart = body_rect.distance(bud[0] - body_cx, bud[1] - body_cy);
        for j in 0..i {
            let earlier = values[4 + j];
            let dist = (bud[0] - earlier[0]).hypot(bud[1] - earlier[1]) - earlier[2];
            apart = apart.min(dist);
        }
        let sep = ((apart - bud[2]) / gap_max).clamp(0.0, 1.0);
        let tension = 1.0 - smoothstep(0.0, 1.0, sep);
        let elastic = tension * tension * (1.4 - 0.4 * tension);
        let reach = neck_reach * elastic * bud[3];
        bud_k[i] = reach * 0.92;
    }

    let bw = (bounds.x1 - bounds.x0) as usize;
    let bh = (bounds.y1 - bounds.y0) as usize;
    let gw = bw + 2;
    let gh = bh + 2;

    let mut body_dist = vec![0.0_f32; gw * gh];
    let mut union_dist = vec![0.0_f32; gw * gh];

    for gy in 0..gh {
        let py = (bounds.y0 + gy as i32 - 1) as f32 + 0.5;
        let row_offset = gy * gw;
        for gx in 0..gw {
            let px = (bounds.x0 + gx as i32 - 1) as f32 + 0.5;
            let (lx, ly) = inv.map(px, py);
            let p_x = lx - area.x;
            let p_y = ly - area.y;

            let fb = body_rect.distance(p_x - body_cx, p_y - body_cy);
            let mut d = fb;
            for i in 0..count {
                let bud = values[4 + i];
                let own = (p_x - bud[0]).hypot(p_y - bud[1]) - bud[2];
                d = liquid_union(d, own, bud_k[i]);
            }
            body_dist[row_offset + gx] = fb;
            union_dist[row_offset + gx] = d;
        }
    }

    let body_col = [values[2][0], values[2][1], values[2][2]];
    let dot_col = [values[3][0], values[3][1], values[3][2]];
    let light_len = (-0.45_f32).hypot(-0.89);
    let light = [-0.45 / light_len, -0.89 / light_len];
    let reach_denom = neck_reach.max(1e-4);

    let pix_width = pixmap.width() as usize;
    let mask_data = mask.map(Mask::data);
    let data = pixmap.data_mut();

    for ly_idx in 0..bh {
        let py_i = bounds.y0 as usize + ly_idx;
        let py = py_i as f32 + 0.5;
        let gy = ly_idx + 1;
        for lx_idx in 0..bw {
            let px_i = bounds.x0 as usize + lx_idx;
            let pixel_idx = py_i * pix_width + px_i;
            let mask_cov = match mask_data {
                Some(md) => {
                    let m = md[pixel_idx];
                    if m == 0 {
                        continue;
                    }
                    f32::from(m) / 255.0
                }
                None => 1.0,
            };

            let px = px_i as f32 + 0.5;
            let (lx, ly) = inv.map(px, py);
            let uv_x = (lx - area.x) / size_x;
            let uv_y = (ly - area.y) / size_y;
            if !(0.0..=1.0).contains(&uv_x) || !(0.0..=1.0).contains(&uv_y) {
                continue;
            }
            let p_x = uv_x * size_x;
            let p_y = uv_y * size_y;

            let gx = lx_idx + 1;
            let idx = gy * gw + gx;
            let from_body = body_dist[idx];
            let d = union_dist[idx];

            let fb_fw = 0.5 * (body_dist[idx + 1] - body_dist[idx - 1]).abs()
                + 0.5 * (body_dist[idx + gw] - body_dist[idx - gw]).abs();
            let d_dx = 0.5 * (union_dist[idx + 1] - union_dist[idx - 1]);
            let d_dy = 0.5 * (union_dist[idx + gw] - union_dist[idx - gw]);
            let d_fw = d_dx.abs() + d_dy.abs();

            let mut nearest = 1.0e5_f32;
            let mut nearest_opacity = 0.0_f32;
            let mut neck_opacity = 0.0_f32;
            let mut dots = 0.0_f32;

            for i in 0..count {
                let bud = values[4 + i];
                let dx = p_x - bud[0];
                let dy = p_y - bud[1];
                let dist = dx.hypot(dy);
                let own = dist - bud[2];

                let own_fw = if dist > 1e-6 {
                    let nx = dx / dist;
                    let ny = dy / dist;
                    (nx * inv.sx + ny * inv.ky).abs() + (nx * inv.kx + ny * inv.sy).abs()
                } else {
                    inv.sx.abs() + inv.sy.abs()
                };
                let own_aa = (own_fw * 0.75).clamp(0.35, 1.0);
                let own_cov = smoothstep(-own_aa, own_aa, -own);
                dots = dots.max(own_cov * bud[3]);

                neck_opacity =
                    neck_opacity.max(bud[3] * (1.0 - smoothstep(0.0, reach_denom, own)));

                if own < nearest {
                    nearest = own;
                    nearest_opacity = bud[3];
                }
            }

            neck_opacity = mix(
                nearest_opacity,
                neck_opacity,
                (nearest / reach_denom).clamp(0.0, 1.0),
            );

            let fb_aa = (fb_fw * 0.75).clamp(0.35, 1.0);
            let body_mask = smoothstep(-fb_aa, fb_aa, -from_body);
            let d_aa = (d_fw * 0.75).clamp(0.35, 1.0);
            let shape_mask = smoothstep(-d_aa, d_aa, -d);
            let neck = shape_mask * (1.0 - body_mask) * neck_opacity;
            let alpha = dots.max(neck);
            if alpha <= 0.0 {
                continue;
            }

            let mut far = 1.0_f32;
            if nearest > 0.0 {
                let near = from_body.max(0.0);
                far = near / (near + nearest).max(1e-4);
            }
            let blend = smoothstep(0.0, 1.0, far);
            let mut color = mix3(body_col, dot_col, blend);

            let grad_len = d_dx.hypot(d_dy).max(1e-5);
            let normal = [d_dx / grad_len, d_dy / grad_len];
            let lit = (normal[0] * light[0] + normal[1] * light[1]).max(0.0);
            let spec = lit * lit * lit;
            let bounce = (normal[0] * -light[0] + normal[1] * -light[1]).max(0.0) * 0.14;
            let inner_cover = smoothstep(-d_aa, d_aa, -(d + 1.15));
            let rim_band = shape_mask * (1.0 - inner_cover) * (1.0 - body_mask);
            let rim_glow = (0.045 + 0.075 * lit + 0.065 * spec + 0.02 * bounce) * rim_band;

            color = mix3(color, [1.0, 1.0, 1.0], rim_glow.clamp(0.0, 0.22));
            let dither = (ign(p_x, p_y) - 0.5) / 255.0;
            color = [
                (color[0] + dither).clamp(0.0, 1.0),
                (color[1] + dither).clamp(0.0, 1.0),
                (color[2] + dither).clamp(0.0, 1.0),
            ];

            let off = pixel_idx * 4;
            blend_straight_over(
                &mut data[off..off + 4],
                color[0],
                color[1],
                color[2],
                alpha * mask_cov,
            );
        }
    }
}

fn render_shadow(
    pixmap: &mut Pixmap,
    values: &[[f32; 4]; VALUE_ROWS],
    area: Area,
    inv: Transform,
    bounds: DeviceBounds,
    mask: Option<&Mask>,
) {
    let size_x = area.width;
    let size_y = area.height;
    let rect = values[0];
    let half_x = rect[2] * 0.5;
    let half_y = rect[3] * 0.5;
    let radius = values[1][0].min(half_x.min(half_y));
    let body = ContinuousRect::new(half_x, half_y, radius);

    let ambient_sigma = values[1][1].max(0.001);
    let drop_y = values[1][2];
    let contact_sigma = values[1][3].max(0.001);
    let ambient = values[2];
    let contact = values[3];
    let contact_drop_frac = values[4][0];

    let bw = (bounds.x1 - bounds.x0) as usize;
    let bh = (bounds.y1 - bounds.y0) as usize;
    let gw = bw + 2;
    let gh = bh + 2;

    let mut edge_dist = vec![0.0_f32; gw * gh];
    for gy in 0..gh {
        let py = (bounds.y0 + gy as i32 - 1) as f32 + 0.5;
        let row_offset = gy * gw;
        for gx in 0..gw {
            let px = (bounds.x0 + gx as i32 - 1) as f32 + 0.5;
            let (lx, ly) = inv.map(px, py);
            let p_x = (lx - area.x) - rect[0] - half_x;
            let p_y = (ly - area.y) - rect[1] - half_y;
            edge_dist[row_offset + gx] = body.distance(p_x, p_y);
        }
    }

    let pix_width = pixmap.width() as usize;
    let mask_data = mask.map(Mask::data);
    let data = pixmap.data_mut();

    for ly_idx in 0..bh {
        let py_i = bounds.y0 as usize + ly_idx;
        let py = py_i as f32 + 0.5;
        let gy = ly_idx + 1;
        for lx_idx in 0..bw {
            let px_i = bounds.x0 as usize + lx_idx;
            let pixel_idx = py_i * pix_width + px_i;
            let mask_cov = match mask_data {
                Some(md) => {
                    let m = md[pixel_idx];
                    if m == 0 {
                        continue;
                    }
                    f32::from(m) / 255.0
                }
                None => 1.0,
            };

            let px = px_i as f32 + 0.5;
            let (lx, ly) = inv.map(px, py);
            let uv_x = (lx - area.x) / size_x;
            let uv_y = (ly - area.y) / size_y;
            if !(0.0..=1.0).contains(&uv_x) || !(0.0..=1.0).contains(&uv_y) {
                continue;
            }

            let gx = lx_idx + 1;
            let idx = gy * gw + gx;
            let edge = edge_dist[idx];
            let fw = 0.5 * (edge_dist[idx + 1] - edge_dist[idx - 1]).abs()
                + 0.5 * (edge_dist[idx + gw] - edge_dist[idx - gw]).abs();
            let aa = (fw * 0.5).max(0.5);
            let outside = smoothstep(-aa, aa, edge);
            if outside <= 0.0 {
                continue;
            }

            let p_x = uv_x * size_x - rect[0] - half_x;
            let p_y = uv_y * size_y - rect[1] - half_y;
            let d_key = body.distance(p_x, p_y - drop_y);
            let a_amb = ambient[3] * outside * gaussian_tail(d_key / ambient_sigma);
            let c_dist = mix(edge, d_key, contact_drop_frac);
            let a_con = contact[3] * outside * gaussian_tail(c_dist / contact_sigma);

            let raw_alpha = a_con + a_amb * (1.0 - a_con);
            let rgb = mix3(
                [ambient[0], ambient[1], ambient[2]],
                [contact[0], contact[1], contact[2]],
                a_con / raw_alpha.max(1e-5),
            );
            let dither = if raw_alpha > 0.001 {
                (ign(uv_x * size_x, uv_y * size_y) - 0.5) / 255.0
            } else {
                0.0
            };
            let alpha = (raw_alpha + dither).clamp(0.0, 1.0);
            if alpha <= 0.0 {
                continue;
            }

            let off = pixel_idx * 4;
            blend_straight_over(
                &mut data[off..off + 4],
                rgb[0],
                rgb[1],
                rgb[2],
                alpha * mask_cov,
            );
        }
    }
}
