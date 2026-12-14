//! Power-efficient disk cache manager for Enji watchOS & cross-platform playback.
//!
//! Manages an explicit configurable cap (`5 GB` or `8 GB`) across all Enji cache
//! directories (`audio-cache/`, `song-covers/`, `playlists/`), strictly
//! clamped by the device's actual free disk space (reserving at least 512 MiB
//! for the OS so the watch is never filled up).
//!
//! Key guarantees:
//! - Deduplicates cached online tracks by `(song_id, quality_level)` so changing
//!   quality never serves stale audio from a different bitrate and replaying the
//!   same track/quality avoids redundant network & battery usage.
//! - Uses atomic `.part` -> `.audio` writes and only caches complete, non-preview
//!   tracks.
//! - Protects the currently playing / active cache key and never touches user
//!   downloads (`downloads/`) or persistent state (`cookie.txt`, `settings.json`,
//!   `queue.json`, `history.json`, etc.).
//! - Zero high-frequency polling: eviction and usage recalculation only run on
//!   discrete events (after a complete track write, when the user lowers the cap
//!   or clears cache, or once lazily at startup).

use crate::store;
#[cfg(any(target_os = "watchos", test))]
pub(crate) mod library;
use enji_protocol::enji::{CacheLimit, Quality};
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, SystemTime},
};

pub const GIB: u64 = 1024 * 1024 * 1024;
pub const CAP_5GB: u64 = 5 * GIB;
pub const CAP_8GB: u64 = 8 * GIB;
pub const CAP_10GB: u64 = 10 * GIB;
/// Always preserve at least 512 MiB of free device space for watchOS / host OS.
pub const OS_FREE_RESERVE: u64 = 512 * 1024 * 1024;
/// Minimum interval between automatic background cleanups when under cap.
pub const AUTO_PRUNE_MIN_GAP: Duration = Duration::from_secs(300);

static PART_SEQ: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CacheSnapshot {
    pub used_bytes: u64,
    pub configured_bytes: u64,
    pub effective_bytes: u64,
    pub free_clamped: bool,
    pub audio_files: usize,
}

impl CacheSnapshot {
    pub fn usage_text(&self) -> String {
        format_bytes(self.used_bytes)
    }

    pub fn limit_text(&self) -> String {
        let base = format_gb_cap(self.configured_bytes);
        if self.free_clamped && self.effective_bytes < self.configured_bytes {
            format!("{base}（可用受限 {}）", format_bytes(self.effective_bytes))
        } else {
            base
        }
    }
}

pub fn limit_bytes(limit: &CacheLimit) -> u64 {
    match limit {
        CacheLimit::Gb5 => CAP_5GB,
        CacheLimit::Gb8 => CAP_8GB,
        CacheLimit::Gb10 => CAP_10GB,
    }
}

pub fn parse_limit(raw: &str) -> CacheLimit {
    match raw {
        "Gb5" | "5G" | "5GB" => CacheLimit::Gb5,
        "Gb8" | "8G" | "8GB" => CacheLimit::Gb8,
        _ => CacheLimit::Gb10,
    }
}

pub fn limit_key(limit: &CacheLimit) -> &'static str {
    match limit {
        CacheLimit::Gb5 => "Gb5",
        CacheLimit::Gb8 => "Gb8",
        CacheLimit::Gb10 => "Gb10",
    }
}

pub fn quality_tag(quality: &Quality) -> &'static str {
    match quality {
        Quality::Standard => "standard",
        Quality::Higher => "higher",
        Quality::Exhigh => "exhigh",
        Quality::Lossless => "lossless",
        Quality::Hires => "hires",
    }
}

pub fn cache_key(song_id: i64, quality: &Quality) -> String {
    format!("s{song_id}_{}", quality_tag(quality))
}

pub fn audio_dir() -> PathBuf {
    store::dir().join("audio-cache")
}

fn covers_dir() -> PathBuf {
    store::dir().join("song-covers")
}

fn playlists_dir() -> PathBuf {
    store::dir().join("playlists")
}

