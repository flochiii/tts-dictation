use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};

use windows::core::{w, BOOL, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_USE_IMMERSIVE_DARK_MODE};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::Controls::{
    DRAWITEMSTRUCT, EM_SETCUEBANNER, MEASUREITEMSTRUCT, ODS_SELECTED, ODT_BUTTON, ODT_LISTBOX,
    SetWindowTheme,
};
use windows::Win32::UI::HiDpi::GetDpiForSystem;
use windows::Win32::UI::Input::KeyboardAndMouse::SetFocus;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::history::{self, Entry};
use crate::i18n::Strings;
use crate::{config, logger, tray, util};

const ID_SEARCH: i32 = 2001;
const ID_LIST: i32 = 2002;
const ID_COPY: i32 = 2003;
const ID_DELETE: i32 = 2004;
const ID_CLOSE: i32 = 2005;

const BG: COLORREF = COLORREF(0x00151214);
const FIELD: COLORREF = COLORREF(0x00241E21);
const TEXT: COLORREF = COLORREF(0x00F5F4F2);
const MUTED: COLORREF = COLORREF(0x00938A8F);
const ACCENT: COLORREF = COLORREF(0x00FFBCD0);
const ON_ACCENT: COLORREF = COLORREF(0x00721E38);
const SEL_BG: COLORREF = COLORREF(0x004A3F52);
const OK_COLOR: COLORREF = COLORREF(0x0094D87F);
const WARN_COLOR: COLORREF = COLORREF(0x004FD5FF);
const ERR_COLOR: COLORREF = COLORREF(0x00ABB4FF);

static OPEN: AtomicBool = AtomicBool::new(false);
static HWND_HISTORY: AtomicIsize = AtomicIsize::new(0);

struct Ui {
    st: &'static Strings,
    scale: f32,
    entries: Vec<Entry>,
    filtered: Vec<usize>,
    fonts: [HFONT; 3],
    hbr_bg: HBRUSH,
    hbr_field: HBRUSH,
    h_search: HWND,
    h_list: HWND,
    h_status: HWND,
}

impl Ui {
    fn new() -> Ui {
        unsafe {
            Ui {
                st: crate::i18n::strings(config::Settings::load().ui_lang),
                scale: 1.0,
                entries: Vec::new(),
                filtered: Vec::new(),
                fonts: [HFONT::default(); 3],
                hbr_bg: CreateSolidBrush(BG),
                hbr_field: CreateSolidBrush(FIELD),
                h_search: HWND::default(),
                h_list: HWND::default(),
                h_status: HWND::default(),
            }
        }
    }
}

pub fn show() {
    if OPEN.swap(true, Ordering::SeqCst) {
        let h = HWND_HISTORY.load(Ordering::SeqCst);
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
        lpfnWndProc: Some(history_proc),
        cbClsExtra: 0,
        cbWndExtra: 0,
        hInstance: hinst,
        hIcon: tray::load_icon(),
        hCursor: HCURSOR::default(),
        hbrBackground: HBRUSH::default(),
        lpszMenuName: PCWSTR::null(),
        lpszClassName: w!("TTS.HistoryWnd"),
    };
    let _ = RegisterClassW(&wc);

    let scale = GetDpiForSystem() as f32 / 96.0;
    let cw = (760.0 * scale) as i32;
    let ch = (580.0 * scale) as i32;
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

    let mut ui = Box::new(Ui::new());
    ui.scale = scale;
    let title = util::wide(ui.st.history_title);
    let hwnd = match CreateWindowExW(
        WS_EX_CONTROLPARENT,
        w!("TTS.HistoryWnd"),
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
            logger::error(&format!("history window create failed: {e}"));
            return false;
        }
    };

    HWND_HISTORY.store(hwnd.0 as isize, Ordering::SeqCst);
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
    let name = util::wide("Segoe UI");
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
        PCWSTR(name.as_ptr()),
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

unsafe fn set_text(h: HWND, s: &str) {
    if h.is_invalid() {
        return;
    }
    let w = util::wide(s);
    let _ = SetWindowTextW(h, PCWSTR(w.as_ptr()));
}

unsafe fn get_text(h: HWND) -> String {
    let mut buf = [0u16; 512];
    let n = GetWindowTextW(h, &mut buf);
    if n <= 0 {
        String::new()
    } else {
        String::from_utf16_lossy(&buf[..n as usize])
    }
}

