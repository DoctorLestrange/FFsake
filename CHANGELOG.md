# Changelog

All notable changes to **FFsake** will be documented in this file.

## [0.5.1] - 2026-12-23

### Added
- **Dismissible Notification Banner (`FFsake Runner`)**: Added a vertically centered **`×`** close button at the right end of the top notification banner (`RunnerState.dismiss_banner`) with text elision so long messages never push the button off-screen. Dismissing clears `EngineShared::banner` under the engine lock so the banner stays closed across UI sync ticks until a new notification arrives.

## [0.5.0] - 2026-12-23

### Added
- **Live Queue Appending (`FFsake Runner`)**: Added a **`+ Add...`** button in the **QUEUE** header (enabled both when idle and during active encoding) that opens a validation dialog with a multi-line monospace command box, **Load Script...**, **Clear**, live `parse_commands` verification badge, wrapped error details, and non-blocking duplicate-output warnings.
- **Pending Job Reordering & Removal (`FFsake Runner`)**: Added inline **`↑`**, **`↓`**, and **`×`** controls directly on `Pending` queue rows that have not started yet, backed by stable job IDs (`EncodeJob::id`) so active and completed jobs can never be altered or shifted mid-run.
- **Append Incoming IPC Commands While Encoding (`FFsake Runner`)**: Added **`Append to Queue`** directly on the FFsake IPC handoff banner so incoming commands can be queued immediately during an active encode without waiting for completion.
- **Dynamic Worker Loop & Background Duration Probing (`FFsake Runner`)**: Refactored the Runner worker thread to dynamically claim the next `Pending` job under the engine lock with atomic empty-queue finalization, and added background `ffprobe` duration probing matched by job ID for newly appended jobs.

### Fixed
- **Queue Control & Status Pill Vertical Alignment (`FFsake Runner`)**: Vertically centered inline **`↑`**, **`↓`**, and **`×`** buttons on pending queue rows and the live validation status pill inside the **Add Commands** modal.
- **Resumed Partial Queue ETA & Emptied Custom Queue Handling (`FFsake Runner`)**: Computed ETA relative to `run_baseline_progress` so resuming a partially finished queue reports accurate remaining time, kept emptied custom queues authoritative so **Start Encode** never resurrects stale commands from the text box, and eliminated a stale `cancel_flag` race during background duration probing.

## [0.4.2] - 2026-12-21

### Fixed
- **Last Queue Job Stuck on `Pending` After Completion (`FFsake Runner`)**: Fixed a TOCTOU race where the UI poll timer stopped right after the worker finished between `sync_runner_ui` returning and checking `engine.is_running`, leaving the final job stuck on `Pending` because the worker's `upgrade_in_event_loop` wakeup was a no-op. `sync_runner_ui` now returns the `is_running` flag from the exact same lock snapshot it rendered, and the worker dispatches immediate `RunnerState.request_ui_sync()` wakeups on job start, skip, completion, failure, cancellation, and finalization.
- **Completed/Skipped Status Banner & Row Diffing (`FFsake Runner`)**: Treated queues where every job is `Completed` or `Skipped` as finished (`All files finished` / `100%`) in the current-file bar and skipped redundant `VecModel::set_row_data` updates for unchanged rows.
- **UTF-8 Boundary Safety in Stderr Stats Buffer (`FFsake Runner`)**: Replaced raw byte-offset `status_acc.drain(..keep)` with char-boundary-safe `truncate_utf8_tail` to prevent potential reader-thread panics (and mutex poisoning) when FFmpeg emits non-ASCII filenames or metadata.

## [0.4.1] - 2026-12-16

