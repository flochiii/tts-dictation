# Changelog

All notable changes to this project are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/).

## [0.2.0] - 2026-11-30

### Added

- 16 speech languages plus auto-detect: English (default), Ukrainian, Russian,
  Spanish, French, German, Italian, Portuguese, Dutch, Polish, Turkish, Arabic,
  Hindi, Japanese, Korean, Chinese.
- Dark Material history window: owner-drawn rows with aligned timestamp / app /
  text / status columns, color-coded status, owner-drawn pill buttons, dark
  title bar.
- Fluent icon glyphs in the overlay (Segoe Fluent Icons with Segoe MDL2 Assets
  fallback) for inserted, copied and error states.
- Smooth sine-eased animations: a soft pulsing record dot and breathing
  "Transcribing…" dots instead of stepped switching.

### Changed

- The insertion target is resolved when the transcript is ready instead of when
  recording starts, so switching tabs/windows mid-dictation inserts into the
  field that is focused at the end (falls back to the clipboard when the focused
  window belongs to TTS itself).
- New installs default to the English UI and English speech language.

### Fixed

- Light theme artifacts in the corners of owner-drawn buttons in the history
  window.
- Icon glyphs drawn with the wrong font (missing icon) because `GetTextFaceW`
  returns the face-name length including the trailing NUL.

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
