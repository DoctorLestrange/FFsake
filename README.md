<div align="center">
  <img src="assets/ffsake.svg" alt="FFsake Logo" width="88" height="88" />
  <h1>FFsake</h1>
  <p><strong>Native Rust &amp; Slint FFmpeg Command Studio with FFprobe Inspection, Intelligent Scaling &amp; Persistent Profiles</strong></p>

  <p>
    <a href="https://github.com/DoctorLestrange/FFsake/actions/workflows/ci.yml"><img src="https://img.shields.io/badge/CI-cargo%20test-3a3a3a?style=flat-square" alt="CI" /></a>
    <a href="https://github.com/DoctorLestrange/FFsake/releases"><img src="https://img.shields.io/badge/release-v0.5.0-D98A3C?style=flat-square" alt="Release v0.5.0" /></a>
    <img src="https://img.shields.io/badge/rust-stable-3a3a3a?style=flat-square" alt="Rust" />
    <img src="https://img.shields.io/badge/UI-Slint-3a3a3a?style=flat-square" alt="Slint" />
    <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-3a3a3a?style=flat-square" alt="MIT License" /></a>
  </p>
</div>

---

**FFsake** is a fast, native desktop application built in **Rust** and **Slint** that analyzes media files with `ffprobe`, lets you configure every video, audio, filter, scaling, trim, and muxing option in an uncluttered interface, and builds verified, shell-quoted FFmpeg commands ready to execute in your terminal.

## Features

- **Native Speed & Zero Runtime Bloat**: Compiled to a single native executable with instant startup and responsive UI rendering.
- **FFprobe Media Inspector**: Drag and drop or browse media files to inspect container format, duration, size, overall bitrate, chapters, and every video, audio, and subtitle stream.
- **Codec-Accurate Command Generation**:
  - Software encoders: `libx264`, `libx265` (with `-tag:v hvc1` & 2-pass `x265-params`), `libsvtav1`, `libaom-av1`, `libvpx-vp9` (with `-b:v 0` for CRF), `prores_ks`, `ffv1`, and palette-generated `gif`.
  - Hardware encoders: NVIDIA NVENC (`h264_nvenc`, `hevc_nvenc`, `av1_nvenc`), Intel QSV (`h264_qsv`, `hevc_qsv`), and AMD AMF (`h264_amf`, `hevc_amf`).
  - Encoder Library Tuning: Codec-aware controls for **SAO** (`libx265`), **Deblocking Filter** (`alpha`/`beta`, disable, SVT-AV1 DLF, QSV `dblk_idc`), **AV1 CDEF & Loop Restoration**, **Adaptive Quantization (AQ & Strength)**, **Psychovisual (`psy-rd` / `psy-rdoq`)**, **B-Frames**, **Reference Frames**, **RC Lookahead**, **Film Grain Synthesis** (`libsvtav1`), and merged custom library parameter strings (`-x265-params`, `-x264-params`, `-svtav1-params`, `-aom-params`, `-qsv_params`).
  - Audio encoders: `aac`, `libopus`, `libmp3lame`, `flac`, `ac3`, `eac3`, `libvorbis`, `pcm_s16le`, `alac`, plus EBU R128 loudness normalization (`loudnorm`).
- **Intelligent Resolution & Scaling**:
  - Presets for `4K (2160p)`, `1440p`, `1080p`, `720p`, `480p`, `360p`, and custom dimensions (automatically adapting for portrait vs. landscape inputs).
  - Aspect-ratio-locked preview: edit Width or Height and the opposite side populates from the probed video's aspect ratio for review while the FFmpeg command specifies only the driving dimension (`W:-2` or `-2:H`).
  - Scaling policies (`Allow Downscale & Upscale`, `Downscale Only`, `Upscale Only`) and algorithms (`lanczos`, `bicubic`, `spline`, `bilinear`, `area`, `neighbor`).
