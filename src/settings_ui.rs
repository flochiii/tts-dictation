use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::Mutex;

use windows::core::{w, BOOL, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_USE_IMMERSIVE_DARK_MODE};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::Controls::{
    DRAWITEMSTRUCT, EM_SETLIMITTEXT, MEASUREITEMSTRUCT, ODS_COMBOBOXEDIT, ODS_SELECTED, ODT_BUTTON,
    ODT_COMBOBOX, SetWindowTheme,
};
use windows::Win32::UI::HiDpi::GetDpiForSystem;
use windows::Win32::UI::Input::KeyboardAndMouse::SetFocus;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::config::{ActivationMode, HotkeySpec, InsertMode, Settings, SpeechLang, UiLang};
use crate::i18n::Strings;
use crate::{app, audio, autostart, config, groq, history_ui, hook, logger, util};

const WM_SET_CAPTURE: u32 = WM_APP + 10;
const WM_SET_CAPTURE_CANCEL: u32 = WM_APP + 11;
const WM_SET_KEY_RESULT: u32 = WM_APP + 12;

const ID_API: i32 = 1001;
const ID_CHECK: i32 = 1002;
const ID_GETKEY: i32 = 1003;
const ID_MODEL: i32 = 1004;
const ID_SPEECH: i32 = 1005;
const ID_PROMPT: i32 = 1006;
const ID_HOTKEY: i32 = 1007;
const ID_CHANGE: i32 = 1008;
const ID_MODE: i32 = 1010;
const ID_INSERT: i32 = 1011;
const ID_MIC: i32 = 1012;
const ID_REFRESH: i32 = 1013;
const ID_MAX: i32 = 1014;
const ID_RESTORE: i32 = 1015;
const ID_SOUNDS: i32 = 1016;
const ID_UILANG: i32 = 1017;
const ID_HISTORY: i32 = 1018;
const ID_OPENHIST: i32 = 1019;
const ID_OPENLOGS: i32 = 1020;
const ID_OPENDATA: i32 = 1021;
const ID_AUTOSTART: i32 = 1022;
const ID_PRIORITY: i32 = 1023;
const ID_SAVE: i32 = 1024;
const ID_CLOSE: i32 = 1025;

const SPEECH_LANGS: &[(SpeechLang, &str)] = &[
    (SpeechLang::En, "English"),
    (SpeechLang::Uk, "Українська"),
    (SpeechLang::Ru, "Русский"),
    (SpeechLang::Es, "Español"),
    (SpeechLang::Fr, "Français"),
    (SpeechLang::De, "Deutsch"),
    (SpeechLang::It, "Italiano"),
    (SpeechLang::Pt, "Português"),
    (SpeechLang::Nl, "Nederlands"),
    (SpeechLang::Pl, "Polski"),
    (SpeechLang::Tr, "Türkçe"),
    (SpeechLang::Ar, "العربية"),
    (SpeechLang::Hi, "हिन्दी"),
    (SpeechLang::Ja, "日本語"),
    (SpeechLang::Ko, "한국어"),
    (SpeechLang::Zh, "中文"),
];

static OPEN: AtomicBool = AtomicBool::new(false);
static HWND_SETTINGS: AtomicIsize = AtomicIsize::new(0);
static CAPTURING: AtomicBool = AtomicBool::new(false);
static PENDING_SPEC: Mutex<Option<HotkeySpec>> = Mutex::new(None);
static KEY_RESULT: Mutex<Option<(bool, String)>> = Mutex::new(None);

#[derive(Clone, Copy, PartialEq)]
enum Tone {
    Normal,
    Ok,
    Err,
}

fn rgbv(r: u8, g: u8, b: u8) -> COLORREF {
    COLORREF(r as u32 | ((g as u32) << 8) | ((b as u32) << 16))
}

const BG: COLORREF = COLORREF(0x00151214);
const FIELD: COLORREF = COLORREF(0x00241E21);
const TEXT: COLORREF = COLORREF(0x00F5F4F2);
const HEADER: COLORREF = COLORREF(0x00AEA4A9);
const ACCENT: COLORREF = COLORREF(0x00FFBCD0);
const ON_ACCENT: COLORREF = COLORREF(0x00721E38);
const OK_COLOR: COLORREF = COLORREF(0x0094D87F);
const ERR_COLOR: COLORREF = COLORREF(0x00ABB4FF);
const WARN_COLOR: COLORREF = COLORREF(0x004FD5FF);

struct Fonts {
    body: HFONT,
    bold: HFONT,
    small: HFONT,
}

struct Ui {
    settings: Settings,
    st: &'static Strings,
    scale: f32,
    pending_spec: Option<HotkeySpec>,
    tone: Tone,
    key_tone: Tone,
    mics: Vec<(String, String)>,
    fonts: Fonts,
    checks: [(i32, bool); 5],
    hbr_bg: HBRUSH,
    hbr_field: HBRUSH,
    h_api: HWND,
    h_key_status: HWND,
    h_model: HWND,
    h_speech: HWND,
    h_prompt: HWND,
    h_hotkey: HWND,
    h_cap: HWND,
    h_mode: HWND,
    h_insert: HWND,
    h_mic: HWND,
    h_max: HWND,
    h_restore: HWND,
    h_sounds: HWND,
    h_uilang: HWND,
    h_history: HWND,
    h_autostart: HWND,
    h_priority: HWND,
    h_status: HWND,
    headers: [HWND; 5],
}

