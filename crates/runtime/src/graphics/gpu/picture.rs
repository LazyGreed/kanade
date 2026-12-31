use std::borrow::Cow;

use vello::wgpu::{
    Device, Extent3d, Origin3d, Queue, TexelCopyBufferLayout, TexelCopyTextureInfo, Texture,
    TextureAspect, TextureDescriptor, TextureDimension, TextureFormat, TextureUsages,
};

use crate::graphics::image::Bitmap;

/*
 * an image as a gpu texture with every smaller size prepared too, so a big
 * icon shrunk into a small slot still looks smooth; colors are premultiplied,
 * which keeps soft edges from picking up dark fringes when they blend
 */
pub fn upload(device: &Device, queue: &Queue, image: &Bitmap, mipmaps: bool) -> Texture {
    let base_width = image.width();
    let base_height = image.height();
    let mip_level_count = if mipmaps {
        mip_count(base_width, base_height)
    } else {
        1
    };

    let texture = device.create_texture(&TextureDescriptor {
        label: None,
        size: Extent3d {
            width: base_width,
            height: base_height,
            depth_or_array_layers: 1,
        },
        mip_level_count,
        sample_count: 1,
        dimension: TextureDimension::D2,
        format: TextureFormat::Rgba8Unorm,
        usage: TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
        view_formats: &[],
    });

    let write_level = |level: u32, pixels: &[u8], width: u32, height: u32| {
        let target = TexelCopyTextureInfo {
            texture: &texture,
            mip_level: level,
            origin: Origin3d::ZERO,
            aspect: TextureAspect::All,
        };

        let layout = TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(width * 4),
            rows_per_image: Some(height),
        };

        let extent = Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        };

        queue.write_texture(target, pixels, layout, extent);
    };

    let first = premultiplied(image);
    write_level(0, &first, base_width, base_height);

    // Generate and upload one mip level at a time so only adjacent levels stay live in RAM.
    if mipmaps {
        let mut current = first;
        let mut width = base_width;
        let mut height = base_height;
        let mut level = 1;

        while width > 1 || height > 1 {
            let next = halve(&current, width, height);
            width = (width / 2).max(1);
            height = (height / 2).max(1);
            write_level(level, &next, width, height);
            current = Cow::Owned(next);
            level += 1;
        }
    }

    texture
}

fn mip_count(mut width: u32, mut height: u32) -> u32 {
    let mut levels = 1;
    while width > 1 || height > 1 {
        width = (width / 2).max(1);
        height = (height / 2).max(1);
        levels += 1;
    }
    levels
}

fn is_opaque(pixels: &[u8]) -> bool {
    pixels
        .as_chunks::<4>()
        .0
        .iter()
        .all(|pixel| pixel[3] == 255)
}

fn premultiplied(image: &Bitmap) -> Cow<'_, [u8]> {
    if is_opaque(&image.pixels) {
        return Cow::Borrowed(&image.pixels);
    }

    let mut pixels = image.pixels.to_vec();

    for pixel in pixels.as_chunks_mut::<4>().0 {
        let alpha = u16::from(pixel[3]);
        if alpha == 255 {
            continue;
        }
        if alpha == 0 {
            pixel[0] = 0;
            pixel[1] = 0;
            pixel[2] = 0;
            continue;
        }

        for channel in &mut pixel[..3] {
            *channel = (u16::from(*channel) * alpha / 255) as u8;
        }
    }

    Cow::Owned(pixels)
}

// each pixel of the half size image is the average of the two by two it covers; on an odd side the
// last one covers three, so no column or row of the image is left out
pub(super) fn halve(pixels: &[u8], width: u32, height: u32) -> Vec<u8> {
    let half_width = (width / 2).max(1);
    let half_height = (height / 2).max(1);
    let stride = width as usize * 4;
    let out_stride = half_width as usize * 4;

    let mut half = vec![0u8; (half_width * half_height * 4) as usize];
    let pair_cols = if width >= 2 {
        (width / 2).saturating_sub(u32::from(width % 2 == 1))
    } else {
        0
    };
    let pair_rows = if height >= 2 {
        (height / 2).saturating_sub(u32::from(height % 2 == 1))
    } else {
        0
    };

    for y in 0..pair_rows {
        let row0 = &pixels[(y as usize * 2) * stride..][..stride];
        let row1 = &pixels[(y as usize * 2 + 1) * stride..][..stride];
        let out_row = &mut half[y as usize * out_stride..][..out_stride];

        for x in 0..pair_cols as usize {
            let src = x * 8;
            let dst = x * 4;
            let p00 = &row0[src..src + 4];
            let p01 = &row0[src + 4..src + 8];
            let p10 = &row1[src..src + 4];
            let p11 = &row1[src + 4..src + 8];
            // Truncating average matches the edge path and preserves exact 2x2 output.
            out_row[dst] =
                ((u32::from(p00[0]) + u32::from(p01[0]) + u32::from(p10[0]) + u32::from(p11[0]))
                    >> 2) as u8;
            out_row[dst + 1] =
                ((u32::from(p00[1]) + u32::from(p01[1]) + u32::from(p10[1]) + u32::from(p11[1]))
                    >> 2) as u8;
            out_row[dst + 2] =
                ((u32::from(p00[2]) + u32::from(p01[2]) + u32::from(p10[2]) + u32::from(p11[2]))
                    >> 2) as u8;
            out_row[dst + 3] =
                ((u32::from(p00[3]) + u32::from(p01[3]) + u32::from(p10[3]) + u32::from(p11[3]))
                    >> 2) as u8;
        }

        if pair_cols < half_width {
            let rows = (y * 2)..=(y * 2 + 1);
            let columns = covered(half_width - 1, half_width, width);
            let dst = (half_width as usize - 1) * 4;
            out_row[dst..dst + 4]
                .copy_from_slice(&average_box(pixels, width, rows, columns));
        }
    }

    for y in pair_rows..half_height {
        let rows = covered(y, half_height, height);
        let out_row = &mut half[y as usize * out_stride..][..out_stride];
        for x in 0..half_width {
            let columns = covered(x, half_width, width);
            let dst = x as usize * 4;
            out_row[dst..dst + 4]
                .copy_from_slice(&average_box(pixels, width, rows.clone(), columns));
        }
    }

    half
}

