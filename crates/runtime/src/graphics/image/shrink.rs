use std::sync::Arc;

use super::Bitmap;

/*
 * scales the image down until it only just covers width by height, each
 * new pixel the average of the pixels it stands for; an image already that
 * small is left as it is
 */
pub fn to_cover(image: Bitmap, width: u32, height: u32) -> Bitmap {
    let scale_x = width as f32 / image.width as f32;
    let scale_y = height as f32 / image.height as f32;

    let scale = f32::max(scale_x, scale_y);

    if scale >= 1.0 {
        return image;
    }

    let new_width = ((image.width as f32 * scale).ceil() as u32).max(1);
    let new_height = ((image.height as f32 * scale).ceil() as u32).max(1);
    let src_width = image.width as usize;
    let stride = src_width * 4;
    let out_stride = new_width as usize * 4;

    // Precompute horizontal source spans once instead of dividing per output pixel.
    let x_spans: Vec<(usize, usize)> = (0..new_width)
        .map(|x| {
            let left = (x * image.width / new_width) as usize;
            let right = ((x + 1) * image.width / new_width).max(left as u32 + 1) as usize;
            (left * 4, right * 4)
        })
        .collect();

    let mut pixels = vec![0u8; out_stride * new_height as usize];

    for y in 0..new_height {
        let top = (y * image.height / new_height) as usize;
        let bottom = ((y + 1) * image.height / new_height).max(top as u32 + 1) as usize;
        let row_count = (bottom - top) as u32;
        let out_row = &mut pixels[y as usize * out_stride..][..out_stride];

        for (x, &(left_byte, right_byte)) in x_spans.iter().enumerate() {
            let col_count = ((right_byte - left_byte) / 4) as u32;
            let count = col_count * row_count;
            let (mut r, mut g, mut b, mut a) = (0u32, 0u32, 0u32, 0u32);

            for sy in top..bottom {
                let row = &image.pixels[sy * stride + left_byte..sy * stride + right_byte];
                for px in row.as_chunks::<4>().0 {
                    r += u32::from(px[0]);
                    g += u32::from(px[1]);
                    b += u32::from(px[2]);
                    a += u32::from(px[3]);
                }
            }

            let dst = x * 4;
            out_row[dst] = (r / count) as u8;
            out_row[dst + 1] = (g / count) as u8;
            out_row[dst + 2] = (b / count) as u8;
            out_row[dst + 3] = (a / count) as u8;
        }
    }

    Bitmap {
        width: new_width,
        height: new_height,
        pixels: Arc::new(pixels),
    }
}

#[cfg(test)]
mod tests {
    use super::to_cover;
    use crate::graphics::image::Bitmap;

    #[test]
    fn to_cover_matches_box_average_handles_alpha_and_keeps_small_images() {
        let small = Bitmap::from_rgba(10, 10, vec![120; 10 * 10 * 4]);
        let kept = to_cover(small, 20, 20);
        assert_eq!((kept.width(), kept.height()), (10, 10));

        // 4x2 -> 2x1 exact 2x2 average including alpha
        let pixels = vec![
            0, 0, 0, 255, 40, 80, 120, 255, 200, 100, 50, 0, 200, 100, 50, 128,
            80, 40, 0, 255, 120, 120, 120, 255, 0, 100, 50, 0, 0, 100, 50, 128,
        ];
        let out = to_cover(Bitmap::from_rgba(4, 2, pixels), 2, 1);
        assert_eq!((out.width(), out.height()), (2, 1));
        assert_eq!(out.pixels.as_slice(), &[60, 60, 60, 255, 100, 100, 50, 64]);

        // Aspect crop: 40x20 covering 10x10 scales by 0.5 -> 20x10
        let wide = Bitmap::from_rgba(40, 20, vec![200; 40 * 20 * 4]);
        let out = to_cover(wide, 10, 10);
        assert_eq!((out.width(), out.height()), (20, 10));
        assert!(out.pixels.iter().all(|&b| b == 200));
    }
}