pub fn audio_path(song_id: i64, quality: &Quality) -> PathBuf {
    audio_path_in(&audio_dir(), &cache_key(song_id, quality))
}

fn audio_path_in(dir: &Path, key: &str) -> PathBuf {
    dir.join(format!("{key}.audio"))
}

/// Look up a complete cached audio track for `(song_id, quality)` and touch its
/// `mtime` so LRU eviction treats it as recently used.
pub fn lookup_audio(song_id: i64, quality: &Quality) -> Option<PathBuf> {
    if song_id <= 0 {
        return None;
    }
    lookup_audio_in(&audio_dir(), &cache_key(song_id, quality))
}

fn lookup_audio_in(dir: &Path, key: &str) -> Option<PathBuf> {
    let path = audio_path_in(dir, key);
    let meta = fs::metadata(&path).ok()?;
    if !meta.is_file() || meta.len() == 0 {
        let _ = fs::remove_file(&path);
        return None;
    }
    if let Ok(file) = fs::OpenOptions::new().write(true).open(&path) {
        let _ = file.set_modified(SystemTime::now());
    }
    Some(path)
}

/// Persist a complete, verified audio buffer under `(song_id, quality)` atomically.
/// Returns `Ok(true)` if written, `Ok(false)` if skipped (already exists or zero/oversized).
pub fn store_audio(
    song_id: i64,
    quality: &Quality,
    bytes: &[u8],
    limit: &CacheLimit,
) -> io::Result<bool> {
    if song_id <= 0 || bytes.is_empty() {
        return Ok(false);
    }
    let dir = audio_dir();
    let key = cache_key(song_id, quality);
    let configured = limit_bytes(limit);
    let avail = available_space_bytes(&store::dir());
    store_audio_in(&dir, &key, bytes, configured, avail)
}

fn store_audio_in(
    dir: &Path,
    key: &str,
    bytes: &[u8],
    configured_cap: u64,
    available_disk: Option<u64>,
) -> io::Result<bool> {
    if bytes.is_empty() || bytes.len() as u64 > configured_cap {
        return Ok(false);
    }
    if let Some(avail) = available_disk
        && avail <= OS_FREE_RESERVE.saturating_add(bytes.len() as u64)
    {
        // Do not risk filling the watch when storage is critically low.
        return Ok(false);
    }
    fs::create_dir_all(dir)?;
    let target = audio_path_in(dir, key);
    if let Ok(meta) = fs::metadata(&target)
        && meta.is_file()
        && meta.len() == bytes.len() as u64
    {
        // Already cached for this exact (song_id, quality); refresh LRU timestamp only.
        if let Ok(file) = fs::OpenOptions::new().write(true).open(&target) {
            let _ = file.set_modified(SystemTime::now());
        }
        return Ok(false);
    }
    let seq = PART_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp = dir.join(format!("{key}.{}.{seq}.part", std::process::id()));
    let write_res = (|| -> io::Result<()> {
        let mut f = fs::File::create(&tmp)?;
        f.write_all(bytes)?;
        f.flush()?;
        drop(f);
        fs::rename(&tmp, &target)
    })();
    if write_res.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    write_res?;
    Ok(true)
}

#[derive(Debug, Clone)]
struct CacheFile {
    path: PathBuf,
    size: u64,
    modified: SystemTime,
    /// Priority tier: 0 = audio cache (evicted first), 1 = cover cache, 2 = playlist cache.
    tier: u8,
    protected: bool,
}

/// Remove stale `.part` / `.tmp` files left behind by interrupted transfers.
fn sweep_temp_files(dir: &Path) {
    let Ok(entries) = fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()).is_some_and(|e| e == "part" || e == "tmp") {
            let stale = entry
                .metadata()
                .ok()
                .and_then(|m| m.modified().ok())
                .and_then(|t| SystemTime::now().duration_since(t).ok())
                .is_none_or(|age| age > Duration::from_secs(60));
            if stale {
                let _ = fs::remove_file(&path);
            }
        }
    }
}

