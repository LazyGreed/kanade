use std::env;
use std::fs;
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use vello::wgpu::{
    Adapter, AdapterInfo, Device, Features, PipelineCache, PipelineCacheDescriptor, util,
};

const MAGIC: [u8; 4] = *b"KNPC";
const VERSION: u32 = 1;
const HEADER_LEN: usize = 16;
// Cap cache growth across driver/shader updates; wgpu has no in-place shrink API.
const MAX_BYTES: usize = 16 * 1024 * 1024;

pub(super) struct PersistentCache {
    cache: Rc<PipelineCache>,
    path: Option<PathBuf>,
    initial_hash: Option<u64>,
}

impl PersistentCache {
    pub(super) fn open(adapter: &Adapter, device: &Device) -> Option<Self> {
        if !device.features().contains(Features::PIPELINE_CACHE) {
            return None;
        }

        let path = cache_path(&adapter.get_info());
        let initial = path
            .as_deref()
            .and_then(|path| fs::read(path).ok())
            .and_then(|bytes| decode_envelope(&bytes).map(|payload| payload.to_vec()));
        let initial_hash = initial.as_deref().map(fnv1a64);

        // SAFETY: `data` is either `None` or a checksummed, versioned blob previously returned
        // by `PipelineCache::get_data()` for the same `pipeline_cache_key` (vendor/device/driver).
        // `fallback: true` lets wgpu fall back cleanly if the driver rejects the blob.
        #[allow(unsafe_code)]
        let cache = unsafe {
            device.create_pipeline_cache(&PipelineCacheDescriptor {
                label: Some("kanade"),
                data: initial.as_deref(),
                fallback: true,
            })
        };

        Some(Self {
            cache: Rc::new(cache),
            path,
            initial_hash,
        })
    }

    pub(super) fn handle(&self) -> Rc<PipelineCache> {
        Rc::clone(&self.cache)
    }

    pub(super) fn persist(&self) {
        let Some(path) = self.path.as_deref() else {
            return;
        };
        let Some(data) = self.cache.get_data() else {
            return;
        };
        if data.is_empty() {
            return;
        }
        if data.len() > MAX_BYTES {
            let _ = fs::remove_file(path);
            return;
        }
        let hash = fnv1a64(&data);
        if self.initial_hash == Some(hash) {
            return;
        }
        let encoded = encode_envelope(&data, hash);
        let _ = write_atomic(path, &encoded);
    }
}

fn cache_path(info: &AdapterInfo) -> Option<PathBuf> {
    let key = util::pipeline_cache_key(info)?;
    let filename = sanitize_filename(&key)?;
    let root = cache_root()?;
    Some(
        root.join("kanade")
            .join("gpu")
            .join(format!("{filename}.bin")),
    )
}

fn cache_root() -> Option<PathBuf> {
    if let Ok(dir) = env::var("XDG_CACHE_HOME")
        && !dir.is_empty()
    {
        return Some(PathBuf::from(dir));
    }
    let home = env::var("HOME").ok()?;
    if home.is_empty() {
        return None;
    }
    Some(PathBuf::from(home).join(".cache"))
}

fn sanitize_filename(key: &str) -> Option<String> {
    let sanitized: String = key
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.') {
                c
            } else {
                '_'
            }
        })
        .collect();
    if sanitized.is_empty() || sanitized.chars().all(|c| c == '.' || c == '_') {
        return None;
    }
    Some(sanitized)
}

fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for &byte in bytes {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

fn encode_envelope(payload: &[u8], hash: u64) -> Vec<u8> {
    let mut out = Vec::with_capacity(HEADER_LEN + payload.len());
    out.extend_from_slice(&MAGIC);
    out.extend_from_slice(&VERSION.to_le_bytes());
    out.extend_from_slice(&hash.to_le_bytes());
    out.extend_from_slice(payload);
    out
}

fn decode_envelope(bytes: &[u8]) -> Option<&[u8]> {
    if bytes.len() <= HEADER_LEN || bytes.len() > HEADER_LEN + MAX_BYTES {
        return None;
    }
    if bytes[..4] != MAGIC {
        return None;
    }
    let version = u32::from_le_bytes(bytes[4..8].try_into().ok()?);
    if version != VERSION {
        return None;
    }
    let expected = u64::from_le_bytes(bytes[8..16].try_into().ok()?);
    let payload = &bytes[HEADER_LEN..];
    (fnv1a64(payload) == expected).then_some(payload)
}

fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let parent = path
        .parent()
        .ok_or_else(|| std::io::Error::other("pipeline cache path has no parent"))?;
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(parent)?;

    let pid = std::process::id();
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("pipeline_cache");
    let tmp = parent.join(format!(".{name}.{pid}.tmp"));

    let mut file = fs::OpenOptions::new()
        .create(true)
        .truncate(true)
        .write(true)
        .mode(0o600)
        .open(&tmp)?;
    if let Err(err) = file.write_all(bytes) {
        let _ = fs::remove_file(&tmp);
        return Err(err);
    }
    drop(file);
    if let Err(err) = fs::rename(&tmp, path) {
        let _ = fs::remove_file(&tmp);
        return Err(err);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn envelope_roundtrips_valid_payload() {
        let payload = b"vulkan-pipeline-cache-bytes";
        let encoded = encode_envelope(payload, fnv1a64(payload));
        assert_eq!(decode_envelope(&encoded), Some(payload.as_slice()));
    }

    #[test]
    fn envelope_rejects_corruption_bad_magic_version_and_empty() {
        let payload = b"shader-blob";
        let mut encoded = encode_envelope(payload, fnv1a64(payload));

        assert_eq!(decode_envelope(&encoded[..HEADER_LEN]), None);

        let mut bad_magic = encoded.clone();
        bad_magic[0] = b'X';
        assert_eq!(decode_envelope(&bad_magic), None);

        let mut bad_version = encoded.clone();
        bad_version[4] = 99;
        assert_eq!(decode_envelope(&bad_version), None);

        encoded[HEADER_LEN] ^= 0xff;
        assert_eq!(decode_envelope(&encoded), None);
    }

    #[test]
    fn envelope_rejects_oversized_payload() {
        let oversized = vec![0u8; HEADER_LEN + MAX_BYTES + 1];
        assert_eq!(decode_envelope(&oversized), None);
    }

    #[test]
    fn sanitize_filename_strips_path_separators() {
        assert_eq!(
            sanitize_filename("wgpu_pipeline_cache_vulkan_8086/1234..bin"),
            Some("wgpu_pipeline_cache_vulkan_8086_1234..bin".to_owned())
        );
        assert_eq!(sanitize_filename(".."), None);
        assert_eq!(sanitize_filename(""), None);
    }
}
