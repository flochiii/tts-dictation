# Architecture

TTS is a single native Windows process. There is no runtime, no web view and no
background service: one hidden main window owns the tray icon, the keyboard hook
feeds a small message bus, and short-lived worker threads do audio capture,
HTTP and text insertion.

```
┌────────────┐   Msg    ┌────────────────┐   Msg    ┌────────────────────┐
│  hook.rs   │ ───────► │  bus.rs (HWND) │ ───────► │      main.rs       │
│ WH_KEYBOARD│          │  WM_APP_WAKE   │          │  window + tray     │
└────────────┘          └────────────────┘          └─────────┬──────────┘
                                                              │
                                          ┌───────────────────▼───────────┐
                                          │           app.rs              │
                                          │  Idle → Recording → Processing│
                                          └───┬───────────┬───────────┬───┘
                                              │           │           │
                                       ┌──────▼───┐ ┌─────▼────┐ ┌────▼─────┐
                                       │ audio.rs │ │ groq.rs  │ │inject.rs │
                                       │  WASAPI  │ │  ureq    │ │clipboard │
                                       └──────────┘ └──────────┘ │+SendInput│
                                                                 └──────────┘
                                              overlay.rs (UI) · history.rs (JSONL)
```

## Modules

| Module | Responsibility |
| --- | --- |
| `main.rs` | Entry point, single-instance mutex, hidden main window, message routing, tray lifecycle, CLI flags (`--autostart`, `--install-autostart`, `--uninstall-autostart`). |
| `hook.rs` | Low-level keyboard hook (`WH_KEYBOARD_LL`) on its own thread. Implements the trigger key (Right Shift by default) and activation modes: auto, hold, toggle, double-tap. Supports a capture mode used by Settings to rebind the hotkey. Esc cancels an active recording. |
| `bus.rs` | Global main-window handle + `WM_APP_WAKE`. Worker threads push `Msg` values and wake the UI thread. |
| `app.rs` | Dictation state machine (`Idle → Recording → Processing`), audio start/stop, Groq worker, injection worker, overlay updates, history append. |
| `audio.rs` | Direct WASAPI capture (`IAudioCaptureClient`) with `AUTOCONVERTPCM` to 16 kHz mono PCM16. Publishes a peak level atomically for the overlay meter, trims leading/trailing silence with an adaptive threshold and enforces the max duration. |
| `groq.rs` | `ureq` client for `POST /openai/v1/audio/transcriptions` (multipart WAV, `verbose_json`). Key check via `GET /models` plus a 200 ms silent-WAV probe of the real endpoint. Automatic model fallback and structured errors (`Key`, `Blocked`, `Rate`, `Network`, …). |
| `inject.rs` | Clipboard + `SendInput`. Uses UI Automation to find the focused text field; sends `Ctrl+V` (or `Shift+Insert` in console windows), optionally restores the previous clipboard. Returns `Inserted` / `Copied` / `NoTarget`. |
| `uia.rs` | Small UI Automation helpers around the focused element. |
| `overlay.rs` | Frameless layered window (`WS_EX_LAYERED | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TOPMOST`) rendered into a 32-bit top-down DIB and presented with `UpdateLayeredWindow`. States: listening, transcribing, inserted, copied, error. Auto-dismiss with fade-out. |
| `settings_ui.rs` | Owner-drawn dark settings window (see Design notes). |
| `history.rs` / `history_ui.rs` | Local transcription history (JSONL) and its list window. |
| `config.rs` | `Settings` model, DPAPI-encrypted API key, load/save in `%APPDATA%\TTS`, folder/URL helpers. |
| `tray.rs` | `Shell_NotifyIcon` icon, tooltip and right-click menu. Left click opens Settings. |
| `autostart.rs` | `HighestAvailable` scheduled task for autostart and process priority. |
| `i18n.rs` | RU / UK / EN strings. |
| `logger.rs`, `sound.rs`, `util.rs` | File log, audio cues, Win32 helpers. |

## Threads

1. **UI thread** — message loop, tray, overlay timers, settings window (its own
   thread with its own message loop), history window.
2. **Hook thread** — `WH_KEYBOARD_LL`; never blocks.
3. **Capture thread** — WASAPI; stops via a channel/flag and posts the PCM.
4. **Worker threads** — Groq upload (ureq), clipboard/SendInput, key check.

All worker entry points are wrapped in `catch_unwind` where a panic would kill a
long-lived thread.