/// An open `.part` sink that receives a streamed song as it downloads, so the
/// bytes land on disk once and never buffer whole songs in RAM on the watch.
pub struct StreamSink {
    file: Option<fs::File>,
    tmp: PathBuf,
    key: String,
    written: u64,
}

impl StreamSink {
    /// Independent read cursor. The open handle survives the final atomic rename.
    #[cfg(any(target_os = "watchos", test))]
    pub fn reader(&self) -> Option<fs::File> {
        fs::File::open(&self.tmp).ok()
    }

    pub fn written(&self) -> u64 {
        self.written
    }

    pub fn write(&mut self, bytes: &[u8]) {
        if let Some(file) = &mut self.file {
            if file.write_all(bytes).is_ok() {
                self.written += bytes.len() as u64;
            } else {
                self.file = None;
            }
        }
    }

    /// Close the `.part` and move it to its final `(song, quality)` name.
    /// Returns `true` when a complete file is now cached.
    pub fn finish(mut self) -> bool {
        let Some(mut file) = self.file.take() else { return false };
        if file.flush().is_err() {
            let _ = fs::remove_file(&self.tmp);
            return false;
        }
        drop(file);
        if fs::rename(&self.tmp, audio_path_in(&audio_dir(), &self.key)).is_ok() {
            true
        } else {
            let _ = fs::remove_file(&self.tmp);
            false
        }
    }
}

impl Drop for StreamSink {
    fn drop(&mut self) {
        drop(self.file.take());
        // Also discard the partial file if the write failed (e.g. disk full).
        let _ = fs::remove_file(&self.tmp);
    }
}

/// Open a `.part` sink for `(song_id, quality)` when the track is worth
/// caching: not when the entry already exists or the disk is nearly full.
pub fn begin_stream_cache(song_id: i64, quality: &Quality) -> Option<StreamSink> {
    if song_id <= 0 {
        return None;
    }
    let key = cache_key(song_id, quality);
    let dir = audio_dir();
    let target = audio_path_in(&dir, &key);
    if fs::metadata(&target).is_ok() {
        return None;
    }
    let avail = available_space_bytes(&store::dir());
    if let Some(avail) = avail
        && avail <= OS_FREE_RESERVE + 64 * 1024 * 1024
    {
        return None;
    }
    let _ = fs::create_dir_all(&dir);
    let seq = PART_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp = dir.join(format!("{key}.{}.{seq}.part", std::process::id()));
    let file = fs::File::create(&tmp).ok()?;
    Some(StreamSink { file: Some(file), tmp, key, written: 0 })
}

impl CacheFile {
    fn remove(&self) -> io::Result<()> {
        if self.tier == 0 { remove_audio(&self.path) } else { fs::remove_file(&self.path) }
    }
}

fn collect_cache_files(
    audio_root: &Path,
    covers_root: Option<&Path>,
    playlists_root: Option<&Path>,
    protected_key: Option<&str>,
) -> Vec<CacheFile> {
    let mut files = Vec::new();
    let protected_name = protected_key.map(|k| format!("{k}.audio"));

    let mut scan = |dir: &Path, ext: &str, tier: u8| {
        let Ok(entries) = fs::read_dir(dir) else { return };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some(ext) {
                continue;
            }
            let Ok(meta) = entry.metadata() else { continue };
            if !meta.is_file() {
                continue;
            }
            let modified = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
            let protected = tier == 0
                && protected_name
                    .as_deref()
                    .is_some_and(|name| path.file_name().and_then(|n| n.to_str()) == Some(name));
            files.push(CacheFile {
                path,
                size: meta.len(),
                modified,
                tier,
                protected,
            });
        }
    };

    scan(audio_root, "audio", 0);
    if let Some(dir) = covers_root {
        scan(dir, "jpg", 1);
    }
    if let Some(dir) = playlists_root {
        scan(dir, "json", 2);
    }
    files
}