unsafe fn add_item(list: HWND, s: &str) {
    let w = util::wide(s);
    SendMessageW(
        list,
        LB_ADDSTRING,
        Some(WPARAM(0)),
        Some(LPARAM(w.as_ptr() as isize)),
    );
}

unsafe fn set_status(ui: &mut Ui, text: &str) {
    set_text(ui.h_status, text);
}

unsafe fn init_controls(hwnd: HWND, ui: &mut Ui) {
    let s = ui.scale;
    let p = |v: i32| (v as f32 * s) as i32;
    let st = ui.st;
    ui.fonts = [
        mkfont(14.0 * s, 400),
        mkfont(23.0 * s, 600),
        mkfont(12.0 * s, 400),
    ];
    let body = ui.fonts[0];
    let title_f = ui.fonts[1];
    let small = ui.fonts[2];

    let base = (WS_CHILD.0 | WS_VISIBLE.0) as u32;
    let btn_style = base | WS_TABSTOP.0 | BS_OWNERDRAW as u32;

    let title = mk(
        hwnd,
        w!("STATIC"),
        st.history_title,
        base,
        p(24),
        p(16),
        p(500),
        p(34),
        0,
    );
    set_font(title, title_f);

    ui.h_search = mk(
        hwnd,
        w!("EDIT"),
        "",
        base | WS_TABSTOP.0 | WS_BORDER.0 | ES_AUTOHSCROLL as u32,
        p(24),
        p(62),
        p(712),
        p(30),
        ID_SEARCH,
    );
    set_font(ui.h_search, body);
    let cue = util::wide(st.history_search);
    SendMessageW(
        ui.h_search,
        EM_SETCUEBANNER,
        Some(WPARAM(1)),
        Some(LPARAM(cue.as_ptr() as isize)),
    );

    ui.h_list = mk(
        hwnd,
        w!("LISTBOX"),
        "",
        base
            | WS_TABSTOP.0
            | WS_VSCROLL.0
            | LBS_NOTIFY as u32
            | LBS_NOINTEGRALHEIGHT as u32
            | LBS_OWNERDRAWFIXED as u32
            | LBS_HASSTRINGS as u32,
        p(24),
        p(104),
        p(712),
        p(378),
        ID_LIST,
    );
    set_font(ui.h_list, body);
    let _ = SetWindowTheme(ui.h_list, w!("DarkMode_Explorer"), PCWSTR::null());

    ui.h_status = mk(
        hwnd,
        w!("STATIC"),
        "",
        base,
        p(24),
        p(498),
        p(440),
        p(24),
        0,
    );
    set_font(ui.h_status, small);

    let copy = mk(
        hwnd,
        w!("BUTTON"),
        st.history_copy,
        btn_style,
        p(24),
        p(502),
        p(140),
        p(34),
        ID_COPY,
    );
    set_font(copy, body);
    let del = mk(
        hwnd,
        w!("BUTTON"),
        st.history_delete,
        btn_style,
        p(174),
        p(502),
        p(140),
        p(34),
        ID_DELETE,
    );
    set_font(del, body);
    let close = mk(
        hwnd,
        w!("BUTTON"),
        st.btn_close_win,
        btn_style,
        p(624),
        p(502),
        p(112),
        p(34),
        ID_CLOSE,
    );
    set_font(close, body);

    ui.entries = history::load_all();
    rebuild(ui);
}

unsafe fn rebuild(ui: &mut Ui) {
    let q = get_text(ui.h_search).to_lowercase();
    SendMessageW(ui.h_list, LB_RESETCONTENT, Some(WPARAM(0)), Some(LPARAM(0)));
    ui.filtered.clear();
    for (i, e) in ui.entries.iter().enumerate() {
        let app = if e.app.is_empty() { "—" } else { e.app.as_str() };
        let status = match e.status.as_str() {
            "inserted" => ui.st.hist_inserted,
            "copied" => ui.st.hist_copied,
            "error" => ui.st.hist_error,
            _ => ui.st.hist_empty,
        };
        if !q.is_empty() {
            let hay = format!(
                "{} {} {} {}",
                e.text.to_lowercase(),
                e.app.to_lowercase(),
                e.status,
                e.time
            );
            if !hay.contains(&q) {
                continue;
            }
        }
        ui.filtered.push(i);
        let text = trunc(&e.text.replace(['\r', '\n'], " "), 130);
        let line = format!("{}   {}   {}   [{}]", e.time, app, text, status);
        add_item(ui.h_list, &line);
    }
    if ui.filtered.is_empty() {
        set_status(ui, ui.st.history_empty);
    } else {
        set_status(ui, "");
    }
}