impl Ui {
    fn new(settings: Settings) -> Ui {
        let st = crate::i18n::strings(settings.ui_lang);
        let mics = audio::list_devices();
        let checks = [
            (ID_RESTORE, settings.restore_clipboard),
            (ID_SOUNDS, settings.sounds),
            (ID_HISTORY, settings.history_enabled),
            (ID_AUTOSTART, settings.autostart),
            (ID_PRIORITY, settings.high_priority),
        ];
        unsafe {
            Ui {
                settings,
                st,
                scale: 1.0,
                pending_spec: None,
                tone: Tone::Normal,
                key_tone: Tone::Normal,
                mics,
                fonts: Fonts {
                    body: HFONT::default(),
                    bold: HFONT::default(),
                    small: HFONT::default(),
                },
                checks,
                hbr_bg: CreateSolidBrush(BG),
                hbr_field: CreateSolidBrush(FIELD),
                h_api: HWND::default(),
                h_key_status: HWND::default(),
                h_model: HWND::default(),
                h_speech: HWND::default(),
                h_prompt: HWND::default(),
                h_hotkey: HWND::default(),
                h_cap: HWND::default(),
                h_mode: HWND::default(),
                h_insert: HWND::default(),
                h_mic: HWND::default(),
                h_max: HWND::default(),
                h_restore: HWND::default(),
                h_sounds: HWND::default(),
                h_uilang: HWND::default(),
                h_history: HWND::default(),
                h_autostart: HWND::default(),
                h_priority: HWND::default(),
                h_status: HWND::default(),
                headers: [HWND::default(); 5],
            }
        }
    }

    fn check(&self, id: i32) -> bool {
        self.checks
            .iter()
            .find(|(i, _)| *i == id)
            .map(|(_, v)| *v)
            .unwrap_or(false)
    }

    fn set_check(&mut self, id: i32, on: bool) {
        if let Some(e) = self.checks.iter_mut().find(|(i, _)| *i == id) {
            e.1 = on;
        }
    }

    fn check_hwnd(&self, id: i32) -> HWND {
        match id {
            ID_RESTORE => self.h_restore,
            ID_SOUNDS => self.h_sounds,
            ID_HISTORY => self.h_history,
            ID_AUTOSTART => self.h_autostart,
            ID_PRIORITY => self.h_priority,
            _ => HWND::default(),
        }
    }
}

pub fn show() {
    if OPEN.swap(true, Ordering::SeqCst) {
        let h = HWND_SETTINGS.load(Ordering::SeqCst);
        if h != 0 {
            unsafe {
                let hwnd = HWND(h as *mut core::ffi::c_void);
                if IsIconic(hwnd).as_bool() {
                    let _ = ShowWindow(hwnd, SW_RESTORE);
                }
                let _ = SetForegroundWindow(hwnd);
            }
        }
        return;
    }
    std::thread::spawn(|| unsafe {
        if !run_window() {
            OPEN.store(false, Ordering::SeqCst);
        }
    });
}

pub fn is_open() -> bool {
    OPEN.load(Ordering::SeqCst)
}

pub fn on_capture_done(spec: HotkeySpec) {
    CAPTURING.store(false, Ordering::SeqCst);
    if let Ok(mut p) = PENDING_SPEC.lock() {
        *p = Some(spec);
    }
    post_to_window(WM_SET_CAPTURE);
}

pub fn on_capture_cancelled() {
    CAPTURING.store(false, Ordering::SeqCst);
    post_to_window(WM_SET_CAPTURE_CANCEL);
}

pub fn on_key_check(ok: bool, message: String) {
    if let Ok(mut r) = KEY_RESULT.lock() {
        *r = Some((ok, message));
    }
    post_to_window(WM_SET_KEY_RESULT);
}

fn post_to_window(msg: u32) {
    let h = HWND_SETTINGS.load(Ordering::SeqCst);
    if h != 0 {
        unsafe {
            let hwnd = HWND(h as *mut core::ffi::c_void);
            let _ = PostMessageW(Some(hwnd), msg, WPARAM(0), LPARAM(0));
        }
    }
}

unsafe fn ui_mut<'a>(hwnd: HWND) -> Option<&'a mut Ui> {
    let p = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut Ui;
    if p.is_null() {
        None
    } else {
        Some(&mut *p)
    }
}

unsafe fn run_window() -> bool {
    let hinst = util::hinstance();
    let wc = WNDCLASSW {
        style: CS_HREDRAW | CS_VREDRAW,
        lpfnWndProc: Some(settings_proc),
        cbClsExtra: 0,
        cbWndExtra: 0,
        hInstance: hinst,
        hIcon: crate::tray::load_icon(),
        hCursor: HCURSOR::default(),
        hbrBackground: HBRUSH::default(),
        lpszMenuName: PCWSTR::null(),
        lpszClassName: w!("TTS.SettingsWnd"),
    };
    let _ = RegisterClassW(&wc);

    let scale = GetDpiForSystem() as f32 / 96.0;
    let cw = (780.0 * scale) as i32;
    let ch = (560.0 * scale) as i32;
    let style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX;
    let mut rc = RECT {
        left: 0,
        top: 0,
        right: cw,
        bottom: ch,
    };
    let _ = AdjustWindowRectEx(&mut rc, style, false, WINDOW_EX_STYLE(0));
    let ww = rc.right - rc.left;
    let wh = rc.bottom - rc.top;
    let x = (GetSystemMetrics(SM_CXSCREEN) - ww) / 2;
    let y = (GetSystemMetrics(SM_CYSCREEN) - wh) / 2 - (30.0 * scale) as i32;

    let mut ui = Box::new(Ui::new(Settings::load()));
    ui.scale = scale;
    let title = util::wide(ui.st.settings_title);
    let hwnd = match CreateWindowExW(
        WS_EX_CONTROLPARENT,
        w!("TTS.SettingsWnd"),
        PCWSTR(title.as_ptr()),
        style,
        x,
        y,
        ww,
        wh,
        None,
        None,
        Some(hinst),
        Some(Box::into_raw(ui) as *const core::ffi::c_void),
    ) {
        Ok(h) => h,
        Err(e) => {
            logger::error(&format!("settings window create failed: {e}"));
            return false;
        }
    };

    HWND_SETTINGS.store(hwnd.0 as isize, Ordering::SeqCst);
    let dark = BOOL::from(true);
    let _ = DwmSetWindowAttribute(
        hwnd,
        DWMWA_USE_IMMERSIVE_DARK_MODE,
        &dark as *const _ as *const core::ffi::c_void,
        std::mem::size_of::<BOOL>() as u32,
    );
    let _ = ShowWindow(hwnd, SW_SHOW);
    let _ = SetForegroundWindow(hwnd);

    let mut msg = MSG::default();
    while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
        if !IsDialogMessageW(hwnd, &msg).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    true
}