/// One complete cached track: its key, byte size and last-use time. The
/// phone reads this list to show and clean the watch's cache.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CachedTrack {
    pub key: String,
    pub bytes: u64,
    pub modified: i64,
}

/// List complete cached audio tracks, oldest use first.
pub fn list_audio() -> Vec<CachedTrack> {
    let mut found: Vec<CachedTrack> = list_audio_in(&audio_dir());
    found.sort_by(|a, b| a.modified.cmp(&b.modified));
    found
}

fn list_audio_in(dir: &Path) -> Vec<CachedTrack> {
    let Ok(entries) = fs::read_dir(dir) else { return Vec::new() };
    entries
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("audio") {
                return None;
            }
            let meta = entry.metadata().ok()?;
            if !meta.is_file() || meta.len() == 0 {
                return None;
            }
            let name = path.file_name()?.to_str()?.strip_suffix(".audio")?.to_string();
            let modified = meta
                .modified()
                .ok()?
                .duration_since(SystemTime::UNIX_EPOCH)
                .ok()?
                .as_millis() as i64;
            Some(CachedTrack { key: name, bytes: meta.len(), modified })
        })
        .collect()
}

fn remove_audio(path: &Path) -> io::Result<()> {
    fs::remove_file(path)?;
    let _ = fs::remove_file(path.with_extension("meta"));
    Ok(())
}

/// Delete cached audio tracks by key, never touching the protected one.
/// Returns the number of bytes actually freed.
pub fn delete_tracks(keys: &[String], protected_key: Option<&str>) -> u64 {
    let mut freed = 0u64;
    let dir = audio_dir();
    for key in keys {
        if protected_key == Some(key.as_str()) {
            continue;
        }
        let path = audio_path_in(&dir, key);
        if let Ok(meta) = fs::metadata(&path)
            && remove_audio(&path).is_ok()
        {
            freed += meta.len();
        }
    }
    freed
}

fn marker_path() -> PathBuf {
    audio_dir().join(".playing")
}

/// Remember which cached file is playing, so cleanup on the watch or from
/// the phone keeps it.
pub fn set_playing_marker(key: Option<&str>) {
    let path = marker_path();
    match key {
        Some(key) => {
            let _ = fs::create_dir_all(audio_dir());
            let _ = fs::write(&path, key);
        }
        None => {
            let _ = fs::remove_file(&path);
        }
    }
}

/// The `(song, quality)` key of the file playing now, if any.
pub fn playing_marker() -> Option<String> {
    fs::read_to_string(marker_path())
        .ok()
        .map(|text| text.trim().to_string())
        .filter(|text| !text.is_empty())
}

/// Compute effective byte cap given user setting, current cache size, and free disk space.
pub fn compute_effective_cap(
    configured: u64,
    current_used: u64,
    available_disk: Option<u64>,
    reserve: u64,
) -> (u64, bool) {
    let Some(avail) = available_disk else {
        return (configured, false);
    };
    let disk_budget = current_used.saturating_add(avail.saturating_sub(reserve));
    if disk_budget < configured {
        (disk_budget, true)
    } else {
        (configured, false)
    }
}

/// Inspect and prune all cache directories to stay strictly within the effective
/// limit, evicting least-recently-used unprotected entries first.
pub fn enforce_limit(limit: &CacheLimit, protected_key: Option<&str>) -> CacheSnapshot {
    let audio = audio_dir();
    let covers = covers_dir();
    let playlists = playlists_dir();
    sweep_temp_files(&audio);
    sweep_temp_files(&covers);
    let configured = limit_bytes(limit);
    let avail = available_space_bytes(&store::dir());
    enforce_limit_in(
        &audio,
        Some(&covers),
        Some(&playlists),
        configured,
        avail,
        OS_FREE_RESERVE,
        protected_key,
    )
}

