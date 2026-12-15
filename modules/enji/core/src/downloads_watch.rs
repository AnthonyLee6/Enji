//! Lightweight watchOS stub: Apple Watch uses stream caching, not desktop downloads.
#![allow(dead_code)]

use crate::store;
use enji_protocol::enji::Song;
use ncm_api_rs::ApiClient;
use std::path::PathBuf;

pub fn dir() -> PathBuf {
    store::dir().join("Downloads")
}

pub fn holds(_url: &str) -> bool {
    false
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Origin {
    pub id: i64,
    pub album: i64,
    pub artist: i64,
}

#[derive(Default)]
pub struct Index;

impl Index {
    pub fn load() -> Self {
        Self
    }

    pub fn insert(&mut self, _url: String, _origin: Origin) {}

    pub fn remove(&mut self, _url: &str) -> bool {
        false
    }

    pub fn get(&self, _url: &str) -> Option<Origin> {
        None
    }
}

pub fn remove_download(_index: &mut Index, _url: &str) -> Result<(), String> {
    Err("手表端不支持本地下载".to_owned())
}

pub async fn fetch(
    _client: &ApiClient,
    _http: &crate::http::Client,
    _song: &Song,
    _level: &str,
    _progress: impl Fn(f64),
) -> Result<PathBuf, String> {
    Err("手表端不支持本地下载".to_owned())
}
