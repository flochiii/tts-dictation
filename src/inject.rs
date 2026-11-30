use std::thread;
use std::time::Duration;

use windows::Win32::Foundation::HWND;

use crate::bus::{self, InjectOutcome, Msg};
use crate::config::{InsertMode, Settings};
use crate::{logger, uia, util};

pub fn spawn(gen: u64, text: String, target: isize, settings: Settings) {
    thread::spawn(move || {
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            perform(&text, target, &settings)
        }))
        .unwrap_or_else(|_| {
            logger::error("injection thread panicked");
            InjectOutcome::Failed("internal error".into())
        });
        logger::info(&format!("injection outcome: {outcome:?}"));
        bus::send(Msg::InjectionDone {
            gen,
            outcome,
            text,
        });
    });
}

fn perform(text: &str, target: isize, s: &Settings) -> InjectOutcome {
    if s.insert_mode == InsertMode::CopyOnly {
        return if util::set_clipboard_text(text) {
            InjectOutcome::Copied
        } else {
            InjectOutcome::Failed("clipboard".into())
        };
    }

    let hwnd = HWND(target as *mut core::ffi::c_void);
    let pid = util::hwnd_pid(hwnd);
    let target_elev = util::process_elevated(pid);
    let self_elev = util::process_elevated(util::current_pid()).unwrap_or(false);
    if target_elev == Some(true) && !self_elev {
        let _ = util::set_clipboard_text(text);
        return InjectOutcome::BlockedAdmin;
    }

    let probe = uia::probe(target);
    logger::info(&format!("uia probe={probe:?} pid={pid}"));
    if probe == uia::Probe::NotEditable {
        let _ = util::set_clipboard_text(text);
        return InjectOutcome::NoField;
    }

    // Never inject while the trigger chord is still physically held.
    for _ in 0..75 {
        let held = util::key_down(0x11)
            || util::key_down(0x10)
            || util::key_down(0x12)
            || util::key_down(0x5B)
            || util::key_down(0x5C);
        if !held {
            break;
        }
        thread::sleep(Duration::from_millis(20));
    }

    let prev = if s.restore_clipboard {
        util::get_clipboard_text()
    } else {
        None
    };
    if !util::set_clipboard_text(text) {
        return InjectOutcome::Failed("clipboard".into());
    }
    let seq = util::clipboard_seq();

    let class = util::window_class_name(hwnd).to_lowercase();
    let console = class.contains("consolewindowclass")
        || class.contains("cascadia")
        || class.contains("mintty")
        || class.contains("putty");

    if console {
        util::send_combo(&[0x10], 0x2D); // Shift+Insert
    } else {
        util::send_combo(&[0x11], 0x56); // Ctrl+V
    }
    thread::sleep(Duration::from_millis(300));

    let mut inserted = true;
    if probe == uia::Probe::Editable {
        if let Some(value) = uia::focused_text() {
            let probe_txt = normalize(&text.chars().take(16).collect::<String>());
            let mut found = normalize(&value).contains(&probe_txt);
            if !found {
                if console {
                    util::send_combo(&[0x11], 0x56);
                } else {
                    util::send_combo(&[0x10], 0x2D);
                }
                thread::sleep(Duration::from_millis(300));
                if let Some(v2) = uia::focused_text() {
                    found = normalize(&v2).contains(&probe_txt);
                }
            }
            inserted = found;
        }
    }

    if s.restore_clipboard {
        if let Some(prev_text) = prev {
            if util::clipboard_seq() == seq {
                let _ = util::set_clipboard_text(&prev_text);
            }
        }
    }

    if inserted {
        InjectOutcome::Inserted
    } else {
        InjectOutcome::Failed("verify".into())
    }
}

fn normalize(s: &str) -> String {
    s.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}
