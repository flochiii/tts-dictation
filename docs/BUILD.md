# Build & release

## Toolchain

- Windows 10/11 x64.
- Rust stable, GNU toolchain pinned by `rust-toolchain.toml`:
  `stable-x86_64-pc-windows-gnu`.
- MinGW-w64 (x86_64) in `PATH` (e.g. WinLibs).
- No Visual Studio build tools are required for the GNU target.

```powershell
rustup show          # should print stable-x86_64-pc-windows-gnu
gcc --version        # MinGW-w64
```

## Build

```powershell
cargo build --release
# target\release\tts.exe  (~1.1 MB)
```

`build.rs`:

1. Generates a multi-size application icon (`assets/icon.ico`) with `png` +
   a small software rasterizer.
2. Compiles `app.rc` (icon 101, manifest) with `embed-resource`.
3. Adds a linker spec that overrides MinGW's default manifest so only
   `assets/app.manifest` (DPI awareness, Common Controls v6, long paths) is
   linked.

Release profile (`Cargo.toml`): `lto = "fat"`, `codegen-units = 1`,
`opt-level = "z"`, `strip = "symbols"`.

## Package

```powershell
powershell -ExecutionPolicy Bypass -File scripts\publish.ps1
# dist\TTS.exe
```

For a release archive, include the portable executable and the installer
scripts:

```
TTS-windows-x64.zip
├── TTS.exe
├── README.md
└── scripts\
    ├── install.ps1
    └── uninstall.ps1
```

## Install / uninstall

`scripts/install.ps1` (self-elevating):

1. Copies `TTS.exe` to `%ProgramFiles%\TTS`.
2. Runs `TTS.exe --install-autostart`, which registers a Task Scheduler task
   (`HighestAvailable`, run whether the user is logged on or not).
3. Starts the app.

`scripts/uninstall.ps1` removes the scheduled task, stops the process and
deletes the installation folder. User data in `%APPDATA%\TTS` is kept unless
`-RemoveData` is passed.

## Release checklist

1. `cargo test` (optional; network tests are ignored by default).
2. `cargo build --release`.
3. Smoke test on a clean profile: key check, dictation into Notepad, into a
   browser field, into a terminal; no-field → clipboard toast.
4. Bump `version` in `Cargo.toml`, update `CHANGELOG.md`.
5. Tag `vX.Y.Z` and create a GitHub Release with:
   - `TTS.exe`
   - `TTS-windows-x64.zip`

## Troubleshooting

- **`unable to find user-specified roots` / TLS panic** — `ureq` must be built
  with `native-tls` and the platform root verifier; both are set in
  `groq::agent()`.
- **Multiple manifests link error** — keep the linker spec emitted by
  `build.rs`; it disables MinGW's default manifest.
- **No tray icon** — `LoadImageW` must receive `hinstance`, not `NULL`.
- **Key check says "model blocked"** — enable Whisper models for the project at
  <https://console.groq.com/settings/project/limits>.
