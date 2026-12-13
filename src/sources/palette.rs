//! Sample the accent and a square cover together on the media follower.

use std::path::Path;
use std::sync::{Arc, Mutex};

use base64::{Engine, engine::general_purpose::STANDARD};
use kanade_lock::Picture;
use kanade_runtime::MutexExt;

use super::{playback, wallpaper};

mod median_cut;
mod sample;

#[derive(Clone, Default)]
pub(super) struct Artwork {
    pub accent: Option<(u8, u8, u8)>,
    pub cover: Option<Arc<Picture>>,
}

const JPEG: &str = "data:image/jpeg;base64,";
const MAX_DATA: usize = 4 * 1024 * 1024;

// MPV can supply the JPEG itself. Check dimensions before allocating the decoded pixels.
fn jpeg(data: &str) -> Option<(u32, u32, Vec<u8>)> {
    let bytes = STANDARD.decode(data).ok()?;
    let mut decoder = zune_jpeg::JpegDecoder::new(std::io::Cursor::new(bytes));
    decoder.decode_headers().ok()?;
    let (width, height) = decoder.dimensions()?;
    if width.checked_mul(height)? > 4096 * 4096 {
        return None;
    }
    let rgb = decoder.decode().ok()?;
    let channels = decoder.output_colorspace()?.num_components();
    let mut rgba = Vec::with_capacity(width * height * 4);
    for pixel in rgb.chunks_exact(channels) {
        rgba.extend_from_slice(&match pixel {
            &[r, g, b] => [r, g, b, 255],
            &[y] => [y, y, y, 255],
            _ => return None,
        });
    }
    Some((width as u32, height as u32, rgba))
}

struct Cached {
    key: String,
    modified: Option<std::time::SystemTime>,
    art: Artwork,
}

// The active player and the one selected on the Media Surface can alternate on every poll.
#[derive(Default)]
struct Covers([Option<Cached>; 2]);

impl Covers {
    fn artwork(&mut self, url: &str, path: Option<&str>) -> Artwork {
        let data = url.strip_prefix(JPEG).filter(|data| data.len() <= MAX_DATA);
        if path.is_none() && data.is_none() {
            return Artwork::default();
        }
        let modified = path.and_then(|path| std::fs::metadata(path).ok()?.modified().ok());
        // Compare borrowed keys, copying even a large data URL only on a miss.
        if let Some(i) = self
            .0
            .iter()
            .position(|entry| entry.as_ref().is_some_and(|cached| cached.key == url))
        {
            self.0.swap(0, i);
            if let Some(cached) = &self.0[0]
                && cached.modified == modified
            {
                return cached.art.clone();
            }
            self.0[0] = None;
        }
        let decoded = match path {
            Some(path) if Path::new(path).is_file() => wallpaper::decoded(Path::new(path), 256.0),
            _ => data.and_then(jpeg),
        };
        let art = match decoded {
            Some((width, height, rgba)) => {
                let colors = median_cut::quantize(sample::pixels(width, height, &rgba), 8);
                Artwork {
                    accent: playback::accent(&colors).map(|c| (c.red(), c.green(), c.blue())),
                    cover: thumbnail(width, height, &rgba).map(Arc::new),
                }
            }
            // A local cover may still be written. Only cache failures for immutable data URLs.
            None if data.is_some() => Artwork::default(),
            None => return Artwork::default(),
        };
        if self.0[0].is_some() {
            self.0.swap(0, 1);
        }
        self.0[0] = Some(Cached {
            key: url.to_owned(),
            modified,
            art: art.clone(),
        });
        art
    }
}

pub(super) fn artwork(url: &str, path: Option<&str>) -> Artwork {
    static COVERS: Mutex<Covers> = Mutex::new(Covers([None, None]));
    COVERS.locked().artwork(url, path)
}

fn thumbnail(width: u32, height: u32, pixels: &[u8]) -> Option<Picture> {
    let crop = width.min(height);
    if crop == 0 || pixels.len() != width as usize * height as usize * 4 {
        return None;
    }
    let side = crop.min(160);
    let mut rgba = Vec::with_capacity((side * side * 4) as usize);
    let sample = |i: u32, extent: u32| (extent - crop) / 2 + (2 * i + 1) * crop / (2 * side);
    for y in 0..side {
        for x in 0..side {
            let offset = ((sample(y, height) * width + sample(x, width)) * 4) as usize;
            rgba.extend_from_slice(&pixels[offset..offset + 4]);
        }
    }
    Some(Picture {
        width: side,
        height: side,
        rgba,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    // Two red pixels across and down.
    const RED: &str = "data:image/jpeg;base64,/9j/4AAQSkZJRgABAQAAAQABAAD/2wBDAAUDBAQEAwUEBAQFBQUGBwwIBwcHBw8LCwkMEQ8SEhEPERETFhwXExQaFRERGCEYGh0dHx8fExciJCIeJBweHx7/2wBDAQUFBQcGBw4ICA4eFBEUHh4eHh4eHh4eHh4eHh4eHh4eHh4eHh4eHh4eHh4eHh4eHh4eHh4eHh4eHh4eHh4eHh7/wAARCAACAAIDASIAAhEBAxEB/8QAFQABAQAAAAAAAAAAAAAAAAAAAAf/xAAUEAEAAAAAAAAAAAAAAAAAAAAA/8QAFQEBAQAAAAAAAAAAAAAAAAAABwj/xAAUEQEAAAAAAAAAAAAAAAAAAAAA/9oADAMBAAIRAxEAPwCWADpZb//Z";

    #[test]
    fn lock_art_decodes_an_embedded_jpeg() {
        let cover = artwork(RED, None).cover.unwrap();
        assert_eq!((cover.width, cover.height), (2, 2));
        assert!(cover.rgba[0] > 240 && cover.rgba[1] < 10 && cover.rgba[3] == 255);
    }

    #[test]
    fn lock_art_keeps_both_players_and_evicts_the_least_recent_cover() {
        let mut cache = Covers::default();
        // Distinct JPEG URLs with trailing bytes after the end marker.
        let second = format!("{RED}AAAA");
        let third = format!("{RED}BBBB");
        let mut read = |url| cache.artwork(url, None).cover.unwrap();
        let a = read(RED);
        let b = read(&second);
        for _ in 0..3 {
            assert!(Arc::ptr_eq(&a, &read(RED)));
            assert!(Arc::ptr_eq(&b, &read(&second)));
        }
        read(&third);
        assert!(Arc::ptr_eq(&b, &read(&second)));
        assert!(!Arc::ptr_eq(&a, &read(RED)));
    }

    #[test]
    fn lock_art_ignores_remote_oversized_and_corrupt_sources() {
        for url in [
            "https://example.org/art.jpg",
            "data:image/jpeg;base64,XXXX",
            &format!("{JPEG}{}", "A".repeat(MAX_DATA + 1)),
        ] {
            assert!(artwork(url, None).cover.is_none());
        }
        let cover = thumbnail(400, 200, &vec![255; 400 * 200 * 4]).unwrap();
        assert_eq!(
            (cover.width, cover.height, cover.rgba.len()),
            (160, 160, 160 * 160 * 4)
        );
    }
}
