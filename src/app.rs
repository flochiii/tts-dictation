use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use crate::bus::{AudioErr, GroqErr, InjectOutcome, Msg};
use crate::config::{ActivationMode, Settings};
use crate::history::{self, Entry};
use crate::i18n;
use crate::overlay::{self, OState, OverlayModel, Tone};
use crate::util;
use crate::{audio, groq, hook, inject, logger, sound};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Idle,
    Recording,
    Processing,
}

pub struct App {
    settings: Settings,
    phase: Phase,
    gen: u64,
    started_at: Option<Instant>,
    latched: bool,
    last_tap: Option<Instant>,
    audio_stop: Option<Arc<AtomicBool>>,
    target_hwnd: isize,
    target_app: String,
    duration_ms: u64,
    overlay: Arc<Mutex<OverlayModel>>,
}

pub static APP: OnceLock<Mutex<App>> = OnceLock::new();

impl App {
    pub fn new(settings: Settings) -> App {
        App {
            settings,
            phase: Phase::Idle,
            gen: 0,
            started_at: None,
            latched: false,
            last_tap: None,
            audio_stop: None,
            target_hwnd: 0,
            target_app: String::new(),
            duration_ms: 0,
            overlay: overlay::model(),
        }
    }

    fn strings(&self) -> &'static i18n::Strings {
        i18n::strings(self.settings.ui_lang)
    }

    fn set_overlay(&self, f: impl FnOnce(&mut OverlayModel)) {
        if let Ok(mut m) = self.overlay.lock() {
            f(&mut m);
        }
    }

    pub fn handle(&mut self, msg: Msg) {
        match msg {
            Msg::TriggerDown => self.on_trigger_down(),
            Msg::TriggerUp => self.on_trigger_up(),
            Msg::Cancel => self.on_cancel(),
            Msg::AudioDone { gen, result } => self.on_audio(gen, result),
            Msg::Transcribed { gen, result, wav } => self.on_transcribed(gen, result, wav),
            Msg::InjectionDone {
                gen,
                outcome,
                text,
            } => self.on_injection(gen, outcome, text),
            Msg::CaptureDone(_)
            | Msg::CaptureCancelled
            | Msg::KeyCheck { .. }
            | Msg::OpenSettings => {}
        }
    }

    fn on_trigger_down(&mut self) {
        match self.phase {
            Phase::Recording => {
                if self.latched {
                    self.stop_recording();
                }
            }
            Phase::Idle => {
                let now = Instant::now();
                let mut latched =
                    matches!(self.settings.mode, ActivationMode::Toggle | ActivationMode::DoubleTap);
                if self.settings.mode == ActivationMode::DoubleTap {
                    let dbl = self
                        .last_tap
                        .map(|t| now.duration_since(t) < Duration::from_millis(400))
                        .unwrap_or(false);
                    self.last_tap = if dbl { None } else { Some(now) };
                    if !dbl {
                        return;
                    }
                    latched = true;
                } else {
                    self.last_tap = None;
                }
                self.start_recording(latched);
            }
            Phase::Processing => {}
        }
    }

    fn on_trigger_up(&mut self) {
        if self.phase != Phase::Recording || self.latched {
            return;
        }
        match self.settings.mode {
            ActivationMode::Hold => self.stop_recording(),
            ActivationMode::Auto => {
                let held = self
                    .started_at
                    .map(|t| t.elapsed())
                    .unwrap_or(Duration::ZERO);
                if held < Duration::from_millis(320) {
                    self.latched = true;
                } else {
                    self.stop_recording();
                }
            }
            _ => {}
        }
    }

    fn start_recording(&mut self, latched: bool) {
        self.gen = self.gen.wrapping_add(1);
        let gen = self.gen;
        self.phase = Phase::Recording;
        self.latched = latched;
        self.started_at = Some(Instant::now());
        self.duration_ms = 0;

        let fg = util::foreground_hwnd();
        self.target_hwnd = fg.0 as isize;
        let pid = util::hwnd_pid(fg);
        self.target_app = util::app_display_name(pid);

        let stop = Arc::new(AtomicBool::new(false));
        self.audio_stop = Some(stop.clone());

        overlay::reset_wave();
        let s = self.strings();
        let (status, started) = (s.status_listening.to_string(), self.started_at);
        self.set_overlay(|m| {
            m.state = OState::Listen;
            m.status = status;
            m.tone = Tone::Red;
            m.hide_at = None;
            m.started_at = started;
        });
        overlay::present();
        hook::set_overlay_mode(1);
        if self.settings.sounds {
            sound::start();
        }
        audio::start(gen, self.settings.clone(), stop);
        logger::info(&format!(
            "recording started gen={gen}, target={}",
            self.target_app
        ));
    }

    fn stop_recording(&mut self) {
        if let Some(stop) = &self.audio_stop {
            stop.store(true, Ordering::SeqCst);
        }
        self.duration_ms = self
            .started_at
            .map(|t| t.elapsed().as_millis() as u64)
            .unwrap_or(0);
        self.phase = Phase::Processing;
        let s = self.strings();
        let status = s.status_recognizing.to_string();
        self.set_overlay(|m| {
            m.state = OState::Processing;
            m.status = status;
            m.tone = Tone::Red;
            m.hide_at = None;
            m.started_at = None;
        });
        overlay::present();
        hook::set_overlay_mode(4);
        if self.settings.sounds {
            sound::stop();
        }
        logger::info(&format!(
            "recording stopped gen={} dur={}ms",
            self.gen, self.duration_ms
        ));
    }

    fn on_audio(&mut self, gen: u64, result: Result<Vec<u8>, AudioErr>) {
        if gen != self.gen || self.phase != Phase::Processing {
            return;
        }
        match result {
            Ok(wav) => {
                if self.settings.api_key().trim().is_empty() {
                    let msg = self.strings().err_key.to_string();
                    self.show_error(msg);
                    return;
                }
                groq::spawn(gen, wav, self.settings.clone());
            }
            Err(e) => {
                let s = self.strings();
                let msg = match e {
                    AudioErr::TooShort => s.err_too_short.to_string(),
                    AudioErr::Silent => s.err_silent.to_string(),
                    AudioErr::Device(m) => format!("{}: {}", s.err_unknown, truncate(&m, 60)),
                };
                self.show_error(msg);
            }
        }
    }

    fn on_transcribed(&mut self, gen: u64, result: Result<String, GroqErr>, wav: Vec<u8>) {
        if gen != self.gen {
            return;
        }
        let _ = wav;
        match result {
            Ok(text) => {
                let fg = util::foreground_hwnd();
                let fg_pid = util::hwnd_pid(fg);
                let ours = fg_pid != 0 && fg_pid == util::current_pid();
                let target = if ours { 0 } else { fg.0 as isize };
                self.target_hwnd = target;
                self.target_app = if ours {
                    String::new()
                } else {
                    util::app_display_name(fg_pid)
                };
                logger::info(&format!(
                    "transcribed gen={gen} len={} target={}",
                    text.len(),
                    self.target_app
                ));
                inject::spawn(gen, text, target, self.settings.clone());
            }
            Err(e) => {
                let s = self.strings();
                let body = match e {
                    GroqErr::NoKey | GroqErr::Key => s.err_key.to_string(),
                    GroqErr::Blocked => s.err_model_blocked.to_string(),
                    GroqErr::RateLimited => s.err_429.to_string(),
                    GroqErr::Network(m) => {
                        logger::warn(&format!("groq network: {m}"));
                        s.err_network.to_string()
                    }
                    GroqErr::Server(code, m) => format!(
                        "{} {}",
                        s.err_server.replace("{}", &code.to_string()),
                        truncate(&m, 60)
                    ),
                    GroqErr::Empty => s.err_empty.to_string(),
                    GroqErr::Unknown(m) => {
                        format!("{}: {}", s.err_unknown, truncate(&m, 60))
                    }
                };
                self.show_error(body);
            }
        }
    }

    fn on_injection(&mut self, gen: u64, outcome: InjectOutcome, text: String) {
        if gen != self.gen {
            return;
        }
        if self.settings.history_enabled {
            let status = match outcome {
                InjectOutcome::Inserted => "inserted",
                InjectOutcome::Copied | InjectOutcome::NoField | InjectOutcome::BlockedAdmin => {
                    "copied"
                }
                InjectOutcome::Failed(_) => "error",
            };
            history::append(Entry {
                ts: util::now_unix(),
                time: util::now_time_short(),
                text: text.clone(),
                dur_ms: self.duration_ms,
                app: self.target_app.clone(),
                model: self.settings.model.clone(),
                status: status.to_string(),
            });
        }
        self.phase = Phase::Idle;
        hook::set_overlay_mode(0);
        match outcome {
            InjectOutcome::Inserted => {
                logger::info(format!("inserted into {}", self.target_app).as_str());
                let status = self.strings().status_inserted_done.to_string();
                self.show_toast(status, Tone::Green, 1400);
            }
            InjectOutcome::Copied
            | InjectOutcome::NoField
            | InjectOutcome::BlockedAdmin => {
                let ok = util::set_clipboard_text(&text);
                logger::info("text stored in clipboard");
                if !ok {
                    let msg = self.strings().err_clipboard.to_string();
                    self.show_error(msg);
                    return;
                }
                let status = self.strings().status_copied.to_string();
                self.show_toast(status, Tone::Amber, 2400);
            }
            InjectOutcome::Failed(e) => {
                let s = self.strings();
                let msg = format!("{}: {}", s.err_unknown, truncate(&e, 60));
                self.show_error(msg);
            }
        }
    }

    fn show_toast(&mut self, status: String, tone: Tone, ms: u64) {
        self.set_overlay(|m| {
            m.state = OState::Toast;
            m.status = status;
            m.tone = tone;
            m.hide_at = Some(Instant::now() + Duration::from_millis(ms));
            m.started_at = None;
        });
        overlay::present();
    }

    fn show_error(&mut self, msg: String) {
        self.phase = Phase::Idle;
        hook::set_overlay_mode(0);
        self.set_overlay(|m| {
            m.state = OState::Error;
            m.status = msg;
            m.tone = Tone::Red;
            m.hide_at = Some(Instant::now() + Duration::from_millis(4000));
            m.started_at = None;
        });
        overlay::present();
        logger::warn("error card shown");
    }

    fn on_cancel(&mut self) {
        match self.phase {
            Phase::Recording => {
                if let Some(stop) = &self.audio_stop {
                    stop.store(true, Ordering::SeqCst);
                }
                self.gen = self.gen.wrapping_add(1);
                self.phase = Phase::Idle;
                hook::set_overlay_mode(0);
                overlay::hide_model();
                logger::info("recording cancelled by user");
            }
            Phase::Processing => {
                self.gen = self.gen.wrapping_add(1);
                self.phase = Phase::Idle;
                hook::set_overlay_mode(0);
                overlay::hide_model();
                logger::info("processing cancelled by user");
            }
            Phase::Idle => {}
        }
    }

    pub fn update_settings(&mut self, s: Settings) {
        self.settings = s;
    }
}

pub fn handle(msg: Msg) {
    if let Some(m) = APP.get() {
        if let Ok(mut app) = m.lock() {
            app.handle(msg);
        }
    }
}

pub fn set_settings(s: Settings) {
    if let Some(m) = APP.get() {
        if let Ok(mut a) = m.lock() {
            a.settings = s;
        }
    }
}

fn truncate(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        return s.to_string();
    }
    let mut out: String = s.chars().take(n).collect();
    out.push('…');
    out
}