unsafe fn mkfont(px: f32, weight: i32) -> HFONT {
    CreateFontW(
        -(px as i32),
        0,
        0,
        0,
        weight,
        0,
        0,
        0,
        DEFAULT_CHARSET,
        OUT_DEFAULT_PRECIS,
        CLIP_DEFAULT_PRECIS,
        CLEARTYPE_QUALITY,
        0,
        w!("Segoe UI"),
    )
}

unsafe fn mk(
    parent: HWND,
    class: PCWSTR,
    label: &str,
    style: u32,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    id: i32,
) -> HWND {
    let t = util::wide(label);
    CreateWindowExW(
        WINDOW_EX_STYLE(0),
        class,
        PCWSTR(t.as_ptr()),
        WINDOW_STYLE(style),
        x,
        y,
        w,
        h,
        Some(parent),
        Some(HMENU(id as isize as *mut core::ffi::c_void)),
        Some(util::hinstance()),
        None,
    )
    .unwrap_or_default()
}

unsafe fn set_font(h: HWND, f: HFONT) {
    if !h.is_invalid() {
        SendMessageW(h, WM_SETFONT, Some(WPARAM(f.0 as usize)), Some(LPARAM(1)));
    }
}

unsafe fn theme_combo(h: HWND) {
    if !h.is_invalid() {
        let _ = SetWindowTheme(h, w!("DarkMode_CFD"), PCWSTR::null());
    }
}

unsafe fn set_text(h: HWND, s: &str) {
    if h.is_invalid() {
        return;
    }
    let w = util::wide(s);
    let _ = SetWindowTextW(h, PCWSTR(w.as_ptr()));
}

unsafe fn get_text(h: HWND) -> String {
    let mut buf = [0u16; 2048];
    let n = GetWindowTextW(h, &mut buf);
    if n <= 0 {
        String::new()
    } else {
        String::from_utf16_lossy(&buf[..n as usize])
    }
}

unsafe fn toggle_check(ui: &mut Ui, id: i32) {
    let on = !ui.check(id);
    ui.set_check(id, on);
    let h = ui.check_hwnd(id);
    if !h.is_invalid() {
        let _ = InvalidateRect(Some(h), None, true);
    }
}

unsafe fn add_item(combo: HWND, s: &str) {
    let w = util::wide(s);
    SendMessageW(
        combo,
        CB_ADDSTRING,
        Some(WPARAM(0)),
        Some(LPARAM(w.as_ptr() as isize)),
    );
}

unsafe fn combo_sel(combo: HWND) -> usize {
    let r = SendMessageW(combo, CB_GETCURSEL, Some(WPARAM(0)), Some(LPARAM(0))).0;
    if r < 0 {
        0
    } else {
        r as usize
    }
}

unsafe fn select_combo(combo: HWND, idx: usize) {
    SendMessageW(combo, CB_SETCURSEL, Some(WPARAM(idx)), Some(LPARAM(0)));
}

fn tone_color(t: Tone) -> COLORREF {
    match t {
        Tone::Normal => TEXT,
        Tone::Ok => OK_COLOR,
        Tone::Err => ERR_COLOR,
    }
}

unsafe fn set_status(ui: &mut Ui, text: &str, tone: Tone) {
    ui.tone = tone;
    set_text(ui.h_status, text);
    let parent = GetParent(ui.h_status).unwrap_or_default();
    if !parent.is_invalid() {
        let _ = InvalidateRect(Some(parent), None, true);
    }
}

unsafe fn set_key_status(ui: &mut Ui, text: &str, tone: Tone) {
    ui.key_tone = tone;
    set_text(ui.h_key_status, text);
}

unsafe fn header(parent: HWND, label: &str, x: i32, y: i32, w: i32, font: HFONT) -> HWND {
    let h = mk(
        parent,
        w!("STATIC"),
        &label.to_uppercase(),
        WS_CHILD.0 | WS_VISIBLE.0,
        x,
        y,
        w,
        18,
        0,
    );
    set_font(h, font);
    h
}

unsafe fn label(parent: HWND, label: &str, x: i32, y: i32, w: i32, font: HFONT) -> HWND {
    let h = mk(
        parent,
        w!("STATIC"),
        label,
        WS_CHILD.0 | WS_VISIBLE.0,
        x,
        y,
        w,
        18,
        0,
    );
    set_font(h, font);
    h
}