unsafe fn copy_selected(ui: &mut Ui) {
    let sel = SendMessageW(ui.h_list, LB_GETCURSEL, Some(WPARAM(0)), Some(LPARAM(0))).0;
    if sel < 0 {
        return;
    }
    let Some(&idx) = ui.filtered.get(sel as usize) else {
        return;
    };
    let Some(entry) = ui.entries.get(idx) else {
        return;
    };
    if util::set_clipboard_text(&entry.text) {
        let msg = ui.st.copied;
        set_status(ui, msg);
    } else {
        let msg = ui.st.err_clipboard;
        set_status(ui, msg);
    }
}

unsafe fn delete_all(hwnd: HWND, ui: &mut Ui) {
    let text = util::wide(ui.st.history_confirm);
    let cap = util::wide(ui.st.history_title);
    let res = MessageBoxW(
        Some(hwnd),
        PCWSTR(text.as_ptr()),
        PCWSTR(cap.as_ptr()),
        MB_YESNO | MB_ICONWARNING,
    );
    if res.0 == 6 {
        history::clear();
        ui.entries = history::load_all();
        rebuild(ui);
    }
}

unsafe fn handle_command(hwnd: HWND, wparam: WPARAM) {
    let id = (wparam.0 & 0xFFFF) as i32;
    let code = ((wparam.0 >> 16) & 0xFFFF) as u32;
    let Some(ui) = ui_mut(hwnd) else { return };
    match id {
        ID_SEARCH => {
            if code == EN_CHANGE {
                rebuild(ui);
            }
        }
        ID_LIST => {
            if code == LBN_DBLCLK {
                copy_selected(ui);
            }
        }
        ID_COPY => {
            if code == 0 {
                copy_selected(ui);
            }
        }
        ID_DELETE => {
            if code == 0 {
                delete_all(hwnd, ui);
            }
        }
        ID_CLOSE => {
            if code == 0 {
                let _ = DestroyWindow(hwnd);
            }
        }
        _ => {}
    }
}

