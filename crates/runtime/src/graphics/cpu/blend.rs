// Blends a premultiplied RGBA8 source pixel (channels in 0..=255) over a premultiplied RGBA8 destination pixel.
#[inline]
pub(super) fn source_over_premul(dst: &mut [u8], sr: u32, sg: u32, sb: u32, sa: u32) {
    if sa == 0 {
        return;
    }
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

// Blends a straight (non-premultiplied) RGBA float color over a premultiplied RGBA8 pixel.
#[inline]
pub(super) fn source_over_straight(dst: &mut [u8], r: f32, g: f32, b: f32, a: f32) {
    let a = a.clamp(0.0, 1.0);
    if a <= 0.0 {
        return;
    }
    let sr = (r.clamp(0.0, 1.0) * a * 255.0 + 0.5) as u32;
    let sg = (g.clamp(0.0, 1.0) * a * 255.0 + 0.5) as u32;
    let sb = (b.clamp(0.0, 1.0) * a * 255.0 + 0.5) as u32;
    let sa = (a * 255.0 + 0.5) as u32;
    source_over_premul(dst, sr, sg, sb, sa);
}