- **Real-Time Validation**: Catches same-file overwrite errors, container/codec mismatches, invalid timestamps/FPS, unsupported Opus sample rates, and stream-copy vs. filter conflicts.
- **Multi-Shell Output**: Proper quoting and line-continuation for **PowerShell**, **CMD**, and **Bash / Zsh**, clipboard copy, and script export (`.ps1`, `.bat`, `.sh`).
- **Multi-File Batch Queue**: Select or drop multiple media files together, inspect individual streams in the queue, configure a shared suffix/output folder, and construct batch commands with per-file scaling and validation.
- **Standalone Single-Instance Command Runner (`FFsake Runner`)**: Click **Run in Runner** from FFsake or launch `ffsake-runner` independently to execute generated or custom FFmpeg commands in a detached process with strict single-instance enforcement, dual progress bars (current file + total queue), live console output (`Auto-scroll`, copy, save log), real process **Pause / Continue** (`NtSuspendProcess` / `SIGSTOP`), **Skip File**, **Cancel**, and OS-enforced **CPU Core / Thread Control** (`Auto (All Cores)`, `Limit Threads` with physical-core-first ordering, and `Specific Cores...` affinity pin/live updates on Windows/Linux; `proc_pidinfo` token-bucket CPU quota governor on macOS).
- **Persistent Profiles, Window Geometry & Dual Themes**: 9 built-in profiles, custom saved profiles, persistent settings/config and window maximized/size/position state across launches, restore-defaults options, pure neutral **Dark Graphite** (zero blue tint), and eye-friendly **Soft Off-White** light mode.

---

## Download Standalone App (`v0.5.0`)

Prebuilt native installers and portable archives (requiring **no Rust or external UI libraries**) are available on the [**Releases**](https://github.com/DoctorLestrange/FFsake/releases) page:

| Platform | Download | Notes |
| --- | --- | --- |
| **Windows Installer (x64)** | `FFsake-v0.5.0-windows-x64-setup.exe` | Standard Windows installer (`FFsake.exe` + `ffsake-runner.exe`, Start Menu shortcuts & uninstaller) |
| **Windows Portable (x64)** | `FFsake-v0.5.0-windows-x64.zip` | Extract and launch `FFsake.exe` or `ffsake-runner.exe` |
| **Linux Package (Debian / Ubuntu x64)** | `FFsake-v0.5.0-linux-x64.deb` | Install via `sudo apt install ./FFsake-v0.5.0-linux-x64.deb` |
| **Linux Portable / Script Installer (x64)** | `FFsake-v0.5.0-linux-x64.tar.gz` | Run `./FFsake`, `./ffsake-runner`, or `./install.sh` for desktop integration |

> **FFmpeg Requirement:** FFsake uses `ffmpeg` and `ffprobe` on your system `PATH` (or placed next to the `FFsake` executable, or configured under **Settings**).

---

## Building from Source

### Prerequisites
- [Rust](https://rustup.rs/) stable toolchain (`1.95+` recommended)
- `ffmpeg` and `ffprobe` on `PATH` (or configured inside Settings)
- On Linux: standard Slint/X11/OpenGL dev packages (`libgl1-mesa-dev libegl1-mesa-dev libxkbcommon-dev libxcb-shape0-dev libxcb-xfixes0-dev libfontconfig1-dev pkg-config`)

### Build & Run

```bash
git clone https://github.com/DoctorLestrange/FFsake.git
cd FFsake
cargo run --release
```

### Run Tests

```bash
cargo test
```

---

## Project Layout

```text
├── Cargo.toml                   # Crate dependencies & release profile
├── build.rs                     # Compiles Slint UI & embeds Windows icon resource
├── assets/                      # App icons (SVG, PNG, ICO)
├── ui/
│   ├── theme.slint              # Dark Graphite & Soft Off-White themes
│   ├── components.slint         # Custom Slint UI widgets
│   ├── state.slint              # Global reactive UI state & callbacks
│   ├── sidebar.slint            # Input drop zone, ffprobe inspector & output target
│   ├── tabs.slint               # Video (w/ scaling), Audio, Filters, Trim & Mux, Advanced
│   ├── dialogs.slint            # Save Profile, Settings & Confirmation modals
│   ├── main.slint               # MainWindow layout & sticky command dock
│   └── runner.slint             # Standalone FFsake Runner layout & progress/console UI
├── src/
│   ├── lib.rs                   # Library exports & app constants
│   ├── main.rs                  # FFsake Slint controller, winit drag-drop & async ffprobe
│   ├── bin/runner.rs            # Detached single-instance FFsake Runner & process executor
│   ├── models.rs                # Config, stream & settings structs
│   ├── ffprobe.rs               # Cancellable ffprobe runner & JSON parser
│   ├── command_builder.rs       # FFmpeg command generator, validator & shell quoter
│   ├── runner_core.rs           # Shell-aware FFmpeg command parser, progress & console buffer
│   ├── cpu_affinity.rs          # OS-enforced CPU core/thread affinity & macOS quota governor
│   ├── single_instance.rs       # OS mutex/flock single-instance guard & local IPC handoff
│   └── persistence.rs           # Persistent settings, profiles & restore defaults
└── tests/                       # Unit, persistence & real FFmpeg integration tests
```

## License

Licensed under the [MIT License](LICENSE).
