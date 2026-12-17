//! A video's poster frame: the still awww draws in its place, made once by the local ffmpeg and kept
//! in a private, bounded cache of Kanade's own. The file is the only thing read, the key is the
//! file's path, size and modification time, and a write lands whole or not at all.

use std::ffi::OsString;
use std::fs::{self, DirBuilder, Metadata, OpenOptions};
use std::io::{Read, Write};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

// the most one poster may be, and what the whole cache holds before the oldest go
const MOST_BYTES: u64 = 64 << 20;
const CACHE_BYTES: u64 = 256 << 20;
const CACHE_FILES: usize = 32;

// a temporary file older than this was left by a process that died writing it
const STALE: Duration = Duration::from_secs(60 * 60);

// how long one poster may take before the decoder is stopped
const LIMIT: Duration = Duration::from_secs(10);

// the poster of `path`, made now or taken from the cache; a video's still for awww to show
pub(super) fn make(path: &Path) -> Result<PathBuf, String> {
    let directory =
        directory().ok_or_else(|| String::from("there is no cache directory to keep it in"))?;

    make_in(path, &directory, &decode)
}

// Browsing must never evict the poster and sidecar awww still uses.
fn previews(directory: &Path) -> PathBuf {
    directory.with_file_name("wallpaper-previews")
}

pub(super) fn preview(path: &Path) -> Result<PathBuf, String> {
    let directory =
        directory().ok_or_else(|| String::from("there is no cache directory to keep it in"))?;
    preview_in(path, &directory, &decode)
}

fn preview_in(
    path: &Path,
    directory: &Path,
    decode: &dyn Fn(&Path) -> Result<Vec<u8>, String>,
) -> Result<PathBuf, String> {
    make_in(path, &previews(directory), decode)
}

// Prefer an applied poster when both caches contain the same video.
pub(super) fn cached(path: &Path) -> Option<PathBuf> {
    cached_in(path, &directory()?)
}

fn cached_in(path: &Path, directory: &Path) -> Option<PathBuf> {
    let (path, meta) = read(path)?;
    let name = format!("{:016x}.png", key(&path, &meta));
    [directory.join(&name), previews(directory).join(&name)]
        .into_iter()
        .find(|poster| fs::metadata(poster).is_ok_and(|meta| meta.is_file() && meta.len() > 0))
}

// the applied wallpaper cache, private to the user
fn directory() -> Option<PathBuf> {
    std::env::var_os("XDG_CACHE_HOME")
        .filter(|cache| !cache.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| Path::new(&home).join(".cache")))
        .map(|cache| cache.join("kanade").join("wallpaper"))
}

// the file `path` names and its metadata, resolved once
fn read(path: &Path) -> Option<(PathBuf, Metadata)> {
    let path = fs::canonicalize(path).ok()?;
    let meta = fs::metadata(&path).ok()?;

    meta.is_file().then_some((path, meta))
}

// `make` in `directory`, decoding with `decode`: a cached poster is reused, a new one is written
// whole and named by the file's key
pub(super) fn make_in(
    path: &Path,
    directory: &Path,
    decode: &dyn Fn(&Path) -> Result<Vec<u8>, String>,
) -> Result<PathBuf, String> {
    let (path, meta) = read(path).ok_or_else(|| String::from("it cannot be read"))?;

    private(directory)?;

    let poster = directory.join(format!("{:016x}.png", key(&path, &meta)));

    if fs::metadata(&poster).is_ok_and(|meta| meta.is_file() && meta.len() > 0) {
        keep(&poster, &path);

        return Ok(poster);
    }

    let bytes = decode(&path)?;

    if bytes.is_empty() || bytes.len() as u64 > MOST_BYTES {
        return Err(String::from("the video could not be decoded"));
    }

    write(&poster, &bytes)?;
    keep(&poster, &path);
    prune(directory, &poster);

    Ok(poster)
}

// the file a poster was made from, written beside it so a later run still knows it; a poster
// whose sidecar cannot be written is still a poster, it just no longer names its file
fn keep(poster: &Path, path: &Path) {
    let sidecar = poster.with_extension("path");

    if fs::metadata(&sidecar).is_ok() {
        return;
    }

    let _ = write(&sidecar, path.as_os_str().as_bytes());
}

