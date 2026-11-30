use std::fs;

use base64::Engine as _;
use serde::{Deserialize, Serialize};
use windows::core::PCWSTR;
use windows::Win32::Security::Cryptography::{
    CryptProtectData, CryptUnprotectData, CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN,
};

use crate::{logger, util};

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum UiLang {
    Ru,
    En,
    Uk,
}

impl Default for UiLang {
    fn default() -> Self {
        UiLang::En
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SpeechLang {
    Auto,
    En,
    Uk,
    Ru,
    Es,
    Fr,
    De,
    It,
    Pt,
    Nl,
    Pl,
    Tr,
    Ar,
    Hi,
    Ja,
    Ko,
    Zh,
}

impl Default for SpeechLang {
    fn default() -> Self {
        SpeechLang::En
    }
}

impl SpeechLang {
    pub fn code(self) -> Option<&'static str> {
        match self {
            SpeechLang::Auto => None,
            SpeechLang::En => Some("en"),
            SpeechLang::Uk => Some("uk"),
            SpeechLang::Ru => Some("ru"),
            SpeechLang::Es => Some("es"),
            SpeechLang::Fr => Some("fr"),
            SpeechLang::De => Some("de"),
            SpeechLang::It => Some("it"),
            SpeechLang::Pt => Some("pt"),
            SpeechLang::Nl => Some("nl"),
            SpeechLang::Pl => Some("pl"),
            SpeechLang::Tr => Some("tr"),
            SpeechLang::Ar => Some("ar"),
            SpeechLang::Hi => Some("hi"),
            SpeechLang::Ja => Some("ja"),
            SpeechLang::Ko => Some("ko"),
            SpeechLang::Zh => Some("zh"),
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ActivationMode {
    Auto,
    Hold,
    Toggle,
    DoubleTap,
}

impl Default for ActivationMode {
    fn default() -> Self {
        ActivationMode::Auto
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum InsertMode {
    Auto,
    CopyOnly,
}

impl Default for InsertMode {
    fn default() -> Self {
        InsertMode::Auto
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub struct HotkeySpec {
    pub vk: u32,
    #[serde(default)]
    pub ctrl: bool,
    #[serde(default)]
    pub alt: bool,
    #[serde(default)]
    pub shift: bool,
    #[serde(default)]
    pub win: bool,
}

impl Default for HotkeySpec {
    fn default() -> Self {
        HotkeySpec {
            vk: 0xA1, // VK_RSHIFT
            ctrl: false,
            alt: false,
            shift: false,
            win: false,
        }
    }
}

impl HotkeySpec {
    pub fn display(&self) -> String {
        let mut parts: Vec<String> = Vec::new();
        if self.win {
            parts.push("Win".into());
        }
        if self.ctrl {
            parts.push("Ctrl".into());
        }
        if self.alt {
            parts.push("Alt".into());
        }
        if self.shift {
            parts.push("Shift".into());
        }
        parts.push(util::vk_name(self.vk));
        parts.join(" + ")
    }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct Settings {
    pub api_key_protected: String,
    pub model: String,
    pub speech_lang: SpeechLang,
    pub prompt: String,
    pub hotkey: HotkeySpec,
    pub mode: ActivationMode,
    pub insert_mode: InsertMode,
    pub restore_clipboard: bool,
    pub sounds: bool,
    pub history_enabled: bool,
    pub max_seconds: u32,
    pub ui_lang: UiLang,
    pub autostart: bool,
    pub high_priority: bool,
    pub mic_device_id: String,
    pub first_run_done: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            api_key_protected: String::new(),
            model: "whisper-large-v3-turbo".into(),
            speech_lang: SpeechLang::En,
            prompt: String::new(),
            hotkey: HotkeySpec::default(),
            mode: ActivationMode::Auto,
            insert_mode: InsertMode::Auto,
            restore_clipboard: true,
            sounds: false,
            history_enabled: true,
            max_seconds: 300,
            ui_lang: UiLang::Ru,
            autostart: false,
            high_priority: true,
            mic_device_id: String::new(),
            first_run_done: false,
        }
    }
}

impl Settings {
    pub fn load() -> Self {
        let path = util::data_dir().join("settings.json");
        match fs::read_to_string(&path) {
            Ok(text) => match serde_json::from_str::<Settings>(&text) {
                Ok(mut s) => {
                    s.max_seconds = s.max_seconds.clamp(10, 600);
                    s
                }
                Err(e) => {
                    logger::warn(&format!("settings parse error: {e}"));
                    Settings::default()
                }
            },
            Err(_) => Settings::default(),
        }
    }

    pub fn save(&self) -> Result<(), String> {
        util::ensure_dirs();
        let path = util::data_dir().join("settings.json");
        let text = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        fs::write(path, text).map_err(|e| e.to_string())
    }

    pub fn api_key(&self) -> String {
        if self.api_key_protected.is_empty() {
            return String::new();
        }
        let Ok(blob) = base64::engine::general_purpose::STANDARD.decode(&self.api_key_protected)
        else {
            return String::new();
        };
        match unprotect(&blob) {
            Some(bytes) => String::from_utf8_lossy(&bytes).to_string(),
            None => String::new(),
        }
    }

    pub fn set_api_key(&mut self, key: &str) {
        let key = key.trim();
        if key.is_empty() {
            self.api_key_protected.clear();
            return;
        }
        if let Some(blob) = protect(key.as_bytes()) {
            self.api_key_protected = base64::engine::general_purpose::STANDARD.encode(blob);
        }
    }

    pub fn key_is_set(&self) -> bool {
        !self.api_key_protected.is_empty()
    }
}

fn protect(plain: &[u8]) -> Option<Vec<u8>> {
    unsafe {
        let input = CRYPT_INTEGER_BLOB {
            cbData: plain.len() as u32,
            pbData: plain.as_ptr() as *mut u8,
        };
        let mut out = CRYPT_INTEGER_BLOB::default();
        CryptProtectData(
            &input,
            PCWSTR::null(),
            None,
            None,
            None,
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut out,
        )
        .ok()?;
        let data = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
        let _ = windows::Win32::Foundation::LocalFree(Some(windows::Win32::Foundation::HLOCAL(
            out.pbData as *mut core::ffi::c_void,
        )));
        Some(data)
    }
}

fn unprotect(blob: &[u8]) -> Option<Vec<u8>> {
    unsafe {
        let input = CRYPT_INTEGER_BLOB {
            cbData: blob.len() as u32,
            pbData: blob.as_ptr() as *mut u8,
        };
        let mut out = CRYPT_INTEGER_BLOB::default();
        CryptUnprotectData(
            &input,
            None,
            None,
            None,
            None,
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut out,
        )
        .ok()?;
        let data = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
        let _ = windows::Win32::Foundation::LocalFree(Some(windows::Win32::Foundation::HLOCAL(
            out.pbData as *mut core::ffi::c_void,
        )));
        Some(data)
    }
}

pub fn open_data_folder() {
    let path = util::data_dir();
    open_folder(&path);
}

pub fn open_logs_folder() {
    let path = util::data_dir().join("logs");
    open_folder(&path);
}

fn open_folder(path: &std::path::Path) {
    let w = util::wide(&path.to_string_lossy());
    unsafe {
        windows::Win32::UI::Shell::ShellExecuteW(
            None,
            windows::core::w!("open"),
            PCWSTR(w.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL,
        );
    }
}

pub fn open_url(url: &str) {
    let w = util::wide(url);
    unsafe {
        windows::Win32::UI::Shell::ShellExecuteW(
            None,
            windows::core::w!("open"),
            PCWSTR(w.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL,
        );
    }
}