## Overlay rendering

The overlay is a layered window updated by a timer (33 ms while recording or
transcribing, 150 ms for toasts). The frame is drawn with plain GDI into a
32-bit top-down DIB section:

- `UpdateLayeredWindow` requires **premultiplied alpha** — RGB must be
  multiplied by the per-pixel alpha before presentation, otherwise the card
  looks washed out and the desktop shows through.
- Rounded corners use a signed-distance function for anti-aliased coverage.
- Text uses `Segoe UI Variable Text` at DPI-scaled sizes.
- Recording state: a soft record dot whose color and radius breathe with a
  smooth-step sine (no hard switching).
- Transcribing state: three dots whose intensity follows a continuous sine wave
  with a per-dot phase offset.
- Toasts and errors use glyphs from **Segoe Fluent Icons** with a fallback to
  **Segoe MDL2 Assets** (checked through `GetTextFaceW`).
- A fade-out is applied by scaling the remaining `hide_at` time (220 ms).

## Audio pipeline

1. `IMMDeviceEnumerator` → default (or configured) capture device.
2. `IAudioClient3` in shared mode with `AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM`
   (16 kHz, mono, PCM16).
3. Capture thread reads packets, computes a peak level for the meter, trims
   silence at both ends with an adaptive threshold, then converts to WAV.
4. WAV is uploaded to Groq; the overlay switches to "Transcribing…".

## Groq client

- HTTPS through `ureq` with **native-tls + platform root verifier**
  (`TlsProvider::NativeTls`, `RootCerts::PlatformVerifier`). Rustls defaults
  were unusable with the bundled TLS on target machines.
- Model fallback: if the API returns `403 model_permission_blocked_project` for
  `whisper-large-v3`, the request is retried once with `whisper-large-v3-turbo`.
- Key check performs a real 200 ms silent-WAV transcription probe, because
  `GET /models` can succeed while audio models are blocked for the project.

## Insertion

1. The target window is resolved **when the transcript is ready** (not when
   recording starts), so switching windows or tabs mid-dictation inserts into
   the field focused at the end. If the foreground window belongs to TTS itself,
   the text goes to the clipboard instead of injecting into the app.
2. Read the focused element (UI Automation) to decide whether insertion is possible.
3. Save the clipboard, put the transcript there.
4. Wait until the trigger key is released (avoid `Ctrl+Shift+V`), then send
   `Ctrl+V` via `SendInput`, or `Shift+Insert` for console windows.
5. Restore the previous clipboard if enabled.
6. If no text target exists, keep the text in the clipboard and show the
   "Copied" toast.

The speech language passed to Groq comes from a fixed list of 16 languages
(English default) plus auto-detect.

## Persistence

- `%APPDATA%\TTS\settings.json` — settings; the API key is encrypted with
  `CryptProtectData` (DPAPI, current user) and stored base64.
- `%APPDATA%\TTS\history.jsonl` — one JSON object per successful transcription.
- `%APPDATA%\TTS\logs\tts.log` — timestamped log with size-based rotation.

## Design notes and pitfalls

- **Owner-draw checkboxes keep no state.** With `BS_OWNERDRAW`, `BM_SETCHECK` /
  `BM_GETCHECK` are ignored; the check state must live in the app and be
  toggled on `BN_CLICKED`.
- **`LoadImageW` needs the module instance.** Passing `NULL` with
  `MAKEINTRESOURCE(101)` silently fails and the tray shows no icon.
- **Tray menu on right click only.** `WM_TRAYICON` carries the mouse event in
  `lParam`; handle `WM_RBUTTONUP` / `WM_CONTEXTMENU` for the menu and
  `WM_LBUTTONUP` for the settings window.
- **Empty strings and `DrawTextW`.** Passing an empty `Vec<u16>` to `DrawTextW`
  reads a dangling pointer; `Painter::text`/`measure` return early on empty input.
- **Icon font detection.** `GetTextFaceW` returns the face-name length *including*
  the trailing NUL; strip it before comparing names, otherwise the icon-font
  check fails silently and glyphs render as tofu.
- **DPI.** Windows are created per-monitor DPI aware; layout uses a scale factor
  from `GetDpiForWindow`/`GetDpiForSystem`.
- **Memory.** The app avoids heavy UI frameworks; GDI drawing and static buffers
  keep the private working set around 1.6 MB at idle.