// the file `poster` was made from, if it is one of the posters kept in `directory`
fn original_in(poster: &Path, directory: &Path) -> Option<PathBuf> {
    if poster.parent()? != directory {
        return None;
    }

    let bytes = fs::read(poster.with_extension("path")).ok()?;
    let path = PathBuf::from(std::ffi::OsString::from_vec(bytes));

    path.is_file().then_some(path)
}

// `original_in` the user's own cache
pub(super) fn original(poster: &Path) -> Option<PathBuf> {
    original_in(poster, &directory()?)
}

// one ffmpeg, no shell, reading only the local file and writing one PNG frame to its output
pub(super) fn decode(path: &Path) -> Result<Vec<u8>, String> {
    let mut child = Command::new(super::FFMPEG)
        .args(poster_args(path))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| format!("{} is not installed", super::FFMPEG))?;

    let Some(output) = child.stdout.take() else {
        stop(&mut child);

        return Err(String::from("the video could not be decoded"));
    };

    // the frames are read on a thread of their own, so a decoder that never answers is stopped
    let (sender, receiver) = std::sync::mpsc::channel();

    let reading = std::thread::spawn(move || {
        let mut bytes = Vec::new();

        // one byte past the cap, so a picture past it is refused rather than held
        let read = output.take(MOST_BYTES + 1).read_to_end(&mut bytes);

        let _ = sender.send((read, bytes));
    });

    let started = std::time::Instant::now();
    let decoded = match receiver.recv_timeout(LIMIT) {
        Ok(decoded) => decoded,
        Err(_) => {
            stop(&mut child);
            let _ = reading.join();

            return Err(String::from("the video took too long to read"));
        }
    };

    let (read, bytes) = decoded;

    if bytes.len() as u64 > MOST_BYTES {
        stop(&mut child);

        return Err(String::from("the video's first picture is too large"));
    }

    let status = super::within(&mut child, LIMIT.saturating_sub(started.elapsed()), || {
        false
    });

    if read.is_err() || !status.is_some_and(|status| status.success()) || bytes.is_empty() {
        return Err(String::from("the video could not be decoded"));
    }

    Ok(bytes)
}

// ffmpeg's arguments for one PNG frame of `path` on its standard output: no shell, no other
// protocol than the local file, one video stream
fn poster_args(path: &Path) -> Vec<OsString> {
    let mut args: Vec<OsString> = [
        "-nostdin",
        "-hide_banner",
        "-loglevel",
        "error",
        "-protocol_whitelist",
        "file",
        "-noautorotate",
        "-i",
    ]
    .into_iter()
    .map(OsString::from)
    .collect();

    args.push(super::local(path));

    for word in [
        "-map",
        "0:v:0",
        "-an",
        "-sn",
        "-dn",
        "-threads",
        "1",
        "-frames:v",
        "1",
        "-f",
        "image2pipe",
        "-vcodec",
        "png",
        "pipe:1",
    ] {
        args.push(OsString::from(word));
    }

    args
}

// ends a decoder and waits for it
fn stop(child: &mut std::process::Child) {
    let _ = child.kill();
    let _ = child.wait();
}

// the cache directory, private to the user: made if it is not there, and kept so if it is
fn private(directory: &Path) -> Result<(), String> {
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(directory)
        .or_else(|error| match error.kind() {
            std::io::ErrorKind::AlreadyExists => Ok(()),
            _ => Err(error),
        })
        .map_err(|_| String::from("the poster cache cannot be made"))?;

    // a link would put what is written here, and what pruning removes, outside the cache
    let meta = fs::symlink_metadata(directory)
        .map_err(|_| String::from("the poster cache cannot be made"))?;

    if !meta.is_dir() {
        return Err(String::from(
            "the poster cache is not a directory of its own",
        ));
    }

    // one made before this, or by another program, is not the user's alone until it is
    if meta.mode() & 0o777 != 0o700 {
        fs::set_permissions(directory, fs::Permissions::from_mode(0o700))
            .map_err(|_| String::from("the poster cache cannot be made private"))?;
    }

    Ok(())
}