unsafe fn init_controls(hwnd: HWND, ui: &mut Ui) {
    let s = ui.scale;
    let p = |v: i32| (v as f32 * s) as i32;
    let st = ui.st;

    ui.fonts = Fonts {
        body: mkfont(14.0 * s, 400),
        bold: mkfont(14.0 * s, 600),
        small: mkfont(12.0 * s, 400),
    };
    let body = ui.fonts.body;
    let bold = ui.fonts.bold;
    let small = ui.fonts.small;

    let base = (WS_CHILD.0 | WS_VISIBLE.0) as u32;
    let edit_style = base | WS_TABSTOP.0 | WS_BORDER.0 | ES_AUTOHSCROLL as u32;
    let combo_style = base
        | WS_TABSTOP.0
        | WS_VSCROLL.0
        | CBS_DROPDOWNLIST as u32
        | CBS_OWNERDRAWFIXED as u32
        | CBS_HASSTRINGS as u32;
    let chk_style = base | WS_TABSTOP.0 | BS_OWNERDRAW as u32;
    let btn_style = base | WS_TABSTOP.0 | BS_OWNERDRAW as u32;

    // ----- left column: Groq API -----
    ui.headers[0] = header(hwnd, st.sec_api, p(20), p(18), p(372), bold);
    label(hwnd, st.lbl_api_key, p(20), p(44), p(372), body);
    ui.h_api = mk(
        hwnd,
        w!("EDIT"),
        "",
        edit_style | ES_PASSWORD as u32,
        p(20),
        p(62),
        p(156),
        p(30),
        ID_API,
    );
    set_font(ui.h_api, body);
    SendMessageW(ui.h_api, EM_SETLIMITTEXT, Some(WPARAM(300)), Some(LPARAM(0)));
    let h_check = mk(
        hwnd,
        w!("BUTTON"),
        st.btn_check,
        btn_style,
        p(184),
        p(62),
        p(82),
        p(30),
        ID_CHECK,
    );
    set_font(h_check, small);
    let h_get = mk(
        hwnd,
        w!("BUTTON"),
        st.btn_get_key,
        btn_style,
        p(272),
        p(62),
        p(100),
        p(30),
        ID_GETKEY,
    );
    set_font(h_get, small);

    ui.h_key_status = mk(
        hwnd,
        w!("STATIC"),
        "",
        base,
        p(20),
        p(98),
        p(372),
        p(18),
        0,
    );
    set_font(ui.h_key_status, small);

    label(hwnd, st.lbl_model, p(20), p(124), p(372), body);
    ui.h_model = mk(
        hwnd,
        w!("COMBOBOX"),
        "",
        combo_style,
        p(20),
        p(142),
        p(372),
        p(160),
        ID_MODEL,
    );
    set_font(ui.h_model, body);

    label(hwnd, st.lbl_speech, p(20), p(178), p(180), body);
    ui.h_speech = mk(
        hwnd,
        w!("COMBOBOX"),
        "",
        combo_style,
        p(20),
        p(196),
        p(180),
        p(140),
        ID_SPEECH,
    );
    set_font(ui.h_speech, body);
    label(hwnd, st.lbl_prompt, p(208), p(178), p(164), body);
    ui.h_prompt = mk(
        hwnd,
        w!("EDIT"),
        "",
        edit_style,
        p(208),
        p(196),
        p(164),
        p(28),
        ID_PROMPT,
    );
    set_font(ui.h_prompt, body);
    SendMessageW(ui.h_prompt, EM_SETLIMITTEXT, Some(WPARAM(400)), Some(LPARAM(0)));

    // ----- left column: controls -----
    ui.headers[1] = header(hwnd, st.sec_controls, p(20), p(238), p(372), bold);
    label(hwnd, st.lbl_hotkey, p(20), p(264), p(160), body);
    ui.h_hotkey = mk(
        hwnd,
        w!("EDIT"),
        "",
        base | WS_BORDER.0 | ES_READONLY as u32 | ES_CENTER as u32,
        p(20),
        p(282),
        p(160),
        p(28),
        ID_HOTKEY,
    );
    set_font(ui.h_hotkey, body);
    let h_change = mk(
        hwnd,
        w!("BUTTON"),
        st.btn_change,
        btn_style,
        p(190),
        p(282),
        p(90),
        p(28),
        ID_CHANGE,
    );
    set_font(h_change, body);
    ui.h_cap = mk(
        hwnd,
        w!("STATIC"),
        "",
        base,
        p(286),
        p(286),
        p(106),
        p(18),
        0,
    );
    set_font(ui.h_cap, small);

    let caveat = mk(
        hwnd,
        w!("STATIC"),
        st.hotkey_caveat,
        base,
        p(20),
        p(316),
        p(372),
        p(34),
        0,
    );
    set_font(caveat, small);

    label(hwnd, st.lbl_mode, p(20), p(358), p(372), body);
    ui.h_mode = mk(
        hwnd,
        w!("COMBOBOX"),
        "",
        combo_style,
        p(20),
        p(376),
        p(372),
        p(160),
        ID_MODE,
    );
    set_font(ui.h_mode, body);

    label(hwnd, st.lbl_insert, p(20), p(412), p(372), body);
    ui.h_insert = mk(
        hwnd,
        w!("COMBOBOX"),
        "",
        combo_style,
        p(20),
        p(430),
        p(372),
        p(110),
        ID_INSERT,
    );
    set_font(ui.h_insert, body);

    // ----- right column: audio -----
    ui.headers[2] = header(hwnd, st.sec_audio, p(408), p(18), p(372), bold);
    label(hwnd, st.lbl_mic, p(408), p(44), p(290), body);
    ui.h_mic = mk(
        hwnd,
        w!("COMBOBOX"),
        "",
        combo_style,
        p(408),
        p(62),
        p(284),
        p(200),
        ID_MIC,
    );
    set_font(ui.h_mic, body);
    let h_refresh = mk(
        hwnd,
        w!("BUTTON"),
        st.btn_refresh,
        btn_style,
        p(698),
        p(62),
        p(74),
        p(30),
        ID_REFRESH,
    );
    set_font(h_refresh, body);

    label(hwnd, st.lbl_max_dur, p(408), p(98), p(240), body);
    ui.h_max = mk(
        hwnd,
        w!("EDIT"),
        "",
        edit_style | ES_NUMBER as u32,
        p(408),
        p(116),
        p(80),
        p(28),
        ID_MAX,
    );
    set_font(ui.h_max, body);
    SendMessageW(ui.h_max, EM_SETLIMITTEXT, Some(WPARAM(4)), Some(LPARAM(0)));

    ui.h_restore = mk(
        hwnd,
        w!("BUTTON"),
        st.chk_restore,
        chk_style,
        p(408),
        p(154),
        p(372),
        p(22),
        ID_RESTORE,
    );
    set_font(ui.h_restore, body);
    ui.h_sounds = mk(
        hwnd,
        w!("BUTTON"),
        st.chk_sounds,
        chk_style,
        p(408),
        p(178),
        p(372),
        p(22),
        ID_SOUNDS,
    );
    set_font(ui.h_sounds, body);

    // ----- right column: interface -----
    ui.headers[3] = header(hwnd, st.sec_ui, p(408), p(214), p(372), bold);
    label(hwnd, st.lbl_ui, p(408), p(240), p(180), body);
    ui.h_uilang = mk(
        hwnd,
        w!("COMBOBOX"),
        "",
        combo_style,
        p(408),
        p(258),
        p(180),
        p(110),
        ID_UILANG,
    );
    set_font(ui.h_uilang, body);

    ui.h_history = mk(
        hwnd,
        w!("BUTTON"),
        st.chk_history,
        chk_style,
        p(408),
        p(296),
        p(372),
        p(22),
        ID_HISTORY,
    );
    set_font(ui.h_history, body);

    let h_hist = mk(
        hwnd,
        w!("BUTTON"),
        st.open_history,
        btn_style,
        p(408),
        p(326),
        p(122),
        p(28),
        ID_OPENHIST,
    );
    set_font(h_hist, body);
    let h_logs = mk(
        hwnd,
        w!("BUTTON"),
        st.open_logs,
        btn_style,
        p(536),
        p(326),
        p(104),
        p(28),
        ID_OPENLOGS,
    );
    set_font(h_logs, body);
    let h_data = mk(
        hwnd,
        w!("BUTTON"),
        st.open_data,
        btn_style,
        p(646),
        p(326),
        p(122),
        p(28),
        ID_OPENDATA,
    );
    set_font(h_data, body);

    // ----- right column: system -----
    ui.headers[4] = header(hwnd, st.sec_system, p(408), p(368), p(372), bold);
    ui.h_autostart = mk(
        hwnd,
        w!("BUTTON"),
        st.chk_autostart,
        chk_style,
        p(408),
        p(394),
        p(372),
        p(22),
        ID_AUTOSTART,
    );
    set_font(ui.h_autostart, body);
    ui.h_priority = mk(
        hwnd,
        w!("BUTTON"),
        st.chk_priority,
        chk_style,
        p(408),
        p(420),
        p(372),
        p(22),
        ID_PRIORITY,
    );
    set_font(ui.h_priority, body);

    // ----- footer -----
    ui.h_status = mk(
        hwnd,
        w!("STATIC"),
        "",
        base,
        p(20),
        p(520),
        p(520),
        p(24),
        0,
    );
    set_font(ui.h_status, small);
    let h_close = mk(
        hwnd,
        w!("BUTTON"),
        st.btn_close_win,
        btn_style,
        p(552),
        p(512),
        p(96),
        p(34),
        ID_CLOSE,
    );
    set_font(h_close, body);
    let h_save = mk(
        hwnd,
        w!("BUTTON"),
        st.btn_save,
        btn_style,
        p(660),
        p(512),
        p(100),
        p(34),
        ID_SAVE,
    );
    set_font(h_save, body);

    for c in [
        ui.h_model, ui.h_speech, ui.h_mode, ui.h_insert, ui.h_mic, ui.h_uilang,
    ] {
        theme_combo(c);
    }
    fill_values(ui);
}

