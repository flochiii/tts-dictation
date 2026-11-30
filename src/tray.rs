use windows::core::PCWSTR;
use windows::Win32::Foundation::*;
use windows::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY,
    NOTIFYICONDATAW,
};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::{config::UiLang, i18n, util};

pub const WM_TRAYICON: u32 = WM_APP + 1;
const ICON_RESOURCE: usize = 101;
const UID: u32 = 1;

pub enum TrayCmd {
    Settings,
    History,
    OpenLogs,
    OpenData,
    Exit,
}

pub fn load_icon() -> HICON {
    unsafe {
        let hinst = util::hinstance();
        let cx = GetSystemMetrics(SM_CXSMICON);
        let cy = GetSystemMetrics(SM_CYSMICON);
        match LoadImageW(
            Some(hinst),
            PCWSTR(ICON_RESOURCE as *const u16),
            IMAGE_ICON,
            cx,
            cy,
            LR_DEFAULTCOLOR | LR_SHARED,
        ) {
            Ok(h) => HICON(h.0),
            Err(_) => LoadIconW(Some(hinst), PCWSTR(ICON_RESOURCE as *const u16))
                .unwrap_or_default(),
        }
    }
}

fn make_nid(hwnd: HWND, tip: &str) -> NOTIFYICONDATAW {
    unsafe {
        let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
        nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
        nid.hWnd = hwnd;
        nid.uID = UID;
        nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
        nid.uCallbackMessage = WM_TRAYICON;
        nid.hIcon = load_icon();
        let t = util::wide(tip);
        let n = t.len().min(nid.szTip.len());
        nid.szTip[..n].copy_from_slice(&t[..n]);
        nid
    }
}

pub fn add(hwnd: HWND, tip: &str) {
    unsafe {
        let nid = make_nid(hwnd, tip);
        let _ = Shell_NotifyIconW(NIM_ADD, &nid);
    }
}

pub fn update(hwnd: HWND, tip: &str) {
    unsafe {
        let nid = make_nid(hwnd, tip);
        if !Shell_NotifyIconW(NIM_MODIFY, &nid).as_bool() {
            let _ = Shell_NotifyIconW(NIM_ADD, &nid);
        }
    }
}

pub fn remove(hwnd: HWND) {
    unsafe {
        let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
        nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
        nid.hWnd = hwnd;
        nid.uID = UID;
        let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
    }
}

fn append(menu: HMENU, id: usize, text: &str) {
    let w = util::wide(text);
    unsafe {
        let _ = AppendMenuW(menu, MF_STRING, id, PCWSTR(w.as_ptr()));
    }
}

pub fn show_menu(hwnd: HWND, lang: UiLang) -> Option<TrayCmd> {
    unsafe {
        let s = i18n::strings(lang);
        let menu = CreatePopupMenu().ok()?;
        append(menu, 101, s.tray_settings);
        append(menu, 102, s.tray_history);
        append(menu, 103, s.tray_logs);
        append(menu, 104, s.tray_data);
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        append(menu, 105, s.tray_exit);

        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let _ = SetForegroundWindow(hwnd);
        let cmd = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_RIGHTBUTTON,
            pt.x,
            pt.y,
            Some(0),
            hwnd,
            None,
        );
        let _ = DestroyMenu(menu);
        let _ = PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0));
        match cmd.0 {
            101 => Some(TrayCmd::Settings),
            102 => Some(TrayCmd::History),
            103 => Some(TrayCmd::OpenLogs),
            104 => Some(TrayCmd::OpenData),
            105 => Some(TrayCmd::Exit),
            _ => None,
        }
    }
}
