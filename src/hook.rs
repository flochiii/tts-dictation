use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::Mutex;
use std::thread;
use std::time::Duration;

use windows::Win32::Foundation::*;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::bus::{self, Msg};
use crate::config::HotkeySpec;
use crate::{logger, util};

static SPEC: Mutex<HotkeySpec> = Mutex::new(HotkeySpec {
    vk: 0xA1,
    ctrl: false,
    alt: false,
    shift: false,
    win: false,
});
static CAPTURE: AtomicBool = AtomicBool::new(false);
static OVERLAY_MODE: AtomicU8 = AtomicU8::new(0);
static HELD: AtomicBool = AtomicBool::new(false);

struct CapState {
    mods: Vec<u32>,
}

static CAP_STATE: Mutex<CapState> = Mutex::new(CapState { mods: Vec::new() });

pub fn set_spec(spec: HotkeySpec) {
    if let Ok(mut s) = SPEC.lock() {
        *s = spec;
    }
}

pub fn set_capture(on: bool) {
    if on {
        if let Ok(mut st) = CAP_STATE.lock() {
            st.mods.clear();
        }
    }
    CAPTURE.store(on, Ordering::SeqCst);
}

pub fn set_overlay_mode(mode: u8) {
    OVERLAY_MODE.store(mode, Ordering::SeqCst);
}

pub fn start() {
    thread::spawn(run_hook);
}

fn current_mods() -> (bool, bool, bool, bool) {
    let ctrl = util::key_down(0x11);
    let alt = util::key_down(0x12);
    let shift = util::key_down(0x10);
    let win = util::key_down(0x5B) || util::key_down(0x5C);
    (ctrl, alt, shift, win)
}

fn mods_ok(spec: &HotkeySpec, ctrl: bool, alt: bool, shift: bool, win: bool) -> bool {
    let ig_ctrl = matches!(spec.vk, 0x11 | 0xA2 | 0xA3);
    let ig_alt = matches!(spec.vk, 0x12 | 0xA4 | 0xA5);
    let ig_shift = matches!(spec.vk, 0x10 | 0xA0 | 0xA1);
    let ig_win = matches!(spec.vk, 0x5B | 0x5C);
    (ig_ctrl || spec.ctrl == ctrl)
        && (ig_alt || spec.alt == alt)
        && (ig_shift || spec.shift == shift)
        && (ig_win || spec.win == win)
}

unsafe extern "system" fn hook_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code < 0 {
        return CallNextHookEx(None, code, wparam, lparam);
    }
    let kb = &*(lparam.0 as *const KBDLLHOOKSTRUCT);
    if kb.dwExtraInfo == util::MARKER {
        return CallNextHookEx(None, code, wparam, lparam);
    }
    let msg = wparam.0 as u32;
    let is_down = msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN;
    let is_up = msg == WM_KEYUP || msg == WM_SYSKEYUP;
    if !is_down && !is_up {
        return CallNextHookEx(None, code, wparam, lparam);
    }
    let vk = kb.vkCode;

    if CAPTURE.load(Ordering::SeqCst) {
        if vk == 0x1B && is_down {
            set_capture(false);
            bus::send(Msg::CaptureCancelled);
            return LRESULT(1);
        }
        if is_down {
            if util::is_modifier_vk(vk) {
                if let Ok(mut st) = CAP_STATE.lock() {
                    if !st.mods.contains(&vk) {
                        st.mods.push(vk);
                    }
                }
                return LRESULT(1);
            }
            let (ctrl, alt, shift, win) = current_mods();
            let spec = HotkeySpec {
                vk,
                ctrl,
                alt,
                shift,
                win,
            };
            set_capture(false);
            logger::info(&format!("hotkey captured: {}", spec.display()));
            bus::send(Msg::CaptureDone(spec));
            return LRESULT(1);
        } else {
            if util::is_modifier_vk(vk) {
                let mut last = None;
                if let Ok(mut st) = CAP_STATE.lock() {
                    st.mods.retain(|m| *m != vk);
                    if st.mods.is_empty() {
                        last = Some(vk);
                    }
                }
                if let Some(vk) = last {
                    let spec = HotkeySpec {
                        vk,
                        ctrl: false,
                        alt: false,
                        shift: false,
                        win: false,
                    };
                    set_capture(false);
                    logger::info(&format!("hotkey captured: {}", spec.display()));
                    bus::send(Msg::CaptureDone(spec));
                }
                return LRESULT(1);
            }
            return LRESULT(1);
        }
    }

    let mode = OVERLAY_MODE.load(Ordering::SeqCst);

    if is_down && vk == 0x1B && mode != 0 {
        bus::send(Msg::Cancel);
        return LRESULT(1);
    }

    let spec = match SPEC.lock() {
        Ok(s) => *s,
        Err(_) => return CallNextHookEx(None, code, wparam, lparam),
    };

    if vk == spec.vk {
        if is_down {
            let (ctrl, alt, shift, win) = current_mods();
            if mods_ok(&spec, ctrl, alt, shift, win) {
                if HELD.swap(true, Ordering::SeqCst) {
                    return LRESULT(1);
                }
                bus::send(Msg::TriggerDown);
                if matches!(spec.vk, 0x5B | 0x5C | 0x12 | 0xA4 | 0xA5) {
                    util::menu_mask();
                }
                return LRESULT(1);
            }
        } else if HELD.swap(false, Ordering::SeqCst) {
            bus::send(Msg::TriggerUp);
            return LRESULT(1);
        }
    }

    CallNextHookEx(None, code, wparam, lparam)
}

fn run_hook() {
    unsafe {
        let hook = SetWindowsHookExW(WH_KEYBOARD_LL, Some(hook_proc), Some(util::hinstance()), 0);
        let _hook = match hook {
            Ok(h) => {
                logger::info("keyboard hook installed");
                h
            }
            Err(e) => {
                logger::error(&format!("keyboard hook failed: {e}"));
                return;
            }
        };
        let mut msg = MSG::default();
        loop {
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            thread::sleep(Duration::from_millis(5));
        }
    }
}