unsafe fn fill_values(ui: &mut Ui) {
    let s = ui.settings.clone();
    let st = ui.st;

    set_text(ui.h_api, &s.api_key());
    add_item(ui.h_model, "whisper-large-v3-turbo ($0.04/h)");
    add_item(ui.h_model, "whisper-large-v3 ($0.11/h)");
    select_combo(
        ui.h_model,
        if s.model == "whisper-large-v3" { 1 } else { 0 },
    );

    add_item(ui.h_speech, st.lang_auto);
    for (_, name) in SPEECH_LANGS {
        add_item(ui.h_speech, name);
    }
    let speech_sel = if s.speech_lang == SpeechLang::Auto {
        0
    } else {
        SPEECH_LANGS
            .iter()
            .position(|(l, _)| *l == s.speech_lang)
            .map(|i| i + 1)
            .unwrap_or(1)
    };
    select_combo(ui.h_speech, speech_sel);

    set_text(ui.h_prompt, &s.prompt);
    set_text(ui.h_hotkey, &s.hotkey.display());

    add_item(ui.h_mode, st.mode_auto);
    add_item(ui.h_mode, st.mode_hold);
    add_item(ui.h_mode, st.mode_toggle);
    add_item(ui.h_mode, st.mode_double);
    select_combo(
        ui.h_mode,
        match s.mode {
            ActivationMode::Auto => 0,
            ActivationMode::Hold => 1,
            ActivationMode::Toggle => 2,
            ActivationMode::DoubleTap => 3,
        },
    );

    add_item(ui.h_insert, st.insert_auto);
    add_item(ui.h_insert, st.insert_copy);
    select_combo(
        ui.h_insert,
        match s.insert_mode {
            InsertMode::Auto => 0,
            InsertMode::CopyOnly => 1,
        },
    );

    add_item(ui.h_mic, st.mic_default);
    for (_, name) in &ui.mics {
        add_item(ui.h_mic, name);
    }
    let mic_sel = if s.mic_device_id.is_empty() {
        0
    } else {
        ui.mics
            .iter()
            .position(|(id, _)| *id == s.mic_device_id)
            .map(|i| i + 1)
            .unwrap_or(0)
    };
    select_combo(ui.h_mic, mic_sel);
    set_text(ui.h_max, &s.max_seconds.to_string());

    ui.set_check(ID_RESTORE, s.restore_clipboard);
    ui.set_check(ID_SOUNDS, s.sounds);
    ui.set_check(ID_HISTORY, s.history_enabled);
    ui.set_check(ID_AUTOSTART, s.autostart);
    ui.set_check(ID_PRIORITY, s.high_priority);

    add_item(ui.h_uilang, st.lang_ru);
    add_item(ui.h_uilang, st.lang_en);
    add_item(ui.h_uilang, st.lang_uk);
    select_combo(
        ui.h_uilang,
        match s.ui_lang {
            UiLang::Ru => 0,
            UiLang::En => 1,
            UiLang::Uk => 2,
        },
    );
}

unsafe fn start_capture(ui: &mut Ui) {
    if CAPTURING.swap(true, Ordering::SeqCst) {
        return;
    }
    set_text(ui.h_cap, ui.st.capture_prompt);
    hook::set_capture(true);
}

unsafe fn refresh_mics(ui: &mut Ui) {
    let old_id = {
        let sel = combo_sel(ui.h_mic);
        if sel == 0 {
            String::new()
        } else {
            ui.mics
                .get(sel - 1)
                .map(|(id, _)| id.clone())
                .unwrap_or_default()
        }
    };
    ui.mics = audio::list_devices();
    SendMessageW(ui.h_mic, CB_RESETCONTENT, Some(WPARAM(0)), Some(LPARAM(0)));
    add_item(ui.h_mic, ui.st.mic_default);
    for (_, name) in &ui.mics {
        add_item(ui.h_mic, name);
    }
    let sel = if old_id.is_empty() {
        0
    } else {
        ui.mics
            .iter()
            .position(|(id, _)| *id == old_id)
            .map(|i| i + 1)
            .unwrap_or(0)
    };
    select_combo(ui.h_mic, sel);
}