// whether `name` is a file Kanade's cache gives: a poster `KEY.png`, its sidecar `KEY.path`, or
// the temporary `.{pid}-{n}-{KEY}.tmp` a write lands by. Anything else in the folder is someone
// else's, and is never counted or removed
fn own(name: &str) -> bool {
    if let Some(stem) = name
        .strip_suffix(".png")
        .or_else(|| name.strip_suffix(".path"))
    {
        return is_key(stem);
    }

    let Some(temp) = name
        .strip_prefix('.')
        .and_then(|name| name.strip_suffix(".tmp"))
    else {
        return false;
    };

    let mut parts = temp.split('-');

    let (Some(pid), Some(turn), Some(stem), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return false;
    };

    let digits = |text: &str| !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit());

    digits(pid) && digits(turn) && is_key(stem)
}

// a poster's key: sixteen lowercase hex digits
fn is_key(stem: &str) -> bool {
    stem.len() == 16
        && stem
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

// one file keyed by the path it came from, its size and when it changed
fn key(path: &Path, meta: &Metadata) -> u64 {
    key_of(
        path.as_os_str().as_bytes(),
        meta.len(),
        meta.mtime(),
        meta.mtime_nsec(),
    )
}

// FNV-1a over every byte of the file's identity, so a changed file is a new key
fn key_of(path: &[u8], len: u64, seconds: i64, nanos: i64) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;

    let mut feed = |bytes: &[u8]| {
        for byte in bytes {
            hash ^= u64::from(*byte);
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
    };

    feed(path);
    feed(&len.to_le_bytes());
    feed(&seconds.to_le_bytes());
    feed(&nanos.to_le_bytes());

    hash
}

// writes `bytes` at `poster` by a private temporary file renamed over it: a reader sees the old
// file or the whole new one, never half
fn write(poster: &Path, bytes: &[u8]) -> Result<(), String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);

    let directory = poster
        .parent()
        .ok_or_else(|| String::from("the poster cache cannot be written"))?;

    let temp = directory.join(format!(
        ".{}-{}-{}.tmp",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed),
        poster
            .file_stem()
            .map(|stem| stem.to_string_lossy())
            .unwrap_or_default(),
    ));

    let written = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&temp)
        .and_then(|mut file| {
            file.write_all(bytes)?;
            file.sync_all()
        });

    if written.is_err() {
        let _ = fs::remove_file(&temp);

        return Err(String::from("the poster cache cannot be written"));
    }

    fs::rename(&temp, poster).map_err(|_| {
        let _ = fs::remove_file(&temp);

        String::from("the poster cache cannot be written")
    })
}

