use std::sync::mpsc;
use std::sync::{Mutex, OnceLock};

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

use crate::config::HotkeySpec;

#[derive(Debug, Clone)]
pub enum AudioErr {
    TooShort,
    Silent,
    Device(String),
}

#[derive(Debug, Clone)]
pub enum GroqErr {
    NoKey,
    Key,
    Blocked,
    RateLimited,
    Network(String),
    Server(u16, String),
    Empty,
    Unknown(String),
}

#[derive(Debug, Clone)]
pub enum InjectOutcome {
    Inserted,
    Copied,
    NoField,
    BlockedAdmin,
    Failed(String),
}

pub enum Msg {
    TriggerDown,
    TriggerUp,
    Cancel,
    CaptureDone(HotkeySpec),
    CaptureCancelled,
    AudioDone {
        gen: u64,
        result: Result<Vec<u8>, AudioErr>,
    },
    Transcribed {
        gen: u64,
        result: Result<String, GroqErr>,
        wav: Vec<u8>,
    },
    InjectionDone {
        gen: u64,
        outcome: InjectOutcome,
        text: String,
    },
    KeyCheck {
        ok: bool,
        message: String,
    },
    OpenSettings,
}

pub const WM_APP_WAKE: u32 = WM_APP + 2;

static TX: OnceLock<mpsc::Sender<Msg>> = OnceLock::new();
static RX: OnceLock<Mutex<mpsc::Receiver<Msg>>> = OnceLock::new();
static HWND_MAIN: OnceLock<isize> = OnceLock::new();

pub fn init(hwnd: HWND) {
    let (tx, rx) = mpsc::channel();
    let _ = TX.set(tx);
    let _ = RX.set(Mutex::new(rx));
    let _ = HWND_MAIN.set(hwnd.0 as isize);
}

pub fn send(msg: Msg) {
    if let Some(tx) = TX.get() {
        let _ = tx.send(msg);
    }
    if let Some(h) = HWND_MAIN.get() {
        unsafe {
            let _ = PostMessageW(
                Some(HWND(*h as *mut core::ffi::c_void)),
                WM_APP_WAKE,
                WPARAM(0),
                LPARAM(0),
            );
        }
    }
}

pub fn drain() -> Vec<Msg> {
    let mut out = Vec::new();
    if let Some(rx) = RX.get() {
        if let Ok(rx) = rx.lock() {
            while let Ok(msg) = rx.try_recv() {
                out.push(msg);
            }
        }
    }
    out
}