unsafe fn check_key(ui: &mut Ui) {
    let key = get_text(ui.h_api);
    if key.trim().is_empty() {
        set_key_status(ui, ui.st.err_key, Tone::Err);
        return;
    }
    set_key_status(ui, ui.st.key_checking, Tone::Normal);
    let model = if combo_sel(ui.h_model) == 1 {
        "whisper-large-v3"
    } else {
        "whisper-large-v3-turbo"
    };
    groq::check_key_async(key, model.to_string());
}

unsafe fn do_save(ui: &mut Ui) {
    let st = ui.st;
    let secs: u32 = get_text(ui.h_max).trim().parse().unwrap_or(0);
    if !(10..=600).contains(&secs) {
        set_status(ui, st.invalid_duration, Tone::Err);
        return;
    }

    let old_lang = ui.settings.ui_lang;
    let restore = ui.check(ID_RESTORE);
    let sounds = ui.check(ID_SOUNDS);
    let history = ui.check(ID_HISTORY);
    let priority = ui.check(ID_PRIORITY);
    let want_autostart = ui.check(ID_AUTOSTART);
    let s = &mut ui.settings;
    s.set_api_key(&get_text(ui.h_api));
    s.model = if combo_sel(ui.h_model) == 1 {
        "whisper-large-v3".into()
    } else {
        "whisper-large-v3-turbo".into()
    };
    s.speech_lang = match combo_sel(ui.h_speech) {
        0 => SpeechLang::Auto,
        n => SPEECH_LANGS
            .get(n.saturating_sub(1))
            .map(|(l, _)| *l)
            .unwrap_or(SpeechLang::En),
    };
    s.prompt = get_text(ui.h_prompt);
    if let Some(spec) = ui.pending_spec {
        s.hotkey = spec;
    }
    s.mode = match combo_sel(ui.h_mode) {
        1 => ActivationMode::Hold,
        2 => ActivationMode::Toggle,
        3 => ActivationMode::DoubleTap,
        _ => ActivationMode::Auto,
    };
    s.insert_mode = match combo_sel(ui.h_insert) {
        1 => InsertMode::CopyOnly,
        _ => InsertMode::Auto,
    };
    s.restore_clipboard = restore;
    s.sounds = sounds;
    s.history_enabled = history;
    s.ui_lang = match combo_sel(ui.h_uilang) {
        1 => UiLang::En,
        2 => UiLang::Uk,
        _ => UiLang::Ru,
    };
    s.high_priority = priority;
    s.max_seconds = secs;

    let mic_sel = combo_sel(ui.h_mic);
    s.mic_device_id = if mic_sel == 0 {
        String::new()
    } else {
        ui.mics
            .get(mic_sel - 1)
            .map(|(id, _)| id.clone())
            .unwrap_or_default()
    };

    let mut autostart_err = false;
    if want_autostart != s.autostart {
        match autostart::set_enabled(want_autostart) {
            Ok(()) => s.autostart = want_autostart,
            Err(e) => {
                logger::warn(&format!("autostart change failed: {e}"));
                autostart_err = true;
            }
        }
    }
    if autostart_err {
        s.autostart = false;
    }

    let lang_changed = s.ui_lang != old_lang;
    let saved = s.clone();
    if autostart_err {
        ui.set_check(ID_AUTOSTART, false);
        let h = ui.check_hwnd(ID_AUTOSTART);
        if !h.is_invalid() {
            let _ = InvalidateRect(Some(h), None, true);
        }
    }
    match saved.save() {
        Ok(()) => {
            app::set_settings(saved.clone());
            hook::set_spec(saved.hotkey.clone());
            autostart::apply_priority(saved.high_priority);
            let main = FindWindowW(w!("TTS.MainWnd"), None).unwrap_or_default();
            if !main.is_invalid() {
                let _ = PostMessageW(
                    Some(main),
                    crate::WM_APP_SETTINGS_SAVED,
                    WPARAM(0),
                    LPARAM(0),
                );
            }
            if autostart_err {
                set_status(ui, st.autostart_fail, Tone::Err);
            } else if lang_changed {
                let msg = format!("{} · {}", st.save_ok, st.lang_restart);
                set_status(ui, &msg, Tone::Ok);
            } else {
                set_status(ui, st.save_ok, Tone::Ok);
            }
            logger::info("settings saved");
        }
        Err(e) => {
            logger::error(&format!("settings save failed: {e}"));
            set_status(ui, st.save_fail, Tone::Err);
        }
    }
}

unsafe fn draw_owner_button(ui: &Ui, dis: &DRAWITEMSTRUCT) {
    let id = dis.CtlID as i32;
    let primary = id == ID_SAVE;
    let pressed = (dis.itemState.0 & ODS_SELECTED.0) != 0;
    let hdc = dis.hDC;
    let rc = dis.rcItem;
    let r = ((rc.bottom - rc.top).max(2) / 2) as i32;

    let bgb = CreateSolidBrush(BG);
    FillRect(hdc, &rc, bgb);
    let _ = DeleteObject(HGDIOBJ(bgb.0));

    let fill = if primary {
        if pressed {
            rgbv(184, 164, 242)
        } else {
            rgbv(208, 188, 255)
        }
    } else if pressed {
        rgbv(58, 53, 62)
    } else {
        rgbv(42, 38, 44)
    };
    let border = if primary { fill } else { rgbv(74, 70, 78) };
    let brush = CreateSolidBrush(fill);
    let pen = CreatePen(PS_SOLID, 1, border);
    let old_b = SelectObject(hdc, HGDIOBJ(brush.0));
    let old_p = SelectObject(hdc, HGDIOBJ(pen.0));
    let _ = RoundRect(hdc, rc.left, rc.top, rc.right, rc.bottom, r * 2, r * 2);
    SelectObject(hdc, old_b);
    SelectObject(hdc, old_p);
    let _ = DeleteObject(HGDIOBJ(brush.0));
    let _ = DeleteObject(HGDIOBJ(pen.0));

    let label = get_text(dis.hwndItem);
    if !label.is_empty() {
        let mut tr = rc;
        let color = if primary { rgbv(56, 30, 114) } else { TEXT };
        let mut wide: Vec<u16> = label.encode_utf16().collect();
        SelectObject(hdc, HGDIOBJ(ui.fonts.body.0));
        SetTextColor(hdc, color);
        SetBkMode(hdc, TRANSPARENT);
        DrawTextW(
            hdc,
            &mut wide,
            &mut tr,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
        );
    }
}

