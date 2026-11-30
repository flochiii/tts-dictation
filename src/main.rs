#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod audio;
mod autostart;
mod bus;
mod config;
mod groq;
mod history;
mod history_ui;
mod hook;
mod i18n;
mod inject;
mod logger;
mod overlay;
mod settings_ui;
mod sound;
mod tray;
mod uia;
mod util;

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Mutex;

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::HBRUSH;
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::WindowsAndMessaging::*;

pub const WM_APP_SHOW_SETTINGS: u32 = WM_APP + 3;
pub const WM_APP_SETTINGS_SAVED: u32 = WM_APP + 4;

static TASKBAR_CREATED: AtomicU32 = AtomicU32::new(0);

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let tc = TASKBAR_CREATED.load(Ordering::Relaxed);
    if tc != 0 && msg == tc {
        let s = config::Settings::load();
        tray::add(hwnd, i18n::strings(s.ui_lang).tray_tip);
        return LRESULT(0);
    }
    match msg {
        WM_DESTROY => {
            tray::remove(hwnd);
            PostQuitMessage(0);
            LRESULT(0)
        }
        tray::WM_TRAYICON => {
            let event = (lparam.0 as u32) & 0xFFFF;
            match event {
                WM_RBUTTONUP | WM_CONTEXTMENU => {
                    let s = config::Settings::load();
                    if let Some(cmd) = tray::show_menu(hwnd, s.ui_lang) {
                        match cmd {
                            tray::TrayCmd::Settings => settings_ui::show(),
                            tray::TrayCmd::History => history_ui::show(),
                            tray::TrayCmd::OpenLogs => config::open_logs_folder(),
                            tray::TrayCmd::OpenData => config::open_data_folder(),
                            tray::TrayCmd::Exit => {
                                let _ = DestroyWindow(hwnd);
                            }
                        }
                    }
                }
                WM_LBUTTONUP | WM_LBUTTONDBLCLK => settings_ui::show(),
                _ => {}
            }
            LRESULT(0)
        }
        WM_APP_SHOW_SETTINGS => {
            settings_ui::show();
            LRESULT(0)
        }
        WM_APP_SETTINGS_SAVED => {
            let s = config::Settings::load();
            tray::update(hwnd, i18n::strings(s.ui_lang).tray_tip);
            LRESULT(0)
        }
        bus::WM_APP_WAKE => {
            for m in bus::drain() {
                match m {
                    bus::Msg::CaptureDone(spec) => settings_ui::on_capture_done(spec),
                    bus::Msg::CaptureCancelled => settings_ui::on_capture_cancelled(),
                    bus::Msg::KeyCheck { ok, message } => {
                        settings_ui::on_key_check(ok, message)
                    }
                    bus::Msg::OpenSettings => settings_ui::show(),
                    other => app::handle(other),
                }
            }
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

fn main() {
    util::ensure_dirs();
    logger::init();
    logger::info("TTS starting");

    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--install-autostart") {
        let mut s = config::Settings::load();
        match autostart::set_enabled(true) {
            Ok(()) => {
                s.autostart = true;
                let _ = s.save();
                logger::info("autostart installed via CLI");
            }
            Err(e) => logger::error(&format!("autostart install failed: {e}")),
        }
        return;
    }
    if args.iter().any(|a| a == "--uninstall-autostart") {
        let mut s = config::Settings::load();
        match autostart::set_enabled(false) {
            Ok(()) => {
                s.autostart = false;
                let _ = s.save();
                logger::info("autostart removed via CLI");
            }
            Err(e) => logger::error(&format!("autostart uninstall failed: {e}")),
        }
        return;
    }
    let from_autostart = args.iter().any(|a| a == "--autostart");

    unsafe {
        let mutex = CreateMutexW(None, false, w!("Local\\TTS_Dictation_Single"));
        let already_exists = matches!(mutex, Ok(_)) && GetLastError() == ERROR_ALREADY_EXISTS;
        if already_exists {
            logger::info("second instance detected");
            if let Ok(hwnd) = FindWindowW(w!("TTS.MainWnd"), None) {
                let _ = PostMessageW(Some(hwnd), WM_APP_SHOW_SETTINGS, WPARAM(0), LPARAM(0));
            }
            return;
        }

        TASKBAR_CREATED.store(RegisterWindowMessageW(w!("TaskbarCreated")), Ordering::Relaxed);

        let hinst = util::hinstance();
        let wc = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(wndproc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinst,
            hIcon: tray::load_icon(),
            hCursor: HCURSOR::default(),
            hbrBackground: HBRUSH::default(),
            lpszMenuName: PCWSTR::null(),
            lpszClassName: w!("TTS.MainWnd"),
        };
        if RegisterClassW(&wc) == 0 {
            logger::error("RegisterClassW failed");
            return;
        }

        let hwnd = match CreateWindowExW(
            WS_EX_TOOLWINDOW,
            w!("TTS.MainWnd"),
            w!("TTS"),
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(hinst),
            None,
        ) {
            Ok(h) => h,
            Err(e) => {
                logger::error(&format!("CreateWindowExW failed: {e}"));
                return;
            }
        };

        let s = config::Settings::load();
        let first_run = !s.first_run_done;
        tray::add(hwnd, i18n::strings(s.ui_lang).tray_tip);
        if overlay::init(hinst).is_none() {
            logger::error("overlay window init failed");
        }
        sound::init();
        bus::init(hwnd);
        let _ = app::APP.set(Mutex::new(app::App::new(s.clone())));
        autostart::apply_priority(s.high_priority);
        hook::set_spec(s.hotkey.clone());
        hook::start();
        logger::info(&format!(
            "main window ready (autostart={from_autostart}, first_run={first_run})"
        ));

        if first_run {
            let mut s2 = s.clone();
            s2.first_run_done = true;
            let _ = s2.save();
            settings_ui::show();
        }

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        logger::info("message loop finished");
        let _keep_mutex = mutex;
    }
}
