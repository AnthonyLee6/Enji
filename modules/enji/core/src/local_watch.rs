//! Lightweight watchOS stub: Apple Watch has no local music folder scanner,
//! tag parser (`lofty`), CJK charset table (`encoding_rs`) or cover transcoder (`image`).
#![allow(dead_code)]

use crate::{audio::loudness::Info, lyrics};
use enji_protocol::enji::Song;
use std::{
    io::{self, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, Default)]
pub struct Track {
    pub url: String,
    pub name: String,
    pub folder: String,
    pub lyrics: Option<String>,
    pub hash: String,
    pub title: String,
    pub artists: String,
    pub album: String,
    pub seconds: f64,
    pub cover: Option<PathBuf>,
    pub online_cover: String,
    pub netease_id: i64,
    pub netease_album: i64,
    pub netease_artist: i64,
    pub matched: String,
    pub added: i64,
}

impl Track {
    pub fn loudness(&self) -> (Option<String>, Option<Info>) {
        (None, None)
    }
}

#[derive(Clone, Debug, Default)]
pub struct Library {
    pub folders: Vec<Folder>,
    pub tracks: Vec<Track>,
    pub default_music_seeded: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Folder {
    pub url: String,
    pub name: String,
    pub auto_scan: bool,
}

impl Folder {
    pub fn new(url: String) -> Self {
        Self { url, name: String::new(), auto_scan: false }
    }

    pub fn new_auto(url: String, label: Option<String>) -> Self {
        Self { url, name: label.unwrap_or_default(), auto_scan: true }
    }

    pub fn place(&self) -> String {
        String::new()
    }
}

pub fn auto_scan_roots() -> Vec<Folder> {
    Vec::new()
}

impl Library {
    pub fn load() -> Self {
        Self::default()
    }

    pub fn remove_track(&mut self, _url: &str) -> bool {
        false
    }

    pub fn save(&self) {}

    pub fn scan(&self, _now: i64, _report: impl Fn(Vec<Track>, usize, usize)) -> Library {
        Library::default()
    }
}

pub fn tidy_covers(_library: &Library) {}

pub struct AudioFile;

pub fn open_audio(_url: &str) -> io::Result<AudioFile> {
    Err(io::Error::new(io::ErrorKind::Unsupported, "手表端不支持本地音频文件"))
}

impl AudioFile {
    pub fn len(&self) -> u64 {
        0
    }

    pub fn revision_matches(&self, _url: &str, _key: Option<&str>) -> bool {
        false
    }
}

impl Read for AudioFile {
    fn read(&mut self, _out: &mut [u8]) -> io::Result<usize> {
        Ok(0)
    }
}

impl Seek for AudioFile {
    fn seek(&mut self, _pos: SeekFrom) -> io::Result<u64> {
        Ok(0)
    }
}

pub fn opened_loudness(
    _track: Option<&Track>,
    _url: &str,
    _name: &str,
    _file: &mut AudioFile,
) -> io::Result<(Option<String>, Option<Info>)> {
    Ok((None, None))
}

pub fn format(_url: &str, _name: &str) -> String {
    String::new()
}

pub fn artwork(_url: &str, _name: &str) -> Option<PathBuf> {
    None
}

pub fn lyrics(_url: &str, _name: &str, _beside: Option<&str>) -> Vec<lyrics::Line> {
    Vec::new()
}

pub fn file_url(path: &Path) -> String {
    format!("file://{}", path.display())
}

pub fn id(_hash: &str) -> i64 {
    -1
}

pub fn song(_track: &Track, _index: usize) -> Song {
    enji_kit::convert::song_from_json(&serde_json::Value::Null, _index)
}

pub fn library_songs(_tracks: &[Track]) -> Vec<Song> {
    Vec::new()
}
