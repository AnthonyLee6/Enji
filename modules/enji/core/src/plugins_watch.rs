//! Lightweight watchOS stub: Apple Watch runs no JS plugin engine (`boa`)
//! and installs no `.enj` zip archives.
#![allow(dead_code)]

use serde_json::Value;
use std::path::PathBuf;

pub mod download {
    use super::Pack;

    pub async fn read_index(_address: &str) -> Result<String, String> {
        Err("手表端不支持插件".to_owned())
    }

    pub async fn read_package(_address: &str, _expected: &Pack) -> Result<Vec<u8>, String> {
        Err("手表端不支持插件".to_owned())
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum SettingKind {
    Boolean,
    Number { min: f64, max: f64 },
    Enum { options: Vec<String> },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Setting {
    pub id: String,
    pub label: String,
    pub kind: SettingKind,
    pub default: Value,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Action {
    pub id: String,
    pub label: String,
    pub context: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Pack {
    pub id: String,
    pub name: String,
    pub version: String,
    pub description: String,
    pub author: String,
    pub permissions: Vec<String>,
    pub platforms: Vec<String>,
    pub min_host_version: Option<String>,
    pub main: String,
    pub icon: Option<String>,
    pub settings: Vec<Setting>,
    pub actions: Vec<Action>,
}

impl Pack {
    pub fn check_compatibility(&self) -> Result<(), String> {
        Err("手表端不支持插件".to_owned())
    }

    pub fn fits_here(&self) -> bool {
        false
    }

    pub(crate) fn has(&self, _permission: &str) -> bool {
        false
    }

    pub fn platforms_label(&self) -> String {
        String::new()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Listing {
    pub pack: Pack,
    pub package: String,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Call {
    OverlayShow(String, Value),
    OverlayHide(String),
    DesktopLyricColor { primary: Option<i64>, secondary: Option<i64> },
    WantFrames(bool),
    CoverPulse(f64),
    Toast(String),
    StorageSet(String, String),
    Log(String),
    QueuePage { request_id: String, offset: usize, limit: usize },
    LyricsTimeline { request_id: String, playback_token: String, offset: usize, limit: usize },
    PlaybackControl { operation: String, playback_token: String, seconds: Option<f64> },
    SuggestTrackGain { source_key: String, gain_db: f64 },
}

#[derive(Default)]
pub struct Plugins;

impl Plugins {
    pub fn start(_enabled: &[String]) -> (Self, Vec<String>) {
        (Self, Vec::new())
    }

    pub fn set_running(&mut self, _id: &str, _on: bool) -> Result<(), String> {
        Ok(())
    }

    pub fn is_running(&self, _id: &str) -> bool {
        false
    }

    pub fn has_permission(&self, _id: &str, _permission: &str) -> bool {
        false
    }

    pub fn wants_audio(&self) -> bool {
        false
    }

    pub fn wants_frames(&self) -> bool {
        false
    }

    pub fn send_frame(&mut self, _data: &Value) {}

    pub fn is_empty(&self) -> bool {
        true
    }

    pub fn send(&mut self, _event: &str, _data: &Value, _snapshot: &Value) {}

    pub fn set_setting(&mut self, _plugin: &str, _key: &str, _value: Value) -> Result<(), String> {
        Ok(())
    }

    pub fn dispatch_action(
        &mut self,
        _plugin: &str,
        _id: &str,
        _context: &str,
        _track: &Value,
        _snapshot: &Value,
    ) -> Result<(), String> {
        Ok(())
    }

    pub fn reply_page(
        &mut self,
        _plugin: &str,
        _kind: &str,
        _request_id: &str,
        _result: Result<Value, &str>,
        _snapshot: &Value,
    ) {
    }

    pub fn calls(&mut self) -> Vec<(String, Call)> {
        Vec::new()
    }
}

pub fn installed() -> Vec<(Pack, PathBuf)> {
    Vec::new()
}

pub fn remove(_id: &str) {}

pub fn unpack(_package: &[u8]) -> Result<Pack, String> {
    Err("手表端不支持插件".to_owned())
}

pub fn unpack_for(_package: &[u8], _expected: &Pack) -> Result<Pack, String> {
    Err("手表端不支持插件".to_owned())
}

pub fn setting_values(_pack: &Pack) -> Value {
    Value::Object(Default::default())
}

pub fn is_newer(_offered: &str, _installed: &str) -> bool {
    false
}

pub fn indexes() -> Vec<String> {
    Vec::new()
}

pub fn listings(_index: &str, _text: &str) -> Vec<Listing> {
    Vec::new()
}

pub fn overlay(_spec: &Value) -> bern::overlay::Overlay {
    bern::overlay::Overlay {
        lines: Vec::new(),
        place: bern::overlay::Place::Free,
        locked: true,
        buttons: Vec::new(),
    }
}

pub fn overlay_style(_spec: &Value) -> bern::overlay::TextStyle {
    bern::overlay::TextStyle::default()
}

pub fn overlay_id(plugin: &str, id: &str) -> String {
    format!("plugin:{plugin}:{id}")
}
