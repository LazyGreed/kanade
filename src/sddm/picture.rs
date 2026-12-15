//! Backdrop sizing, decoding, blur/dim processing, and PNG encoding for SDDM.

use std::fs;
use std::path::Path;

use kanade_lock::Picture;

use super::class;
use crate::sources::json::Json;
use crate::sources::{niri, wallpaper};

// the most bytes the picture is, so the login screen's memory and the disk stay small
pub(super) const MOST_BYTES: usize = 16 << 20;

// a smaller picture, by this fraction of each side, when the one at the screen's size is over
const SHRINK: f32 = 0.75;
const TRIES: u32 = 4;

// the size when niri does not say
const FALLBACK: (u32, u32) = (1920, 1080);

// ---- the picture

// the size of the largest output niri says, else a 1080p one
pub(super) fn largest_output() -> (u32, u32) {
    niri::ask("\"Outputs\"")
        .ok()
        .and_then(|reply| largest(&reply))
        .unwrap_or(FALLBACK)
}

// the current mode of the output with the most pixels
pub(super) fn largest(reply: &Json) -> Option<(u32, u32)> {
    reply
        .get("Outputs")?
        .as_object()?
        .values()
        .filter_map(|output| {
            let mode = output
                .get("modes")?
                .get(usize::try_from(output.get("current_mode")?.as_u64()?).ok()?)?;
            let side = |key| mode.get(key)?.as_u64().and_then(|n| u32::try_from(n).ok());

            Some((side("width")?, side("height")?))
        })
        .filter(|&(width, height)| width > 0 && height > 0)
        .max_by_key(|&(width, height)| u64::from(width) * u64::from(height))
}

// an 8-bit RGB png of `picture`, which is opaque
pub(super) fn encode(picture: &Picture) -> Result<Vec<u8>, String> {
    let rgb: Vec<u8> = picture
        .rgba
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|&[red, green, blue, _]| [red, green, blue])
        .collect();
    let mut bytes = Vec::new();

    let mut encoder = png::Encoder::new(&mut bytes, picture.width, picture.height);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_compression(png::Compression::High);

    encoder
        .write_header()
        .and_then(|mut writer| writer.write_image_data(&rgb))
        .map_err(|error| format!("cannot encode the picture: {error}"))?;

    Ok(bytes)
}

/*
 * decode the source as the lock screen does, cover `size`, blur and dim it, then re-encode without
 * source metadata; shrink until under `MOST_BYTES`. Follow source links to regular files; writes
 * refuse links.
 */
pub(super) fn backdrop(
    source: &Path,
    size: (u32, u32),
    blur: u32,
    dim: u32,
) -> Result<Vec<u8>, String> {
    let named = class::plain(&source.display().to_string());
    let source = &fs::canonicalize(source).map_err(|error| format!("{named}: {error}"))?;
    let meta = fs::metadata(source).map_err(|error| format!("{named}: {error}"))?;

    if !meta.is_file() {
        return Err(format!("{named} is not a file"));
    }

    let (width, height) = size;
    let (decoded_width, decoded_height, rgba) =
        wallpaper::decoded(source, width.max(height) as f32).ok_or_else(|| {
            format!("{named}: not a png, jpeg, webp, gif or svg that Kanade decodes")
        })?;
    let original = Picture {
        width: decoded_width,
        height: decoded_height,
        rgba,
    };

    let mut scale = 1.0;
    for _ in 0..TRIES {
        let at = (
            ((width as f32 * scale) as u32).max(1),
            ((height as f32 * scale) as u32).max(1),
        );
        let shown = original
            .backdrop(at, (blur as f32 * scale) as u32, dim as f32 / 100.0)
            .ok_or_else(|| format!("{named}: no picture to draw"))?;
        let bytes = encode(&shown)?;

        if bytes.len() <= MOST_BYTES {
            return Ok(bytes);
        }

        scale *= SHRINK;
    }

    Err(format!(
        "{named}: still over {} MiB at {}% of the screen's size ({}% smaller each side, {} times)",
        MOST_BYTES >> 20,
        (SHRINK.powi(TRIES as i32) * 100.0).round() as u32,
        ((1.0 - SHRINK) * 100.0).round() as u32,
        TRIES
    ))
}