fn is_checkbox_id(id: i32) -> bool {
    matches!(
        id,
        ID_RESTORE | ID_SOUNDS | ID_HISTORY | ID_AUTOSTART | ID_PRIORITY
    )
}

unsafe fn draw_checkbox(ui: &Ui, dis: &DRAWITEMSTRUCT) {
    let hdc = dis.hDC;
    let rc = dis.rcItem;
    let s = ui.scale;
    let bg = CreateSolidBrush(BG);
    FillRect(hdc, &rc, bg);
    let _ = DeleteObject(HGDIOBJ(bg.0));

    let box_sz = (18.0 * s).round() as i32;
    let bx = rc.left;
    let by = rc.top + ((rc.bottom - rc.top) - box_sz) / 2;
    let checked = ui.check(dis.CtlID as i32);
    let rad = (5.0 * s).round() as i32;

    let (fill, border) = if checked {
        (ACCENT, ACCENT)
    } else {
        (FIELD, rgbv(92, 88, 100))
    };
    let brush = CreateSolidBrush(fill);
    let pen = CreatePen(PS_SOLID, (1.0 * s).max(1.0) as i32, border);
    let old_b = SelectObject(hdc, HGDIOBJ(brush.0));
    let old_p = SelectObject(hdc, HGDIOBJ(pen.0));
    let _ = RoundRect(hdc, bx, by, bx + box_sz, by + box_sz, rad * 2, rad * 2);
    SelectObject(hdc, old_b);
    SelectObject(hdc, old_p);
    let _ = DeleteObject(HGDIOBJ(brush.0));
    let _ = DeleteObject(HGDIOBJ(pen.0));

    if checked {
        let pen = CreatePen(PS_SOLID, (2.0 * s).max(2.0) as i32, ON_ACCENT);
        let old = SelectObject(hdc, HGDIOBJ(pen.0));
        let x = bx as f32;
        let y = by as f32;
        let b = box_sz as f32;
        let _ = MoveToEx(hdc, (x + b * 0.26) as i32, (y + b * 0.52) as i32, None);
        let _ = LineTo(hdc, (x + b * 0.44) as i32, (y + b * 0.70) as i32);
        let _ = LineTo(hdc, (x + b * 0.74) as i32, (y + b * 0.34) as i32);
        SelectObject(hdc, old);
        let _ = DeleteObject(HGDIOBJ(pen.0));
    }

    let label = get_text(dis.hwndItem);
    if !label.is_empty() {
        let mut tr = rc;
        tr.left = bx + box_sz + (9.0 * s) as i32;
        let mut wide: Vec<u16> = label.encode_utf16().collect();
        SelectObject(hdc, HGDIOBJ(ui.fonts.body.0));
        SetTextColor(hdc, TEXT);
        SetBkMode(hdc, TRANSPARENT);
        DrawTextW(
            hdc,
            &mut wide,
            &mut tr,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS,
        );
    }
}

unsafe fn draw_combo_item(ui: &Ui, dis: &DRAWITEMSTRUCT) {
    let hdc = dis.hDC;
    let rc = dis.rcItem;
    let selected = (dis.itemState.0 & ODS_SELECTED.0) != 0;
    let edit_field = (dis.itemState.0 & ODS_COMBOBOXEDIT.0) != 0;
    let bg = if selected && !edit_field {
        rgbv(62, 56, 70)
    } else {
        FIELD
    };
    let brush = CreateSolidBrush(bg);
    FillRect(hdc, &rc, brush);
    let _ = DeleteObject(HGDIOBJ(brush.0));

    let idx = dis.itemID as i32;
    if idx < 0 {
        return;
    }
    let mut buf = [0u16; 512];
    let n = SendMessageW(
        dis.hwndItem,
        CB_GETLBTEXT,
        Some(WPARAM(idx as usize)),
        Some(LPARAM(buf.as_mut_ptr() as isize)),
    )
    .0;
    if n < 0 {
        return;
    }
    let text = String::from_utf16_lossy(&buf[..(n as usize).min(buf.len())]);
    let mut tr = rc;
    tr.left += (9.0 * ui.scale) as i32;
    tr.right -= (24.0 * ui.scale) as i32;
    let mut wide: Vec<u16> = text.encode_utf16().collect();
    SelectObject(hdc, HGDIOBJ(ui.fonts.body.0));
    SetTextColor(
        hdc,
        if selected && !edit_field {
            rgbv(255, 255, 255)
        } else {
            TEXT
        },
    );
    SetBkMode(hdc, TRANSPARENT);
    DrawTextW(
        hdc,
        &mut wide,
        &mut tr,
        DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS,
    );
}

unsafe fn handle_command(hwnd: HWND, wparam: WPARAM) {
    let id = (wparam.0 & 0xFFFF) as i32;
    let code = ((wparam.0 >> 16) & 0xFFFF) as u32;
    if code != 0 {
        return;
    }
    let Some(ui) = ui_mut(hwnd) else { return };
    match id {
        ID_CHECK => check_key(ui),
        ID_GETKEY => config::open_url("https://console.groq.com/keys"),
        ID_CHANGE => start_capture(ui),
        ID_REFRESH => refresh_mics(ui),
        ID_SAVE => do_save(ui),
        ID_RESTORE => toggle_check(ui, ID_RESTORE),
        ID_SOUNDS => toggle_check(ui, ID_SOUNDS),
        ID_HISTORY => toggle_check(ui, ID_HISTORY),
        ID_AUTOSTART => toggle_check(ui, ID_AUTOSTART),
        ID_PRIORITY => toggle_check(ui, ID_PRIORITY),
        ID_CLOSE => {
            let _ = DestroyWindow(hwnd);
        }
        ID_OPENHIST => history_ui::show(),
        ID_OPENLOGS => config::open_logs_folder(),
        ID_OPENDATA => config::open_data_folder(),
        _ => {}
    }
}