### Fixed
- **Runner Settings Cancel & CPU Modal Overflow (`FFsake Runner`)**: Fixed the Runner Settings dialog **Cancel** button calling `cancel_cpu_modal()` (which discarded staged CPU changes instead of simply closing Settings), and constrained the **Specific Cores** grid `ScrollView` content width so multi-row core selections never overflow horizontally.
- **2-Pass `libx265` / `libx264` Logfile Isolation (`FFsake Runner`)**: Extracted `stats=...` from `-x265-params` / `-x264-params` (and recognized `-x264-params pass=...` plus implicit relative `-pass` logfiles) so 2-pass encodes reliably execute inside an isolated writable temp directory instead of failing in read-only install directories, with case-insensitive path matching on Windows.
- **Relative Output Paths for Open Output Folder (`FFsake Runner`)**: Filtered empty `Path::parent()` components cleanly so **Open Output Folder** and its enabled state work reliably when output paths are relative filenames (e.g. `output.mp4`).
- **Window State & Geometry Persistence (`FFsake` & `FFsake Runner`)**: Prevented startup `ensure_window_on_screen` positioning from racing with initial `set_maximized(true)`, sampled `RunnerWindow` maximized/size/position directly on close and force-close before saving settings, and extended force-close wait for clean temp-workdir removal.
- **Encoder Parameter Bounds & Validation (`FFsake Constructor`)**: Enforced verified FFmpeg limits (`libx265` `ref <= 8` with `0 = Auto`, `aq-strength 0.0–3.0`, `psy-rd 0.0–5.0`, `psy-rdoq 0.0–50.0`; `libaom-av1` `-lag-in-frames 0–48`; `libvpx-vp9` `-lag-in-frames 0–25`), updated batch container extension (`batch_output_ext`) immediately on container/profile changes, kept negative composite values like `-deblock -1:0` paired on one line under **Break Command**, and added crop dimension validation (`<= 0` or whitespace).

## [0.4.0] - 2026-12-16

### Added
- **Encoder Library Tuning & Params (`FFsake Constructor`)**: Added codec-aware **Encoder Library Tuning & Params** controls in the **Video** tab (`VideoConfig` persisted across settings and custom profiles):
  - **libx265**: Sample Adaptive Offset (**SAO** — Auto / Enabled / Limited SAO / Disabled `sao=0`), **Deblocking Filter** (Auto / `no-deblock=1` / comma-separated `deblock=alpha,beta`), **AQ Mode (0–4)** & **AQ Strength (0.0–3.0)**, **Psy-RD (0.0–5.0)** & **Psy-RDOQ (0.0–50.0)**, **B-Frames (0–16)**, **Reference Frames (1–8)**, **RC Lookahead (0–250)**, and custom **`-x265-params`** merged cleanly alongside `lossless=1` and 2-pass `pass`/`stats` without duplicate `-x265-params` flags.
  - **libx264**: **Deblocking Filter** (`-deblock alpha:beta` or `no-deblock=1`), **AQ Mode (0–3)** & **AQ Strength**, **Psy-RD (`<rd>` or `<rd>:<trellis>`)**, **B-Frames (`-bf`)**, **Reference Frames (`-refs`)**, **RC Lookahead (`-rc-lookahead`)**, and custom **`-x264-params`**.
  - **libsvtav1**: In-loop **DLF** (`enable-dlf`), **CDEF** (`enable-cdef`), **Loop Restoration** (`enable-restoration`), **AQ Mode (0–2)**, **Lookahead (0–120)**, **Film Grain Synthesis (0–50)**, **Tune**, and custom **`-svtav1-params`** merged into a single `-svtav1-params` option.
  - **libaom-av1 / libvpx-vp9**: **`-enable-cdef`**, **`-enable-restoration`**, **`-aq-mode`**, **`-lag-in-frames`**, and **`-aom-params`** (`libaom-av1`).
  - **Hardware Encoders (NVENC / QSV / AMF)**: Spatial/Temporal AQ (`-spatial-aq`, `-temporal-aq`, `-aq-strength 1–15`), `-bf`, and `-rc-lookahead` on NVENC; `-dblk_idc 1`, `-look_ahead_depth`, and `-qsv_params` on Intel QSV; `-vbaq` and `-bf` (`h264_amf`) on AMD AMF.
  - **FSpin `special-min-text`**: Added clean `Auto` / `Off` labeling on minimum sentinel values (`-1`) so explicit `0` (e.g., `0` B-frames or `0` film grain) remains distinct from encoder default.
- **Explicit CPU Confirmation Bar (`FFsake Runner`)**: Staging changes to CPU mode, thread count, or **Physical first** now displays **Apply** / **Cancel** confirmation controls (and **Apply** / **Cancel** / `Escape` inside the **Specific Cores** picker modal) before updating active processes or saving settings; unconfirmed drafts revert cleanly if cancelled or when **Start Encode** begins.

### Fixed
- **Multi-File Queue CPU Affinity Enforcement (`FFsake Runner`)**: Verified `SetProcessAffinityMask` and post-resume `query_process_affinity_cpus` during spawn, added live re-enforcement fallback, and added per-job `[CPU] Job X/Y (PID ...)` verification/logging so custom core masks and thread limits apply consistently to every subsequent file and pass in the queue, not just the first job.
- **Final Queue Item `Done` Status Sync (`FFsake Runner`)**: Fixed worker finalization not bumping `jobs_revision` unconditionally when clearing `current_job_idx`, switched queue UI syncing to update rows in-place (preserving scroll position), and constrained queue `ScrollView` content width so long filenames elide instead of pushing the `Done` status badge off-screen.

