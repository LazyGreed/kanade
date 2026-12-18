use std::io::Cursor;
use std::sync::{Arc, LazyLock, Mutex, mpsc};

use kanade_runtime::{Bitmap, MutexExt, service::Service};

use super::{Content, Entry, clipboard};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Edit {
    Original,
    Rotate,
    Mirror,
    Gray,
}

impl Edit {
    pub(super) const ALL: [Self; 4] = [Self::Original, Self::Rotate, Self::Mirror, Self::Gray];
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Original => "Original",
            Self::Rotate => "Rotate 90°",
            Self::Mirror => "Mirror",
            Self::Gray => "Grayscale",
        }
    }
    pub(super) fn cycle(self, forward: bool) -> Self {
        let i = Self::ALL.iter().position(|&mode| mode == self).unwrap_or(0);
        Self::ALL[(i + if forward { 1 } else { Self::ALL.len() - 1 }) % Self::ALL.len()]
    }
}

pub(super) fn supported(entry: &Entry) -> bool {
    matches!(&entry.content, Content::Image {mime,..} if mime.eq_ignore_ascii_case("image/png"))
}

#[derive(Clone)]
pub(super) struct Output {
    pub bitmap: Arc<Bitmap>,
    pub content: Content,
}

type Result = std::result::Result<Output, &'static str>;
const INVALID: &str = "Cannot read this PNG";
const FAILED: &str = "Cannot create PNG";

