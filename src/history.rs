use std::fs::{self, OpenOptions};
use std::io::Write;

use serde::{Deserialize, Serialize};

use crate::{logger, util};

#[derive(Serialize, Deserialize, Clone)]
pub struct Entry {
    #[serde(default)]
    pub ts: i64,
    #[serde(default)]
    pub time: String,
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub dur_ms: u64,
    #[serde(default)]
    pub app: String,
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub status: String,
}

fn path() -> std::path::PathBuf {
    util::data_dir().join("history.jsonl")
}

pub fn append(mut entry: Entry) {
    util::ensure_dirs();
    if entry.ts == 0 {
        entry.ts = util::now_unix();
    }
    if entry.time.is_empty() {
        entry.time = util::now_time_short();
    }
    match serde_json::to_string(&entry) {
        Ok(line) => {
            match OpenOptions::new()
                .create(true)
                .append(true)
                .open(path())
            {
                Ok(mut f) => {
                    let _ = writeln!(f, "{line}");
                }
                Err(e) => logger::warn(&format!("history append: {e}")),
            }
        }
        Err(e) => logger::warn(&format!("history serialize: {e}")),
    }
    trim();
}

fn trim() {
    let Ok(text) = fs::read_to_string(path()) else {
        return;
    };
    let count = text.lines().count();
    if count <= 2000 {
        return;
    }
    let keep: Vec<&str> = text.lines().skip(count - 1500).collect();
    let _ = fs::write(path(), keep.join("\n") + "\n");
}

pub fn load_all() -> Vec<Entry> {
    let Ok(text) = fs::read_to_string(path()) else {
        return Vec::new();
    };
    let mut out: Vec<Entry> = text
        .lines()
        .filter_map(|l| serde_json::from_str::<Entry>(l).ok())
        .collect();
    out.reverse();
    out
}

pub fn clear() {
    let _ = fs::remove_file(path());
}