unsafe fn draw_button(ui: &Ui, dis: &DRAWITEMSTRUCT) {
    let id = dis.CtlID as i32;
    let primary = id == ID_COPY;
    let pressed = (dis.itemState.0 & ODS_SELECTED.0) != 0;
    let hdc = dis.hDC;
    let rc = dis.rcItem;
    let r = (rc.bottom - rc.top).max(2) / 2;

    let bg = CreateSolidBrush(BG);
    FillRect(hdc, &rc, bg);
    let _ = DeleteObject(HGDIOBJ(bg.0));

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
        let color = if primary {
            rgbv(56, 30, 114)
        } else if id == ID_DELETE {
            ERR_COLOR
        } else {
            TEXT
        };
        let mut tr = rc;
        let mut wide: Vec<u16> = label.encode_utf16().collect();
        SelectObject(hdc, HGDIOBJ(ui.fonts[0].0));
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

unsafe fn draw_cell(
    hdc: HDC,
    text: &str,
    font: HFONT,
    color: COLORREF,
    rc: &mut RECT,
    flags: DRAW_TEXT_FORMAT,
) {
    if text.is_empty() {
        return;
    }
    let mut wide: Vec<u16> = text.encode_utf16().collect();
    SelectObject(hdc, HGDIOBJ(font.0));
    SetTextColor(hdc, color);
    SetBkMode(hdc, TRANSPARENT);
    DrawTextW(hdc, &mut wide, rc, flags);
}

unsafe fn draw_list_row(ui: &Ui, dis: &DRAWITEMSTRUCT) {
    let hdc = dis.hDC;
    let rc = dis.rcItem;
    let selected = (dis.itemState.0 & ODS_SELECTED.0) != 0;
    let bg = if selected { SEL_BG } else { FIELD };
    let brush = CreateSolidBrush(bg);
    FillRect(hdc, &rc, brush);
    let _ = DeleteObject(HGDIOBJ(brush.0));

    let idx = dis.itemID as usize;
    let Some(&ei) = ui.filtered.get(idx) else {
        return;
    };
    let Some(e) = ui.entries.get(ei) else {
        return;
    };
    let s = ui.scale;
    let main = if selected { rgbv(255, 255, 255) } else { TEXT };
    let dim = if selected { rgbv(226, 222, 228) } else { MUTED };
    let base = flags();

    let mut tr = rc;
    tr.left += (10.0 * s) as i32;
    tr.right = rc.left + (116.0 * s) as i32;
    draw_cell(hdc, &e.time, ui.fonts[2], dim, &mut tr, base);

    let app = if e.app.is_empty() { "—" } else { e.app.as_str() };
    let mut ar = rc;
    ar.left = rc.left + (118.0 * s) as i32;
    ar.right = rc.left + (236.0 * s) as i32;
    draw_cell(hdc, app, ui.fonts[0], main, &mut ar, base | DT_END_ELLIPSIS);

    let mut xr = rc;
    xr.left = rc.left + (242.0 * s) as i32;
    xr.right = rc.right - (86.0 * s) as i32;
    let text = e.text.replace(['\r', '\n'], " ");
    draw_cell(hdc, &text, ui.fonts[0], main, &mut xr, base | DT_END_ELLIPSIS);

    let (label, color) = match e.status.as_str() {
        "inserted" => (ui.st.hist_inserted, OK_COLOR),
        "copied" => (ui.st.hist_copied, WARN_COLOR),
        "error" => (ui.st.hist_error, ERR_COLOR),
        _ => (ui.st.hist_empty, MUTED),
    };
    let mut sr = rc;
    sr.left = rc.right - (82.0 * s) as i32;
    sr.right = rc.right - (10.0 * s) as i32;
    draw_cell(
        hdc,
        label,
        ui.fonts[2],
        if selected { dim } else { color },
        &mut sr,
        base | DT_RIGHT,
    );
}

fn flags() -> DRAW_TEXT_FORMAT {
    DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX
}

unsafe extern "system" fn history_proc(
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
                let search = (*ptr).h_search;
                if !search.is_invalid() {
                    let _ = SetFocus(Some(search));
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
            if dis.CtlType == ODT_LISTBOX {
                draw_list_row(ui, dis);
            } else if dis.CtlType == ODT_BUTTON {
                draw_button(ui, dis);
            }
            LRESULT(1)
        }
        WM_MEASUREITEM => {
            let mis = &mut *(lparam.0 as *mut MEASUREITEMSTRUCT);
            if mis.CtlType == ODT_LISTBOX {
                let scale = ui_mut(hwnd).map(|u| u.scale).unwrap_or(1.0);
                mis.itemHeight = (26.0 * scale) as u32;
                return LRESULT(1);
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
                    color = MUTED;
                }
                brush = ui.hbr_bg;
            }
            SetTextColor(hdc, color);
            LRESULT(brush.0 as isize)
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
        WM_CTLCOLORBTN => {
            if let Some(ui) = ui_mut(hwnd) {
                return LRESULT(ui.hbr_bg.0 as isize);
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
        WM_ACTIVATE => {
            if (wparam.0 & 0xFFFF) != 0 {
                if let Some(ui) = ui_mut(hwnd) {
                    let _ = SetFocus(Some(ui.h_search));
                }
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            let _ = DestroyWindow(hwnd);
            LRESULT(0)
        }
        WM_DESTROY => {
            HWND_HISTORY.store(0, Ordering::SeqCst);
            PostQuitMessage(0);
            LRESULT(0)
        }
        WM_NCDESTROY => {
            let p = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut Ui;
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            if !p.is_null() {
                let ui = Box::from_raw(p);
                for f in ui.fonts {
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

fn rgbv(r: u8, g: u8, b: u8) -> COLORREF {
    COLORREF(r as u32 | ((g as u32) << 8) | ((b as u32) << 16))
}

fn trunc(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        return s.to_string();
    }
    let mut out: String = s.chars().take(n).collect();
    out.push('…');
    out
}