fn render(bytes: &[u8], mode: Edit, limit: usize) -> Result {
    let mut decoder = png::Decoder::new(Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    decoder.set_ignore_text_chunk(true);
    decoder.set_ignore_iccp_chunk(true);
    let mut reader = decoder.read_info().map_err(|_| INVALID)?;
    let info = reader.info();
    if info.animation_control.is_some() {
        return Err("Animated PNGs cannot be edited");
    }
    let (w, h) = (info.width as usize, info.height as usize);
    if w > 8192 || h > 8192 || w * h > 8_388_608 {
        return Err("PNG exceeds the edit size limit");
    }
    let mut pixels = vec![0; reader.output_buffer_size().ok_or(INVALID)?];
    let frame = reader.next_frame(&mut pixels).map_err(|_| INVALID)?;
    reader.finish().map_err(|_| INVALID)?;
    let channels = frame.color_type.samples();
    if frame.buffer_size() != w * h * channels {
        return Err(INVALID);
    }
    pixels.truncate(frame.buffer_size());
    let mut rgba = vec![0; w * h * 4];
    for (index, pixel) in pixels.chunks_exact(channels).enumerate() {
        let [r, g, b, a] = match *pixel {
            [r, g, b, a] => [r, g, b, a],
            [r, g, b] => [r, g, b, 255],
            [v, a] => [v, v, v, a],
            [v] => [v, v, v, 255],
            _ => return Err(INVALID),
        };
        let (x, y) = (index % w, index / w);
        let dest = match mode {
            Edit::Rotate => x * h + (h - 1 - y),
            Edit::Mirror => y * w + (w - 1 - x),
            Edit::Gray => index,
            Edit::Original => return Err(FAILED),
        };
        let color = if a == 0 {
            [0; 4]
        } else if mode == Edit::Gray {
            let gray =
                ((77 * u32::from(r) + 150 * u32::from(g) + 29 * u32::from(b) + 128) >> 8) as u8;
            [gray, gray, gray, a]
        } else {
            [r, g, b, a]
        };
        rgba[4 * dest..4 * dest + 4].copy_from_slice(&color);
    }
    let (w, h) = if mode == Edit::Rotate {
        (h as u32, w as u32)
    } else {
        (w as u32, h as u32)
    };
    let mut bytes = Vec::new();
    let mut encoder = png::Encoder::new(&mut bytes, w, h);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_compression(png::Compression::Fast);
    let mut writer = encoder.write_header().map_err(|_| FAILED)?;
    writer.write_image_data(&rgba).map_err(|_| FAILED)?;
    writer.finish().map_err(|_| FAILED)?;
    if bytes.len() > limit {
        return Err("Result exceeds the clipboard limit");
    }
    Ok(Output {
        bitmap: Arc::new(Bitmap::from_rgba(w, h, rgba)),
        content: Content::Image {
            mime: "image/png".into(),
            bytes: bytes.into(),
        },
    })
}

// Keep only the latest selection. The worker never queues or writes image data to disk.
struct Selection {
    key: (u64, Edit),
    input: clipboard::ImageBytes,
    result: Option<Result>,
    shown: bool,
}
struct Changed;
impl Service for Changed {
    fn new() -> Self {
        Self
    }
}
static CURRENT: Mutex<Option<Selection>> = Mutex::new(None);
static WAKE: LazyLock<Option<mpsc::SyncSender<()>>> = LazyLock::new(|| {
    let (send, receive) = mpsc::sync_channel(1);
    std::thread::Builder::new()
        .name("clipboard-image".into())
        .spawn(move || {
            while receive.recv().is_ok() {
                let Some((key, bytes)) = CURRENT
                    .locked()
                    .as_ref()
                    .filter(|s| s.result.is_none())
                    .map(|s| (s.key, s.input.clone()))
                else {
                    continue;
                };
                let result = match bytes.load() {
                    Ok(raw) => render(&raw, key.1, clipboard::ENTRY_BYTES),
                    Err(_) => Err(FAILED),
                };
                if let Some(selection) = CURRENT.locked().as_mut().filter(|s| s.key == key) {
                    selection.result = Some(result);
                }
                drop(Changed::write());
            }
        })
        .ok()?;
    Some(send)
});

pub(super) fn clear() {
    *CURRENT.locked() = None;
}

pub(super) fn preview(entry: &Entry, mode: Edit) -> Option<Result> {
    drop(Changed::read());
    let key = (entry.id, mode);
    let mut slot = CURRENT.locked();
    if let Some(selection) = slot.as_mut().filter(|s| s.key == key) {
        selection.shown = selection.result.is_some();
        return selection.result.clone();
    }
    let Content::Image { bytes, .. } = &entry.content else {
        return Some(Err(INVALID));
    };
    *slot = Some(Selection {
        key,
        input: bytes.clone(),
        result: None,
        shown: false,
    });
    match WAKE.as_ref().map(|tx| tx.try_send(())) {
        None | Some(Err(mpsc::TrySendError::Disconnected(_))) => {
            *slot = None;
            Some(Err(FAILED))
        }
        _ => None,
    }
}

pub(super) fn copy(entry: &Entry, mode: Edit) -> Option<Content> {
    if mode == Edit::Original {
        return Some(entry.content.clone());
    }
    let slot = CURRENT.locked();
    let selection = slot
        .as_ref()
        .filter(|s| s.shown && s.key == (entry.id, mode))?;
    Some(selection.result.as_ref()?.as_ref().ok()?.content.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png() -> Vec<u8> {
        let mut bytes = Vec::new();
        let mut encoder = png::Encoder::new(&mut bytes, 2, 1);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder
            .add_text_chunk("Comment".into(), "private caption".into())
            .unwrap();
        let mut writer = encoder.write_header().unwrap();
        writer
            .write_image_data(&[255, 0, 0, 127, 1, 2, 3, 0])
            .unwrap();
        writer.finish().unwrap();
        bytes
    }

    #[test]
    fn preview_matches_copy_without_metadata_or_hidden_color() {
        let source = png();
        for (mode, dimensions, expected) in [
            (Edit::Rotate, (1, 2), [255, 0, 0, 127, 0, 0, 0, 0]),
            (Edit::Mirror, (2, 1), [0, 0, 0, 0, 255, 0, 0, 127]),
            (Edit::Gray, (2, 1), [77, 77, 77, 127, 0, 0, 0, 0]),
        ] {
            let output = render(&source, mode, clipboard::ENTRY_BYTES).unwrap();
            assert_eq!(output.bitmap.pixels.as_slice(), &expected);
            let Content::Image { mime, bytes } = output.content else {
                panic!()
            };
            assert_eq!(mime, "image/png");
            let raw = bytes.load().unwrap();
            let mut reader = png::Decoder::new(Cursor::new(raw.as_ref()))
                .read_info()
                .unwrap();
            let mut pixels = [0; 8];
            let frame = reader.next_frame(&mut pixels).unwrap();
            assert_eq!((frame.width, frame.height), dimensions);
            assert_eq!(pixels, expected);
            assert!(reader.info().uncompressed_latin1_text.is_empty());
        }
    }

    #[test]
    fn invalid_truncated_and_oversized_results_are_refused() {
        let bytes = png();
        assert!(render(b"bad", Edit::Rotate, 1024).is_err());
        assert!(render(&bytes[..bytes.len() / 2], Edit::Gray, 1024).is_err());
        assert!(render(&bytes, Edit::Mirror, 1).is_err());
    }
}
