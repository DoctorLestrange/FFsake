# Changelog

All notable changes to **FFsake** will be documented in this file.

## [0.2.1] - 2026-12-13

### Fixed
- Eliminated the brief startup flash on Windows when relaunching maximized by deferring `set_maximized(true)` until the first visible rendered frame instead of triggering `SW_MAXIMIZE` before initialization.

### Added
- Added a dedicated **Break Command** toggle alongside **Multi-line**: **Break Command** breaks an individual FFmpeg command's flags across lines using shell line continuations, while **Multi-line** controls separating multiple commands (batch / 2-pass) across lines vs chaining with `;` / `&&`.
- Added native Windows installer (`FFsake-v*-windows-x64-setup.exe` via Inno Setup), Debian/Ubuntu `.deb` installer (`FFsake-v*-linux-x64.deb`), and Linux desktop `install.sh` / `uninstall.sh` scripts in GitHub Releases.

## [0.2.0] - 2026-12-13

### Added
- **Window State, Size & Position Persistence**: FFsake remembers whether the window was maximized or windowed across restarts, restores normal windowed position and size (including on un-maximize), and validates coordinates against available displays.
- **Multi-File Batch Selection & Batch Command Construction**: Select or drag-and-drop multiple media files into an interactive **Batch Queue** (`Browse...`, `+ Add...`, per-item inspection & removal, cooperative background `ffprobe` inspection) with shared container, suffix, output folder targeting, duplicate-name disambiguation, and multi-shell batch command / script generation.

## [0.1.0] - 2026-12-06

### Added
- Native **Rust + Slint** desktop application for instant startup and responsive UI.
- Drag-and-drop media inspection via `ffprobe` displaying container, duration, file size, bitrate, chapters, and per-stream details.
- Codec-aware command builder supporting `libx264`, `libx265` (`hvc1` & 2-pass), `libsvtav1`, `libaom-av1`, `libvpx-vp9`, NVIDIA NVENC, Intel QSV, AMD AMF, Apple ProRes (`prores_ks`), FFV1, and palette-generated GIFs.
- Intelligent **Resolution & Scaling** in the Video tab with presets (`4K`, `1440p`, `1080p`, `720p`, `480p`, `360p`), aspect-ratio preview, `Downscale Only` / `Upscale Only` policies, and selectable scaling algorithms.
- Dedicated tabs for **Video**, **Audio** (including `loudnorm`), **Filters & Subtitles**, **Trim & Mux**, and **Advanced** flags.
- Multi-shell command formatting (**PowerShell**, **CMD**, **Bash / Zsh**), single/multi-line toggle, clipboard copy, and script export (`.ps1`, `.bat`, `.sh`).
- Persistent settings and custom profiles with 9 built-in presets and restore-defaults options.
- Pure neutral **Dark Graphite** (zero blue tint) and eye-friendly **Soft Off-White** themes.
- GitHub Actions CI and automated `v0.1.0` standalone native builds for Windows and Linux.
