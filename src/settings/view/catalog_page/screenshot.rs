//! Only the local catalog namespace and ID select a picture. TOML never supplies a path.

use super::{Entry, Source};
use kanade_runtime::Bitmap;
use rustix::fs::{Mode, OFlags, open, openat};
use std::fs::File;
use std::io::{Cursor, Read};
use std::os::unix::fs::MetadataExt;
use std::path::Path;

const MAX_BYTES: u64 = 8 << 20;
const MAX_PIXELS: u64 = 8 << 20;
const DIRECTORY: &str = "marketplace-previews";

pub(super) fn load(base: &Path, entry: &Entry) -> Option<Bitmap> {
    if !base.is_absolute()
        || !entry.can_preview()
        || entry.id.starts_with('.')
        || !crate::sources::live::valid_id(&entry.id)
    {
        return None;
    }
    let source = match entry.source {
        Source::Bundled => "bundled",
        Source::Installed => "installed",
        Source::Plugin => return None,
    };
    let name = format!("{source}-{}.png", entry.id);
    let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let directory = flags | OFlags::DIRECTORY;
    let uid = rustix::process::geteuid().as_raw();
    let mut dir = File::from(open(base, directory, Mode::empty()).ok()?);
    for (component, forbidden) in [("kanade", 0o022), (DIRECTORY, 0o077)] {
        dir = File::from(openat(&dir, component, directory, Mode::empty()).ok()?);
        let meta = dir.metadata().ok()?;
        if meta.uid() != uid || meta.mode() & forbidden != 0 {
            return None;
        }
    }
    let flags = flags | OFlags::NONBLOCK | OFlags::NOCTTY;
    let file = File::from(openat(&dir, name.as_str(), flags, Mode::empty()).ok()?);
    let meta = file.metadata().ok()?;
    if !meta.is_file() || meta.uid() != uid || meta.mode() & 0o077 != 0 || meta.len() > MAX_BYTES {
        return None;
    }
    let mut bytes = Vec::new();
    file.take(MAX_BYTES + 1).read_to_end(&mut bytes).ok()?;
    if bytes.len() as u64 > MAX_BYTES {
        return None;
    }
    decode(&bytes)
}

fn fits(width: u32, height: u32) -> bool {
    (1..=4096).contains(&width)
        && (1..=4096).contains(&height)
        && u64::from(width) * u64::from(height) <= MAX_PIXELS
}

fn decode(bytes: &[u8]) -> Option<Bitmap> {
    let mut decoder = png::Decoder::new(Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let header = decoder.read_header_info().ok()?;
    let (width, height) = (header.width, header.height);
    if !fits(width, height) {
        return None;
    }
    let mut reader = decoder.read_info().ok()?;
    if reader.info().animation_control.is_some() {
        return None;
    }
    let mut pixels = vec![0; reader.output_buffer_size()?];
    let frame = reader.next_frame(&mut pixels).ok()?;
    reader.finish().ok()?;
    let rgba = match frame.color_type {
        png::ColorType::Rgba => pixels,
        png::ColorType::Rgb => pixels
            .as_chunks::<3>()
            .0
            .iter()
            .flat_map(|p| [p[0], p[1], p[2], 255])
            .collect(),
        _ => return None,
    };
    Some(Bitmap::from_rgba(width, height, rgba))
}

#[cfg(test)]
mod tests {
    use super::super::{Palette, Preview, Settings, parse};
    use super::*;
    use std::fs::{self, DirBuilder, OpenOptions};
    use std::io::Write;
    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt, symlink};

    fn png(width: u32, height: u32, data: &[u8]) -> Vec<u8> {
        let mut bytes = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut bytes, width, height);
            encoder.set_color(png::ColorType::Rgb);
            encoder.set_depth(png::BitDepth::Eight);
            let mut writer = encoder.write_header().unwrap();
            writer.write_image_data(data).unwrap();
        }
        bytes
    }

    #[test]
    fn rejects_invalid_truncated_and_oversized_pngs() {
        assert!(decode(b"<svg/>").is_none());
        let image = png(1, 1, &[1, 2, 3]);
        assert!(decode(&image[..image.len() - 12]).is_none());
        assert!(decode(&png(4097, 1, &[0; 4097 * 3])).is_none());
        assert!(fits(4096, 2048));
        assert!(!fits(4096, 2049));
    }

    #[test]
    fn private_screenshots_are_optional_and_scoped_to_the_source() {
        let base =
            std::env::temp_dir().join(format!("kanade-market-preview-{}", std::process::id()));
        DirBuilder::new().mode(0o700).create(&base).unwrap();
        let dir = base.join("kanade").join(DIRECTORY);
        DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&dir)
            .unwrap();
        let path = dir.join("installed-study.png");
        let mut file = OpenOptions::new()
            .create_new(true)
            .write(true)
            .mode(0o600)
            .open(&path)
            .unwrap();
        file.write_all(&png(1, 1, &[21, 42, 63])).unwrap();
        let mut entry = parse(Source::Installed, "study\twidget pack")
            .unwrap()
            .remove(0);
        let settings = Settings::default();
        let roles = Palette::notebook(crate::look::Tone::Dark);
        let rows = |entry: &Entry| {
            Preview::load(
                entry,
                include_str!("../../../../examples/community/study.toml"),
                Some(&base),
            )
            .unwrap()
            .render(&settings, &roles)
            .len()
        };
        assert_eq!(
            load(&base, &entry).unwrap().pixels.as_slice(),
            &[21, 42, 63, 255]
        );
        assert_eq!(rows(&entry), 5);
        entry.source = Source::Bundled;
        assert_eq!(rows(&entry), 3);
        symlink(&path, dir.join("bundled-study.png")).unwrap();
        assert_eq!(rows(&entry), 3);
        let theme = parse(Source::Bundled, "dusk\ttheme").unwrap().remove(0);
        fs::copy(&path, dir.join("bundled-dusk.png")).unwrap();
        assert!(load(&base, &theme).is_some());
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(load(&base, &theme).is_none());
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
        entry.source = Source::Installed;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        assert_eq!(rows(&entry), 3);
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
        file.set_len(MAX_BYTES + 1).unwrap();
        assert_eq!(rows(&entry), 3);
        fs::write(&path, b"broken").unwrap();
        assert_eq!(rows(&entry), 3);
        fs::remove_dir_all(base).unwrap();
    }
}