fn average_box(
    pixels: &[u8],
    width: u32,
    rows: std::ops::RangeInclusive<u32>,
    columns: std::ops::RangeInclusive<u32>,
) -> [u8; 4] {
    let mut total = [0u32; 4];
    let mut count = 0u32;
    let stride = width as usize * 4;

    for source_y in rows {
        let row = &pixels[source_y as usize * stride..];
        for source_x in columns.clone() {
            let start = source_x as usize * 4;
            total[0] += u32::from(row[start]);
            total[1] += u32::from(row[start + 1]);
            total[2] += u32::from(row[start + 2]);
            total[3] += u32::from(row[start + 3]);
            count += 1;
        }
    }

    total.map(|sum| (sum / count) as u8)
}

// the source pixels along one side that the `at`th of `half` pixels covers, out of `side`
fn covered(at: u32, half: u32, side: u32) -> std::ops::RangeInclusive<u32> {
    let first = (at * 2).min(side - 1);
    let last = if at + 1 == half && side % 2 == 1 {
        at * 2 + 2
    } else {
        at * 2 + 1
    };

    first..=last.min(side - 1)
}

#[cfg(test)]
mod tests {
    use super::{halve, mip_count, premultiplied};
    use crate::graphics::image::Bitmap;
    use std::borrow::Cow;

    #[test]
    fn an_odd_side_keeps_its_last_pixel_in_the_average() {
        // three columns, one row: 0, 0, 255 in the red channel
        let pixels = [0, 0, 0, 255, 0, 0, 0, 255, 255, 0, 0, 255];

        assert_eq!(halve(&pixels, 3, 1), [85, 0, 0, 255]);
    }

    #[test]
    fn an_even_side_averages_each_two() {
        let pixels = [0, 0, 0, 255, 100, 0, 0, 255, 200, 0, 0, 255, 255, 0, 0, 255];

        assert_eq!(halve(&pixels, 4, 1), [50, 0, 0, 255, 227, 0, 0, 255]);
    }

    #[test]
    fn opaque_premultiply_borrows_and_translucent_multiplies() {
        let opaque = Bitmap::from_rgba(2, 1, vec![120, 60, 30, 255, 255, 0, 128, 255]);
        let out = premultiplied(&opaque);
        assert!(matches!(out, Cow::Borrowed(_)));
        assert_eq!(out.as_ref(), opaque.pixels.as_slice());

        let translucent = Bitmap::from_rgba(
            3,
            1,
            vec![200, 100, 50, 0, 200, 100, 50, 128, 120, 60, 30, 255],
        );
        let out = premultiplied(&translucent);
        assert!(matches!(out, Cow::Owned(_)));
        assert_eq!(
            out.as_ref(),
            &[0, 0, 0, 0, 100, 50, 25, 128, 120, 60, 30, 255]
        );
    }

    #[test]
    fn halve_handles_2d_even_odd_and_tiny_dimensions() {
        assert_eq!(halve(&[10, 20, 30, 40], 1, 1), [10, 20, 30, 40]);
        assert_eq!(
            halve(&[10, 20, 30, 255, 30, 40, 50, 255], 2, 1),
            [20, 30, 40, 255]
        );
        assert_eq!(
            halve(&[10, 20, 30, 255, 30, 40, 50, 255], 1, 2),
            [20, 30, 40, 255]
        );
        // 4x2 fast path
        let even = [
            0, 0, 0, 255, 40, 80, 120, 255, 200, 200, 200, 128, 200, 200, 200, 128,
            80, 40, 0, 255, 120, 120, 120, 255, 0, 0, 0, 0, 0, 0, 0, 0,
        ];
        assert_eq!(
            halve(&even, 4, 2),
            [60, 60, 60, 255, 100, 100, 100, 64]
        );
        // 3x3 covers the extra column and row without dropping edge pixels
        let odd: Vec<u8> = (0u8..9).flat_map(|i| [i * 10, 0, 0, 255]).collect();
        assert_eq!(halve(&odd, 3, 3), [40, 0, 0, 255]);
        assert_eq!(mip_count(1, 1), 1);
        assert_eq!(mip_count(4, 2), 3);
        assert_eq!(mip_count(6016, 4016), 13);
    }
}