fn enforce_limit_in(
    audio_root: &Path,
    covers_root: Option<&Path>,
    playlists_root: Option<&Path>,
    configured_cap: u64,
    available_disk: Option<u64>,
    reserve: u64,
    protected_key: Option<&str>,
) -> CacheSnapshot {
    let mut files = collect_cache_files(audio_root, covers_root, playlists_root, protected_key);
    let mut total: u64 = files.iter().map(|f| f.size).sum();
    let (effective, free_clamped) =
        compute_effective_cap(configured_cap, total, available_disk, reserve);

    if total > effective {
        // Leave a small 5% headroom after an eviction pass so the next song
        // doesn't immediately re-trigger disk scans (power-saving hysteresis).
        let target = if effective >= 20 {
            effective.saturating_sub(effective / 20)
        } else {
            effective
        };
        // Evict audio cache first (largest), then covers, then playlists;
        // within each tier, oldest mtime (LRU) goes first.
        files.sort_by(|a, b| a.tier.cmp(&b.tier).then_with(|| a.modified.cmp(&b.modified)));
        for file in &mut files {
            if total <= target {
                break;
            }
            if file.protected || file.size == 0 {
                continue;
            }
            if file.remove().is_ok() {
                total = total.saturating_sub(file.size);
                file.size = 0;
            }
        }
    }

    let audio_files = files.iter().filter(|f| f.tier == 0 && f.size > 0).count();
    CacheSnapshot {
        used_bytes: total,
        configured_bytes: configured_cap,
        effective_bytes: effective,
        free_clamped,
        audio_files,
    }
}

/// Clear all unprotected cached audio & cover files immediately on user request.
/// Keeps the currently playing audio file and never touches user downloads or playlists/settings.
pub fn clear_unprotected(limit: &CacheLimit, protected_key: Option<&str>) -> CacheSnapshot {
    let audio = audio_dir();
    let covers = covers_dir();
    let playlists = playlists_dir();
    let configured = limit_bytes(limit);
    let avail = available_space_bytes(&store::dir());
    clear_unprotected_in(
        &audio,
        Some(&covers),
        Some(&playlists),
        configured,
        avail,
        OS_FREE_RESERVE,
        protected_key,
    )
}

fn clear_unprotected_in(
    audio_root: &Path,
    covers_root: Option<&Path>,
    playlists_root: Option<&Path>,
    configured_cap: u64,
    available_disk: Option<u64>,
    reserve: u64,
    protected_key: Option<&str>,
) -> CacheSnapshot {
    sweep_temp_files(audio_root);
    let mut files = collect_cache_files(audio_root, covers_root, playlists_root, protected_key);
    let mut total: u64 = files.iter().map(|f| f.size).sum();
    for file in &mut files {
        // Never remove protected active track; keep tiny playlist JSONs so offline browsing stays snappy.
        if file.protected || file.tier == 2 {
            continue;
        }
        if file.remove().is_ok() {
            total = total.saturating_sub(file.size);
            file.size = 0;
        }
    }
    let (effective, free_clamped) =
        compute_effective_cap(configured_cap, total, available_disk, reserve);
    let audio_files = files.iter().filter(|f| f.tier == 0 && f.size > 0).count();
    CacheSnapshot {
        used_bytes: total,
        configured_bytes: configured_cap,
        effective_bytes: effective,
        free_clamped,
        audio_files,
    }
}

/// Fast read-only usage measurement without modifying files.
pub fn measure(limit: &CacheLimit) -> CacheSnapshot {
    let audio = audio_dir();
    let covers = covers_dir();
    let playlists = playlists_dir();
    let files = collect_cache_files(&audio, Some(&covers), Some(&playlists), None);
    let total: u64 = files.iter().map(|f| f.size).sum();
    let configured = limit_bytes(limit);
    let avail = available_space_bytes(&store::dir());
    let (effective, free_clamped) =
        compute_effective_cap(configured, total, avail, OS_FREE_RESERVE);
    let audio_files = files.iter().filter(|f| f.tier == 0 && f.size > 0).count();
    CacheSnapshot {
        used_bytes: total,
        configured_bytes: configured,
        effective_bytes: effective,
        free_clamped,
        audio_files,
    }
}