// the oldest posters go until the cache is under its count and size, each with the sidecar that
// names its file, but never `keep`, the one just made and about to be shown; a half-written
// temporary left by a dead process goes too
fn prune(directory: &Path, keep: &Path) {
    let Ok(entries) = fs::read_dir(directory) else {
        return;
    };

    let mut posters: Vec<(PathBuf, u64, std::time::SystemTime)> = Vec::new();
    let mut total = 0;

    for entry in entries.filter_map(Result::ok) {
        let Ok(meta) = entry.metadata() else {
            continue;
        };

        if !meta.is_file() {
            continue;
        }

        // a file of someone else's in the cache is left as it is, never counted or removed
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };

        if !own(name) {
            continue;
        }

        let Ok(modified) = meta.modified() else {
            continue;
        };

        // a temporary file of a writer long gone holds no poster
        if name.ends_with(".tmp") && modified.elapsed().is_ok_and(|age| age > STALE) {
            let _ = fs::remove_file(entry.path());

            continue;
        }

        total += meta.len();

        if name.ends_with(".png") {
            posters.push((entry.path(), meta.len(), modified));
        }
    }

    posters.sort_by_key(|(_, _, modified)| *modified);

    let mut count = posters.len();

    for (poster, len, _) in posters {
        if count <= CACHE_FILES && total <= CACHE_BYTES {
            break;
        }

        if poster == keep {
            continue;
        }

        if fs::remove_file(&poster).is_ok() {
            count -= 1;
            total = total.saturating_sub(len);

            if let Ok(meta) = fs::metadata(poster.with_extension("path"))
                && fs::remove_file(poster.with_extension("path")).is_ok()
            {
                total = total.saturating_sub(meta.len());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use std::sync::atomic::AtomicUsize;

    // a file's key changes with its path, its size and when it changed, so a changed file is a new poster
    #[test]
    fn a_key_is_the_files_identity() {
        let one = key_of(b"/a.mp4", 10, 100, 0);

        assert_eq!(one, key_of(b"/a.mp4", 10, 100, 0));
        assert_ne!(one, key_of(b"/b.mp4", 10, 100, 0));
        assert_ne!(one, key_of(b"/a.mp4", 11, 100, 0));
        assert_ne!(one, key_of(b"/a.mp4", 10, 101, 0));
        assert_ne!(one, key_of(b"/a.mp4", 10, 100, 1));
    }

    // one decode makes one poster, and the next use reads it from the cache
    #[test]
    fn a_poster_is_made_once() {
        let video = Temp::file("mp4", b"pretend");
        let cache = Temp::directory();

        let decodes = AtomicUsize::new(0);

        let decode = |_: &Path| {
            decodes.fetch_add(1, Ordering::Relaxed);

            Ok(b"png".to_vec())
        };

        let first = make_in(&video.path, &cache.path, &decode).expect("a poster");
        let again = make_in(&video.path, &cache.path, &decode).expect("the poster");

        assert_eq!(first, again);
        assert_eq!(decodes.load(Ordering::Relaxed), 1);
        assert_eq!(fs::read(&first).unwrap(), b"png");

        // a file that changed is decoded again, under a new name
        fs::write(&video.path, b"pretend longer").unwrap();

        let changed = make_in(&video.path, &cache.path, &decode).expect("a new poster");

        assert_ne!(first, changed);
        assert_eq!(decodes.load(Ordering::Relaxed), 2);
    }

    // a decode that fails leaves no poster behind, and the next use tries again
    #[test]
    fn a_failed_decode_leaves_nothing() {
        let video = Temp::file("mp4", b"pretend");
        let cache = Temp::directory();

        let failed = make_in(&video.path, &cache.path, &|_| {
            Err(String::from("no decoder"))
        });

        assert_eq!(failed, Err(String::from("no decoder")));

        let entries: Vec<_> = fs::read_dir(&cache.path).unwrap().collect();

        assert!(entries.is_empty());

        // an empty picture is refused as well
        assert!(make_in(&video.path, &cache.path, &|_| Ok(Vec::new())).is_err());
    }

    #[test]
    fn browsing_past_the_preview_limit_preserves_the_active_video_mapping() {
        let root = Temp::directory();
        let cache = root.path.join("wallpaper");
        let active = Temp::file("mp4", b"active");
        let decode = |_: &Path| Ok(b"png".to_vec());
        let poster = make_in(&active.path, &cache, &decode).unwrap();
        for _ in 0..=CACHE_FILES {
            let video = Temp::file("mp4", b"preview");
            let preview = preview_in(&video.path, &cache, &decode).unwrap();
            assert_eq!(cached_in(&video.path, &cache), Some(preview));
        }
        let count = fs::read_dir(previews(&cache))
            .unwrap()
            .filter(|entry| {
                entry
                    .as_ref()
                    .unwrap()
                    .path()
                    .extension()
                    .is_some_and(|ext| ext == "png")
            })
            .count();
        assert_eq!(count, CACHE_FILES);
        assert_eq!(fs::read(&poster).unwrap(), b"png");
        assert_eq!(
            original_in(&poster, &cache),
            Some(fs::canonicalize(&active.path).unwrap())
        );
        assert_eq!(cached_in(&active.path, &cache), Some(poster));
    }

    // the cache keeps only its newest files, under its count, and never the one just made
    #[test]
    fn the_cache_is_bounded() {
        let cache = Temp::directory();
        let kept = cache.path.join(format!("{:016x}.png", 0));

        for at in 0..CACHE_FILES + 4 {
            fs::write(cache.path.join(format!("{at:016x}.png")), b"png").unwrap();
        }

        prune(&cache.path, &kept);

        let left = fs::read_dir(&cache.path).unwrap().count();

        assert!(left <= CACHE_FILES);
        assert!(kept.exists());
    }

    // pruning touches only Kanade's own files: another's stay, however full the cache is, while a
    // stale temporary of Kanade's own goes
    #[test]
    fn pruning_leaves_anothers_files() {
        let cache = Temp::directory();
        let kept = cache.path.join(format!("{:016x}.png", 0));

        for at in 0..CACHE_FILES + 4 {
            fs::write(cache.path.join(format!("{at:016x}.png")), b"png").unwrap();
        }

        let theirs = [
            cache.path.join("notes.txt"),
            cache.path.join("screenshot.png"),
            cache.path.join(".123-0-dead.tmp"),
            cache.path.join("0123456789abcdef.txt"),
        ];
        let stale = cache.path.join(".123-1-0123456789abcdef.tmp");

        let old = std::time::SystemTime::now() - STALE * 2;

        for path in theirs.iter().chain([&stale]) {
            fs::write(path, b"theirs").unwrap();
            fs::File::options()
                .write(true)
                .open(path)
                .unwrap()
                .set_modified(old)
                .unwrap();
        }

        prune(&cache.path, &kept);

        assert!(theirs.iter().all(|path| path.exists()));
        assert!(!stale.exists());
        assert!(kept.exists());
    }

    // the cache is the user's alone even when it was made before, with another mode
    #[test]
    fn the_cache_is_private_even_when_it_exists() {
        let video = Temp::file("mp4", b"pretend");
        let cache = Temp::directory();

        fs::set_permissions(&cache.path, fs::Permissions::from_mode(0o755)).unwrap();

        make_in(&video.path, &cache.path, &|_| Ok(b"png".to_vec())).expect("a poster");

        let mode = fs::metadata(&cache.path).unwrap().mode() & 0o777;

        assert_eq!(mode, 0o700);
    }

    // a cache reached through a link is refused before anything is written or pruned
    #[test]
    fn a_linked_cache_is_refused() {
        let video = Temp::file("mp4", b"pretend");
        let cache = Temp::directory();
        let target = Temp::directory();
        let link = cache.path.join("link");

        std::os::unix::fs::symlink(&target.path, &link).unwrap();

        assert!(make_in(&video.path, &link, &|_| Ok(b"png".to_vec())).is_err());
        assert_eq!(fs::read_dir(&target.path).unwrap().count(), 0);
    }

    // a poster names the file it came from, even to a later run, and an orphan names nothing
    #[test]
    fn a_poster_names_the_file_it_came_from() {
        let video = Temp::file("mp4", b"pretend");
        let cache = Temp::directory();

        let poster = make_in(&video.path, &cache.path, &|_| Ok(b"png".to_vec())).unwrap();
        let path = fs::canonicalize(&video.path).unwrap();

        assert_eq!(original_in(&poster, &cache.path), Some(path));

        // another directory's poster is not one of these
        assert_eq!(original_in(&poster, Path::new("/elsewhere")), None);

        fs::remove_file(&video.path).unwrap();

        assert_eq!(original_in(&poster, &cache.path), None);
    }

    // ffmpeg's arguments name one local file, raw input protocol list and one PNG frame
    #[test]
    fn poster_arguments_read_only_the_local_file() {
        let args = poster_args(Path::new("/tmp/clip.mp4"));

        let input = args.iter().position(|arg| arg == "-i").expect("an input");

        assert_eq!(
            args.get(input + 1),
            Some(&OsString::from("file:/tmp/clip.mp4"))
        );

        let protocol = args
            .iter()
            .position(|arg| arg == "-protocol_whitelist")
            .expect("a protocol list");

        assert_eq!(args.get(protocol + 1), Some(&OsString::from("file")));
        assert!(args.iter().any(|arg| arg == "image2pipe"));
        assert!(args.iter().any(|arg| arg == "pipe:1"));
    }

    // a file or a directory written for a test, removed when it is dropped
    struct Temp {
        path: PathBuf,
        directory: bool,
    }

    impl Temp {
        fn file(extension: &str, bytes: &[u8]) -> Temp {
            static NEXT: AtomicU64 = AtomicU64::new(0);

            let path = std::env::temp_dir().join(format!(
                "kanade-poster-test-{}-{}.{extension}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed),
            ));

            fs::write(&path, bytes).unwrap();

            Temp {
                path,
                directory: false,
            }
        }

        fn directory() -> Temp {
            static NEXT: AtomicU64 = AtomicU64::new(0);

            let path = std::env::temp_dir().join(format!(
                "kanade-poster-cache-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed),
            ));

            fs::create_dir_all(&path).unwrap();

            Temp {
                path,
                directory: true,
            }
        }
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = if self.directory {
                fs::remove_dir_all(&self.path)
            } else {
                fs::remove_file(&self.path)
            };
        }
    }
}
