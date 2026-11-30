# TTS — Voice Dictation for Windows

[![Release](https://img.shields.io/github/v/release/flochiii/tts-dictation?style=flat-square)](https://github.com/flochiii/tts-dictation/releases/latest)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue?style=flat-square)](LICENSE)
[![Platform](https://img.shields.io/badge/platform-Windows%2010%2F11-0078D6?style=flat-square&logo=windows)](https://github.com/flochiii/tts-dictation/releases/latest)
[![Rust](https://img.shields.io/badge/rust-stable-orange?style=flat-square&logo=rust)](Cargo.toml)

A tiny, native voice-dictation app for Windows with the same workflow as Spokenly:
**press a hotkey → speak → release → the transcript is typed into the focused field.**
If no text field is focused, the text stays in the clipboard and the overlay closes itself.

Built in Rust on top of Win32 (`windows-rs`) — no .NET, no Electron, no WebView, no runtime.

- Idle footprint: **~1.6 MB private working set**, single **~1.1 MB** `.exe`
- Speech recognition: **Groq Whisper** (`whisper-large-v3-turbo` by default)
- Dark, translucent, auto-dismissing overlay
- 16 speech languages, English by default

<p align="center">
  <img src="docs/screenshots/overlay.png" alt="Recording overlay" width="372">
</p>

## Screenshots

| Settings | History |
| --- | --- |
| <img src="docs/screenshots/settings.png" alt="Settings" width="420"> | <img src="docs/screenshots/history.png" alt="History" width="410"> |

## Features

- **Global hotkey** — Right Shift by default; left Shift is untouched. Modes:
  auto (tap or hold), hold-to-talk, tap to start/stop, double-tap.
- **Overlay states** — listening with a soft pulsing indicator, live level meter
  and timer; "Transcribing…" with smoothly animated dots; inserted, copied and
  error toasts with Fluent icons. Everything closes automatically
  (1.4 s / 2.4 s / 4 s), no close buttons.
- **Insertion** — the target is resolved when the transcript is ready, so you can
  switch windows or tabs mid-dictation: the text goes to the field focused at
  the end. Clipboard + `Ctrl+V` (`Shift+Insert` in consoles) with optional
  clipboard restore. If no text field is focused, the text is copied and a
  short toast is shown.
- **Groq integration** — multipart upload to `audio/transcriptions`, verbose
  JSON, automatic fallback `whisper-large-v3 → whisper-large-v3-turbo` when a
  model is blocked for the project.
- **API key check** — verifies the key against the real audio endpoint (silent
  200 ms WAV probe), not just `GET /models`.
- **Speech languages** — English (default), Ukrainian, Russian, Spanish, French,
  German, Italian, Portuguese, Dutch, Polish, Turkish, Arabic, Hindi, Japanese,
  Korean, Chinese, plus Whisper auto-detect.
- **History** — every successful transcription with target app, duration and
  status in a dark, searchable window.
- **Logs** — rotating text log next to the settings (`%APPDATA%\TTS\logs`).
- **Autostart & priority** — `HighestAvailable` scheduled task, optional `High`
  process priority.
- **Localization** — English, Ukrainian, Russian UI (new installs default to English).

## Requirements

- Windows 10/11 x64.
- [Groq API key](https://console.groq.com/keys).
- Rust stable (GNU toolchain) + MinGW-w64 in `PATH` to build from source.

## Groq setup (important)

1. Create an API key: <https://console.groq.com/keys>.
2. Put it in **Settings → Groq API → Проверить / Check**.
3. **Enable the Whisper models for your project**:
   <https://console.groq.com/settings/project/limits>

   Groq may block `whisper-large-v3` / `whisper-large-v3-turbo` on the project
   level even though `GET /models` succeeds (`403 model_permission_blocked_project`).
   The app detects this, shows a clear message and automatically falls back to
   `turbo`, but transcription only works after the models are enabled for the
   project.

## Build

```powershell
cargo build --release
# target\release\tts.exe
```

The icon is generated at build time and embedded with the DPI / Common Controls v6
manifest (see `build.rs`). The release profile is tuned for size:
`lto = "fat"`, `opt-level = "z"`, `strip = "symbols"`.

Details: [docs/BUILD.md](docs/BUILD.md).

## Install (optional, autostart as admin)

The app is fully portable — just run `tts.exe`. To install it into
`%ProgramFiles%\TTS` and register an administrator autostart task:

```powershell
# Elevated PowerShell
powershell -ExecutionPolicy Bypass -File scripts\install.ps1
```

Uninstall:

```powershell
powershell -ExecutionPolicy Bypass -File scripts\uninstall.ps1
```

Settings and history live in `%APPDATA%\TTS`; uninstall keeps them unless asked
to remove.

## Usage

1. Focus any text field (browser, editor, chat, terminal).
2. Press **Right Shift** and speak.
3. Release — the text is inserted.

- `Esc` while recording cancels.
- When no text field is focused, the text is copied to the clipboard.
- Change the hotkey, activation mode, microphone, model, speech language,
  prompt, max duration and interface language in Settings.

## Architecture

`hook → bus → main window → app state machine → WASAPI capture → Groq → inject/overlay`

See [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) for the module map and the
reasoning behind the Win32/WASAPI/layered-window choices.

## Privacy

- The Groq API key is encrypted with **DPAPI** (per-user) inside
  `%APPDATA%\TTS\settings.json`.
- Audio is sent only to the configured Groq endpoint for transcription.
- History, logs and settings stay on the machine; nothing else is transmitted.

## Limitations

- Groq does not stream transcription: text appears after you stop speaking.
- Groq free tier: 20 requests/minute.
- Windows only (Win32 APIs, WASAPI, Task Scheduler).

## License

[MIT](LICENSE)