pub fn format_gb_cap(bytes: u64) -> String {
    if bytes >= GIB && bytes % GIB == 0 {
        format!("{} GB", bytes / GIB)
    } else {
        format_bytes(bytes)
    }
}

pub fn format_bytes(bytes: u64) -> String {
    const MIB: u64 = 1024 * 1024;
    const KIB: u64 = 1024;
    if bytes >= GIB {
        format!("{:.2} GB", bytes as f64 / GIB as f64)
    } else if bytes >= MIB {
        let mb = bytes as f64 / MIB as f64;
        if mb >= 100.0 {
            format!("{:.0} MB", mb)
        } else {
            format!("{:.1} MB", mb)
        }
    } else if bytes >= KIB {
        format!("{} KB", bytes / KIB)
    } else if bytes == 0 {
        "0 MB".to_string()
    } else {
        format!("{bytes} B")
    }
}

/// Query free disk space available to the current process on the volume containing `path`.
#[cfg(unix)]
pub fn available_space_bytes(path: &Path) -> Option<u64> {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    let probe = if path.exists() {
        path.to_path_buf()
    } else {
        path.parent().map(Path::to_path_buf).unwrap_or_else(|| PathBuf::from("/"))
    };
    let c_path = CString::new(probe.as_os_str().as_bytes()).ok()?;
    let mut stat: libc::statvfs = unsafe { std::mem::zeroed() };
    let rc = unsafe { libc::statvfs(c_path.as_ptr(), &mut stat) };
    if rc != 0 {
        return None;
    }
    let block_size = if stat.f_frsize > 0 {
        stat.f_frsize as u64
    } else {
        stat.f_bsize as u64
    };
    Some((stat.f_bavail as u64).saturating_mul(block_size))
}