unsafe extern "system" fn settings_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_CREATE => {
            let cs = &*(lparam.0 as *const CREATESTRUCTW);
            let ptr = cs.lpCreateParams as *mut Ui;
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, ptr as isize);
            if !ptr.is_null() {
                init_controls(hwnd, &mut *ptr);
                let api = (*ptr).h_api;
                if !api.is_invalid() {
                    let _ = SetFocus(Some(api));
                }
            }
            LRESULT(0)
        }
        WM_COMMAND => {
            handle_command(hwnd, wparam);
            LRESULT(0)
        }
        WM_DRAWITEM => {
            let Some(ui) = ui_mut(hwnd) else {
                return LRESULT(0);
            };
            let dis = &*(lparam.0 as *const DRAWITEMSTRUCT);
            if dis.CtlType == ODT_COMBOBOX {
                draw_combo_item(ui, dis);
            } else if dis.CtlType == ODT_BUTTON {
                if is_checkbox_id(dis.CtlID as i32) {
                    draw_checkbox(ui, dis);
                } else {
                    draw_owner_button(ui, dis);
                }
            }
            LRESULT(1)
        }
        WM_MEASUREITEM => {
            let mis = &mut *(lparam.0 as *mut MEASUREITEMSTRUCT);
            if mis.CtlType == ODT_COMBOBOX {
                let scale = ui_mut(hwnd).map(|u| u.scale).unwrap_or(1.0);
                mis.itemHeight = (24.0 * scale) as u32;
                return LRESULT(1);
            }
            LRESULT(0)
        }
        WM_SET_CAPTURE => {
            if let Some(ui) = ui_mut(hwnd) {
                let spec = PENDING_SPEC.lock().ok().and_then(|mut p| p.take());
                if let Some(spec) = spec {
                    ui.pending_spec = Some(spec);
                    set_text(ui.h_hotkey, &spec.display());
                }
                set_text(ui.h_cap, "");
            }
            LRESULT(0)
        }
        WM_SET_CAPTURE_CANCEL => {
            if let Some(ui) = ui_mut(hwnd) {
                set_text(ui.h_cap, ui.st.capture_cancelled);
            }
            LRESULT(0)
        }
        WM_SET_KEY_RESULT => {
            if let Some(ui) = ui_mut(hwnd) {
                let result = KEY_RESULT.lock().ok().and_then(|mut r| r.take());
                if let Some((ok, message)) = result {
                    if ok {
                        set_key_status(ui, ui.st.key_ok, Tone::Ok);
                    } else if message == "model_blocked" {
                        set_key_status(ui, ui.st.key_blocked, Tone::Err);
                    } else if message.trim().is_empty() {
                        set_key_status(ui, ui.st.key_fail, Tone::Err);
                    } else {
                        let msg = format!("{}: {}", ui.st.key_fail, trunc(&message, 70));
                        set_key_status(ui, &msg, Tone::Err);
                    }
                }
            }
            LRESULT(0)
        }
        WM_ERASEBKGND => {
            if let Some(ui) = ui_mut(hwnd) {
                let hdc = HDC(wparam.0 as *mut core::ffi::c_void);
                let mut rc = RECT::default();
                let _ = GetClientRect(hwnd, &mut rc);
                FillRect(hdc, &rc, ui.hbr_bg);
            }
            LRESULT(1)
        }
        WM_CTLCOLORSTATIC => {
            let hdc = HDC(wparam.0 as *mut core::ffi::c_void);
            let ctrl = HWND(lparam.0 as *mut core::ffi::c_void);
            let _ = SetBkMode(hdc, TRANSPARENT);
            let mut color = TEXT;
            let mut brush = HBRUSH::default();
            if let Some(ui) = ui_mut(hwnd) {
                if ctrl == ui.h_status {
                    color = tone_color(ui.tone);
                } else if ctrl == ui.h_key_status {
                    color = tone_color(ui.key_tone);
                } else if ctrl == ui.h_cap {
                    color = WARN_COLOR;
                } else if ui.headers.iter().any(|h| *h == ctrl) {
                    color = HEADER;
                }
                brush = ui.hbr_bg;
            }
            SetTextColor(hdc, color);
            LRESULT(brush.0 as isize)
        }
        WM_CTLCOLORBTN => {
            if let Some(ui) = ui_mut(hwnd) {
                return LRESULT(ui.hbr_bg.0 as isize);
            }
            LRESULT(0)
        }
        WM_CTLCOLOREDIT => {
            let hdc = HDC(wparam.0 as *mut core::ffi::c_void);
            let _ = SetTextColor(hdc, TEXT);
            let _ = SetBkColor(hdc, FIELD);
            if let Some(ui) = ui_mut(hwnd) {
                return LRESULT(ui.hbr_field.0 as isize);
            }
            LRESULT(0)
        }
        WM_CTLCOLORLISTBOX => {
            let hdc = HDC(wparam.0 as *mut core::ffi::c_void);
            let _ = SetTextColor(hdc, TEXT);
            let _ = SetBkColor(hdc, FIELD);
            if let Some(ui) = ui_mut(hwnd) {
                return LRESULT(ui.hbr_field.0 as isize);
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            let _ = DestroyWindow(hwnd);
            LRESULT(0)
        }
        WM_DESTROY => {
            hook::set_capture(false);
            CAPTURING.store(false, Ordering::SeqCst);
            HWND_SETTINGS.store(0, Ordering::SeqCst);
            PostQuitMessage(0);
            LRESULT(0)
        }
        WM_NCDESTROY => {
            let p = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut Ui;
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            if !p.is_null() {
                let ui = Box::from_raw(p);
                for f in [ui.fonts.body, ui.fonts.bold, ui.fonts.small] {
                    if !f.is_invalid() {
                        let _ = DeleteObject(HGDIOBJ(f.0));
                    }
                }
                let _ = DeleteObject(HGDIOBJ(ui.hbr_bg.0));
                let _ = DeleteObject(HGDIOBJ(ui.hbr_field.0));
            }
            OPEN.store(false, Ordering::SeqCst);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

fn trunc(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        return s.to_string();
    }
    let mut out: String = s.chars().take(n).collect();
    out.push('…');
    out
}
