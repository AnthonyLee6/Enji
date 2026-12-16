//! A view of committed watch audio files. The files, not a separate
//! playlist or a network response, determine which songs are available.
use super::{
    CachedTrack, Quality, audio_dir, audio_path, cache_key, list_audio, lookup_audio_in,
    quality_tag,
};
use enji_kit::convert;
use enji_protocol::enji::Song;
use serde_json::Value;
use std::{
    collections::{HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
};

const TIERS: [Quality; 5] = [
    Quality::Hires,
    Quality::Lossless,
    Quality::Exhigh,
    Quality::Higher,
    Quality::Standard,
];

pub(crate) fn find(id: i64, preferred: &Quality, allow_other: bool) -> Option<(PathBuf, Quality)> {
    find_in(&audio_dir(), id, preferred, allow_other)
}

fn find_in(
    dir: &Path,
    id: i64,
    preferred: &Quality,
    allow_other: bool,
) -> Option<(PathBuf, Quality)> {
    if id <= 0 {
        return None;
    }
    std::iter::once(preferred.clone())
        .chain(TIERS.into_iter().filter(|q| allow_other && q != preferred))
        .find_map(|q| lookup_audio_in(dir, &cache_key(id, &q)).map(|path| (path, q)))
}

/// Use the best complete local copy, including older lower-bitrate downloads.
pub(crate) fn automatic(id: i64) -> Option<Quality> {
    automatic_in(&audio_dir(), id)
}

fn automatic_in(dir: &Path, id: i64) -> Option<Quality> {
    TIERS.into_iter().find(|tier| {
        super::audio_path_in(dir, &cache_key(id, tier))
            .metadata()
            .is_ok_and(|meta| meta.is_file() && meta.len() > 0)
    })
}

/// Do not refresh eviction timestamps just for looking ahead.
pub(crate) fn present(id: i64, tier: &Quality) -> bool {
    audio_path(id, tier)
        .metadata()
        .is_ok_and(|meta| meta.is_file() && meta.len() > 0)
}

pub(crate) fn save(song: &Song, tier: &Quality) {
    let audio = audio_path(song.id, tier);
    if audio.is_file()
        && let Ok(data) = serde_json::to_vec(&convert::song_json(song))
    {
        let _ = fs::write(audio.with_extension("meta"), data);
    }
}

fn track(key: &str) -> Option<i64> {
    let (id, tag) = key.strip_prefix('s')?.split_once('_')?;
    let id = id.parse::<i64>().ok().filter(|id| *id > 0)?;
    TIERS
        .iter()
        .find(|q| quality_tag(q) == tag && cache_key(id, q) == key)
        .map(|_| id)
}

pub(crate) fn ids() -> HashSet<i64> {
    super::list_audio_in(&audio_dir())
        .iter()
        .filter_map(|f| track(&f.key))
        .collect()
}

fn read_json(path: &Path) -> Option<Value> {
    serde_json::from_slice(&fs::read(path).ok()?).ok()
}

pub(crate) fn songs() -> Vec<Song> {
    collect(&audio_dir(), list_audio(), &crate::store::dir())
}

fn collect(dir: &Path, files: Vec<CachedTrack>, root: &Path) -> Vec<Song> {
    let mut seen = HashSet::new();
    let mut known = HashMap::new();
    let mut rows = Vec::new();
    for file in files.into_iter().rev() {
        let Some(id) = track(&file.key) else { continue };
        if !seen.insert(id) {
            continue;
        }
        rows.push((id, file.modified));
        if let Some(meta) = read_json(&dir.join(format!("{}.meta", file.key)))
            && meta["id"].as_i64() == Some(id)
        {
            known.insert(id, meta);
        }
    }
    // 0.6.4 and earlier have only song IDs in filenames. Recover metadata
    // from this device, one JSON file at a time, without calling NetEase.
    if known.len() < rows.len() {
        let lists = fs::read_dir(root.join("playlists"))
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| entry.path())
            .filter(|p| p.extension().is_some_and(|ext| ext == "json"));
        for path in [root.join("history.json"), root.join("queue.json")]
            .into_iter()
            .chain(lists)
        {
            if known.len() == rows.len() {
                break;
            }
            let Some(data) = read_json(&path) else {
                continue;
            };
            let Some(songs) = data.as_array().or_else(|| data["songs"].as_array()) else {
                continue;
            };
            for item in songs {
                let meta = item.get("song").unwrap_or(item);
                if let Some(id) = meta["id"].as_i64()
                    && seen.contains(&id)
                {
                    known.entry(id).or_insert_with(|| meta.clone());
                }
            }
        }
    }
    rows.into_iter()
        .enumerate()
        .map(|(i, (id, when))| {
            let mut song = convert::song_from_json(known.get(&id).unwrap_or(&Value::Null), i);
            song.id = id;
            if song.name.is_empty() {
                song.name = format!("歌曲 {id}");
            }
            song.added = when;
            song.file.clear();
            song.cover.url.clear();
            song.artwork.url.clear();
            song
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn watch_library_uses_only_complete_files_and_recovers_legacy_names() {
        let dir = super::super::tests::temp_dir("cached-shelf");
        let files = [
            ("s31_exhigh.audio", "x"),
            ("s31_hires.audio", "xx"),
            ("s42_standard.audio", "x"),
            ("s73_higher.part", "xxx"),
            ("s55_higher.audio", ""),
            ("other.audio", "x"),
            (
                "s31_hires.meta",
                r#"{"id":31,"name":"first","cover":"https://example.invalid/a"}"#,
            ),
            ("s31_exhigh.meta", r#"{"id":31,"name":"first"}"#),
            (
                "history.json",
                r#"[{"song":{"id":42,"name":"old","file":"file:///old"}}]"#,
            ),
        ];
        for (name, data) in files {
            fs::write(dir.join(name), data).unwrap();
        }
        let entries = super::super::list_audio_in(&dir);
        assert_eq!(automatic_in(&dir, 31), Some(Quality::Hires));
        assert_eq!(automatic_in(&dir, 42), Some(Quality::Standard));
        assert_eq!(automatic_in(&dir, 73), None);
        assert_eq!(automatic_in(&dir, 55), None);
        assert_eq!(
            find_in(&dir, 31, &Quality::Hires, true).unwrap().1,
            Quality::Hires
        );
        assert_eq!(
            find_in(&dir, 42, &Quality::Hires, true).unwrap().1,
            Quality::Standard
        );
        assert!(find_in(&dir, 42, &Quality::Hires, false).is_none());
        assert!(find_in(&dir, 73, &Quality::Hires, true).is_none());
        let rows = collect(&dir, entries, &dir);
        assert_eq!(rows.len(), 2);
        assert!(rows.iter().any(|s| s.id == 42 && s.name == "old"));
        assert!(rows.iter().any(|s| s.id == 31 && s.name == "first"));
        assert!(
            rows.iter()
                .all(|s| s.file.is_empty() && s.cover.url.is_empty())
        );
        super::super::remove_audio(&dir.join("s31_exhigh.audio")).unwrap();
        assert!(!dir.join("s31_exhigh.meta").exists());
        fs::remove_dir_all(&dir).unwrap();
    }
}