#[cfg(not(unix))]
pub fn available_space_bytes(_path: &Path) -> Option<u64> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    pub(super) fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "enji-audio-cache-{tag}-{}-{:016x}",
            std::process::id(),
            rand::random::<u64>()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write_dated(dir: &Path, key: &str, size: usize, secs_ago: u64) {
        let path = audio_path_in(dir, key);
        fs::write(&path, vec![0x5Au8; size]).unwrap();
        let ts = SystemTime::now()
            .checked_sub(Duration::from_secs(secs_ago))
            .unwrap_or(SystemTime::UNIX_EPOCH);
        let f = fs::OpenOptions::new().write(true).open(&path).unwrap();
        let _ = f.set_modified(ts);
    }

    #[test]
    fn cap_constants_and_persistence_roundtrip() {
        assert_eq!(limit_bytes(&CacheLimit::Gb5), 5 * 1024 * 1024 * 1024);
        assert_eq!(limit_bytes(&CacheLimit::Gb8), 8 * 1024 * 1024 * 1024);
        assert_eq!(limit_bytes(&CacheLimit::Gb10), 10 * 1024 * 1024 * 1024);
        assert_eq!(parse_limit(limit_key(&CacheLimit::Gb5)), CacheLimit::Gb5);
        assert_eq!(parse_limit(limit_key(&CacheLimit::Gb8)), CacheLimit::Gb8);
        assert_eq!(parse_limit(limit_key(&CacheLimit::Gb10)), CacheLimit::Gb10);
        assert_eq!(parse_limit("unknown"), CacheLimit::Gb10);
        assert_eq!(format_gb_cap(CAP_5GB), "5 GB");
        assert_eq!(format_gb_cap(CAP_8GB), "8 GB");
        assert_eq!(format_gb_cap(CAP_10GB), "10 GB");
    }

    #[test]
    fn dedup_by_song_and_quality_separates_tiers() {
        let dir = temp_dir("dedup");
        let k_std = cache_key(1001, &Quality::Standard);
        let k_hi = cache_key(1001, &Quality::Exhigh);
        assert_ne!(k_std, k_hi);

        assert!(store_audio_in(&dir, &k_std, &[1u8; 200], 10_000, None).unwrap());
        // Same song + same quality + same size => deduplicated, no rewrite
        assert!(!store_audio_in(&dir, &k_std, &[1u8; 200], 10_000, None).unwrap());
        // Same song + higher quality => distinct cached entry
        assert!(store_audio_in(&dir, &k_hi, &[2u8; 400], 10_000, None).unwrap());
        assert!(lookup_audio_in(&dir, &k_std).is_some());
        assert!(lookup_audio_in(&dir, &k_hi).is_some());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn lru_eviction_respects_cap_protects_playing_and_handles_shrink_and_grow() {
        let dir = temp_dir("lru-shrink-grow");
        // Scale 8 GB -> 800 B, 5 GB -> 500 B for fast deterministic verification.
        write_dated(&dir, "s1_exhigh", 200, 400); // oldest (playing -> protected!)
        write_dated(&dir, "s2_exhigh", 200, 300); // 2nd oldest (should evict first)
        write_dated(&dir, "s3_exhigh", 200, 200); // 3rd oldest
        write_dated(&dir, "s4_exhigh", 200, 100); // newest
        // Total = 800 B, fits in 800 B cap.
        let snap_8 = enforce_limit_in(&dir, None, None, 800, None, 0, Some("s1_exhigh"));
        assert_eq!(snap_8.used_bytes, 800);
        assert_eq!(snap_8.audio_files, 4);

        // Shrink cap 800 -> 500 (equivalent to 8 GB -> 5 GB):
        // s1 is protected despite being oldest; s2 and s3 get evicted so total <= 475 B (5% hysteresis).
        let snap_5 = enforce_limit_in(&dir, None, None, 500, None, 0, Some("s1_exhigh"));
        assert!(snap_5.used_bytes <= 500, "used {} exceeded 500", snap_5.used_bytes);
        assert!(audio_path_in(&dir, "s1_exhigh").is_file(), "currently playing track must be protected");
        assert!(!audio_path_in(&dir, "s2_exhigh").exists(), "oldest unprotected track must be evicted");
        assert!(audio_path_in(&dir, "s4_exhigh").is_file(), "newest track should survive");

        // Grow cap back 500 -> 800: can continue caching new files up to 800 B.
        assert!(store_audio_in(&dir, "s5_exhigh", &[9u8; 300], 800, None).unwrap());
        let snap_grow = enforce_limit_in(&dir, None, None, 800, None, 0, Some("s1_exhigh"));
        assert!(snap_grow.used_bytes <= 800);
        assert!(audio_path_in(&dir, "s5_exhigh").is_file());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn low_device_free_space_clamps_effective_cap() {
        let dir = temp_dir("low-space");
        write_dated(&dir, "s10_standard", 300, 300);
        write_dated(&dir, "s11_standard", 300, 200);
        write_dated(&dir, "s12_standard", 300, 100);
        // Configured 8000 B, current used 900 B, free disk = 200 B, OS reserve = 500 B:
        // disk budget = 900 + (200 - 500).saturating = 900 -> wait: if avail < reserve,
        // clamp further when avail is 0 and reserve is 0, or test avail = 600, reserve = 500:
        let (eff, clamped) = compute_effective_cap(8000, 900, Some(600), 500);
        assert!(clamped);
        assert_eq!(eff, 1000);
        // When configured is 8000, used is 900, avail is 100, reserve is 500 -> effective = 900 (clamped)
        let snap = enforce_limit_in(&dir, None, None, 8000, Some(100), 500, None);
        assert!(snap.free_clamped);
        assert!(snap.effective_bytes <= 900);
        // And clear_unprotected leaves protected song intact while removing others
        let cleared = clear_unprotected_in(&dir, None, None, 8000, None, 0, Some("s12_standard"));
        assert_eq!(cleared.audio_files, 1);
        assert!(audio_path_in(&dir, "s12_standard").is_file());
        assert!(!audio_path_in(&dir, "s10_standard").exists());

        let _ = fs::remove_dir_all(&dir);
    }
}
