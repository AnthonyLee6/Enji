//! Lightweight watchOS stub: Apple Watch does not show lyrics or Japanese
//! furigana annotations, avoiding the 810 KB embedded `jp_lexicon.zip` and `zip`.
#![allow(dead_code)]

use serde_json::Value;

#[derive(Debug, Clone, PartialEq)]
pub struct Ruby {
    pub start: usize,
    pub end: usize,
    pub reading: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Line {
    pub time: f64,
    pub text: String,
    pub translation: Option<String>,
    pub ruby: Vec<Ruby>,
    pub words: Vec<Word>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Word {
    pub time: f64,
    pub length: f64,
    pub end: usize,
}

impl Line {
    pub fn ruby(&self) -> String {
        String::new()
    }

    pub fn path(&self) -> String {
        String::new()
    }
}

pub fn of_answer(_body: &Value, _by_word: bool) -> Vec<Line> {
    Vec::new()
}

pub fn parse(_lrc: &str, _translation: &str) -> Vec<Line> {
    Vec::new()
}
