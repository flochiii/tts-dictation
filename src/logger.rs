use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::Path;
use std::sync::{Mutex, OnceLock};

use crate::util;

struct Logger {
    file: Mutex<File>,
}

static LOGGER: OnceLock<Logger> = OnceLock::new();

pub fn init() {
    let dir = util::data_dir().join("logs");
    let _ = fs::create_dir_all(&dir);
    prune(&dir);
    let path = dir.join(format!("tts-{}.log", util::today_string()));
    if let Ok(file) = OpenOptions::new().create(true).append(true).open(path) {
        let _ = LOGGER.set(Logger {
            file: Mutex::new(file),
        });
    }
    std::panic::set_hook(Box::new(|info| {
        error(&format!("PANIC: {info}"));
    }));
}

fn prune(dir: &Path) {
    let mut names: Vec<String> = fs::read_dir(dir)
        .map(|rd| {
            rd.flatten()
                .filter_map(|e| e.file_name().into_string().ok())
                .filter(|n| n.starts_with("tts-") && n.ends_with(".log"))
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    while names.len() > 10 {
        let oldest = names.remove(0);
        let _ = fs::remove_file(dir.join(oldest));
    }
}

pub fn info(msg: &str) {
    write_line("INFO", msg);
}

pub fn warn(msg: &str) {
    write_line("WARN", msg);
}

pub fn error(msg: &str) {
    write_line("ERROR", msg);
}

fn write_line(level: &str, msg: &str) {
    let line = format!("[{}] [{}] {}\n", util::now_time_string(), level, msg);
    if let Some(l) = LOGGER.get() {
        if let Ok(mut f) = l.file.lock() {
            let _ = f.write_all(line.as_bytes());
            let _ = f.flush();
        }
    } else {
        eprint!("{line}");
    }
}
