# Changelog

All notable changes to this project are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/).

## [0.1.0] - 2026-11-30

### Added

- Native Windows dictation: Right Shift hotkey, hold/toggle/double-tap/auto modes.
- Dark translucent layered overlay with listening meter, transcribing, inserted,
  copied and error states; auto-dismiss with fade-out, no buttons.
- WASAPI capture with 16 kHz mono conversion, adaptive silence trimming,
  max-duration guard and live level meter.
- Groq Whisper client (`whisper-large-v3-turbo` default) with multipart upload,
  verbose JSON, `403` model-block detection and automatic fallback to turbo.
- Deep API key check through a silent 200 ms WAV probe (models list alone is not
  enough).
- Text insertion through the clipboard and `SendInput` (`Ctrl+V`, `Shift+Insert`
  in consoles), optional clipboard restore, "copied" fallback when no text field
  is focused.
- Dark Material settings window (owner-drawn), DWM dark title bar, custom
  checkboxes and dark combo boxes.
- History window with local JSONL storage, logs, RU/UK/EN interface,
  microphone picker, speech language, prompt, hotkey rebinding.
- Tray icon with logo, left-click → settings, right-click menu; tooltip updates.
- Autostart through a `HighestAvailable` scheduled task and optional high
  process priority (24/7 use).
- Portable `TTS.exe` (~1.1 MB), ~1.6 MB idle private working set; PowerShell
  install/uninstall/publish scripts, MIT license.

### Fixed

- Crash in `DrawTextW` on empty strings in the overlay painter.
- Washed-out overlay caused by non-premultiplied layered alpha.
- Missing tray icon (icon resource loaded without the module instance).
- SSL failures in `ureq` (native-tls + platform root verifier).
- Settings: API-key row clipping and right-edge button overflow.