## [0.3.1] - 2026-12-13

### Added
- **OS-Enforced CPU Cores / Threads Control (`FFsake Runner`)**: Added optional CPU core/thread budgeting directly at the OS kernel/process level without relying on FFmpeg's `-threads` option:
  - Modes: **Auto (All Cores)**, **Limit Threads** (with SMT-aware **Physical first** ordering via `GetLogicalProcessorInformationEx` on Windows and `/sys/devices/system/cpu/cpu*/topology/thread_siblings_list` on Linux), and **Specific Cores...** 8-column core picker modal with quick presets (**All**, **First Half**, **Physical Cores**, **Even IDs**, **Odd IDs**, **Core 0 Only**).
  - Enforced both at spawn (`CREATE_SUSPENDED` + `SetProcessAffinityMask` + `NtResumeProcess` on Windows; `pre_exec` + `sched_setaffinity` on Linux) and live mid-encode across threads, with persistent `RunnerSettings` and live `[CPU]` console logging.
  - On macOS, `MacCpuGovernor` samples child CPU usage via `proc_pidinfo` (`PROC_PIDTASKINFO`) + `mach_timebase_info` and enforces the thread budget with a nanosecond token-bucket `SIGSTOP`/`SIGCONT` loop synchronized cleanly with manual **Pause / Continue**.

### Fixed
- **Dropdown (`FCombo`) & Popup Menu Callback Execution**: Fixed a Slint `PopupWindow` lifecycle bug where calling `.close()` before invoking callbacks inside `TouchArea.clicked` aborted subsequent callback statements—fixing **Target Resolution** failing to reveal additional resolution/scaling controls when switching from **Source (Original — no scaling)** to presets or **Custom Dimensions...**, as well as ensuring all `FCombo`, **Restore Defaults**, and **Recent Files** popup selections execute reliably.

## [0.3.0] - 2026-12-13

### Added
- **FFsake Runner (`ffsake-runner`)**: Standalone, single-instance detached FFmpeg command runner executable launched via **Run in Runner** in FFsake or independently:
  - Enforces strict single-instance execution across launches (`CreateMutexW` + authenticated localhost TCP IPC on Windows; `flock` + Unix domain socket IPC on Linux), focusing the existing Runner window and safely handing off incoming commands without interrupting an active encode.
  - Parses PowerShell, CMD, Bash, or custom FFmpeg commands/scripts (including 2-pass encodes, isolated temp working directories for relative `-passlogfile`s, custom executable paths, and shell continuations) into a sequential job queue with automatic multi-input `ffprobe` duration calculation (`-ss`/`-t`/`-to` aware).
  - Dual progress bars tracking **Current File** and **Total Queue** completion, speed, fps, elapsed time, and ETA.
  - Full transport controls: **Start Encode**, true OS process **Pause / Continue** (`NtSuspendProcess`/`NtResumeProcess` on Windows, `SIGSTOP`/`SIGCONT` on Unix), **Skip File**, **Cancel**, **Open Output Folder**, and a close-while-encoding confirmation dialog.
  - Large raw console output pane supporting `\r` live status updates, bounded line history, **Auto-scroll**, **Clear Log**, **Copy Log**, and **Save Log...**.
  - Bundled into Windows Inno Setup installer, Windows zip archive, Linux `.deb` package, and Linux `.tar.gz` archive (`install.sh`/`uninstall.sh`).
- **Modal `Escape` Key Support**: Pressing `Escape` dismisses open modal dialogs cleanly across both FFsake and FFsake Runner.
- **VBV & Single-Axis Crop Enhancements**: Partial crop coordinates (`X` without `Y` or `Y` without `X`) now default the omitted axis to `0` (`crop=W:H:X:0` / `0:Y`), and entering a VBV Bufsize without a positive Maxrate displays an informational hint.

### Fixed
- **Live Numeric Spinbox Updates (`FSpin`)**: Fixed delayed parameter updates where clearing a spinbox (e.g., Keyframe GOP/Threads/VBV), typing out-of-range values, or leaving keyboard focus inside a spinbox held edits or reverted external preset/slider updates until another text field was focused.
- **Constructor Edge Cases**: Wired manual `Output Target` edits to `output_text_edited`, cleared stale `ffprobe` state when manually editing the input path, used case-insensitive output collision checks on Windows, and surfaced clipboard/export errors cleanly instead of failing silently.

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
