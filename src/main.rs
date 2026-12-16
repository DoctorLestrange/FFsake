#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use ffsake::command_builder::{
    compute_even_aspect_dimension, find_audio_codec_spec, find_container_spec,
    find_video_codec_spec, legacy_preset_width, preset_pixels, validate_and_build,
    validate_and_build_batch, BatchBuildOptions, MessageLevel, ShellStyle, AUDIO_CODEC_SPECS,
    CONTAINER_SPECS, VIDEO_CODEC_SPECS,
};
use ffsake::ffprobe::{check_binary_version, probe_media_file, FFprobeError};
use ffsake::models::{
    AdvancedConfig, AppSettings, AudioConfig, EncodingConfig, FilterConfig, ProbeResult, Profile,
    TrimMuxConfig, VideoConfig,
};
use ffsake::persistence::{get_builtin_profiles, PersistenceManager};
use slint::{CloseRequestResponse, ModelRc, SharedString, Timer, TimerMode, VecModel};
use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::path::Path;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use slint::winit_030::{winit::event::WindowEvent, EventResult, WinitWindowAccessor};

slint::include_modules!();

const SCALE_PRESET_KEYS: &[&str] = &[
    "source", "2160p", "1440p", "1080p", "720p", "480p", "360p", "custom",
];
const SCALE_POLICY_KEYS: &[&str] = &["always", "downscale_only", "upscale_only"];
const SCALE_ALGO_KEYS: &[&str] = &[
    "lanczos", "bicubic", "spline", "bilinear", "area", "neighbor",
];
const FPS_PRESET_VALUES: &[&str] = &[
    "",
    "23.976",
    "24",
    "25",
    "29.97",
    "30",
    "50",
    "60",
    "15",
    "__custom__",
];
const AUDIO_BITRATE_DEFAULTS: &[i32] = &[64, 96, 128, 160, 192, 256, 320, 384, 448, 512, 640];
const AUDIO_SAMPLERATE_KEYS: &[&str] = &["", "44100", "48000", "96000"];
const AUDIO_CHANNELS_KEYS: &[&str] = &["", "1", "2", "6"];
const DEINTERLACE_KEYS: &[&str] = &["none", "yadif", "bwdif"];
const ROTATE_KEYS: &[&str] = &["none", "90cw", "90ccw", "180"];
const DENOISE_KEYS: &[&str] = &["none", "light", "medium", "strong"];
const SUB_MODE_KEYS: &[&str] = &["copy", "mov_text", "none", "burn"];
const SEEK_MODE_KEYS: &[&str] = &["fast", "accurate"];
const MAP_MODE_KEYS: &[&str] = &["default", "all", "selected"];
const OVERWRITE_KEYS: &[&str] = &["overwrite", "skip", "ask"];
const HWACCEL_KEYS: &[&str] = &[
    "none",
    "auto",
    "cuda",
    "d3d11va",
    "dxva2",
    "qsv",
    "vaapi",
    "videotoolbox",
];
const LOGLEVEL_KEYS: &[&str] = &["info", "warning", "error", "quiet", "verbose", "debug"];
const SHELL_KEYS: &[&str] = &["powershell", "cmd", "bash"];
const VLIB_SAO_KEYS: &[&str] = &["", "on", "limited", "off"];
const VLIB_TOGGLE_KEYS: &[&str] = &["", "on", "off"];

fn to_model(items: impl IntoIterator<Item = impl Into<SharedString>>) -> ModelRc<SharedString> {
    let vec: Vec<SharedString> = items.into_iter().map(Into::into).collect();
    ModelRc::new(VecModel::from(vec))
}

fn find_key_idx(keys: &[&str], target: &str) -> i32 {
    keys.iter()
        .position(|&k| k == target)
        .map(|i| i as i32)
        .unwrap_or(0)
}

fn key_at(keys: &[&'static str], idx: i32) -> &'static str {
    keys.get(idx.max(0) as usize).copied().unwrap_or(keys[0])
}

fn rc_label(rc: &str) -> &'static str {
    match rc {
        "crf" => "Constant Quality (CRF)",
        "cq" => "Constant Quality (CQ / ICQ)",
        "qp" => "Constant Quantizer (QP)",
        "vbr" => "Variable Bitrate (VBR)",
        "cbr" => "Constant Bitrate (CBR)",
        "lossless" => "Lossless",
        _ => "Automatic (codec-managed)",
    }
}

fn prores_profile_label(p: &str) -> &'static str {
    match p {
        "0" => "0 — Proxy",
        "1" => "1 — LT",
        "2" => "2 — Standard",
        "3" => "3 — HQ",
        "4" => "4 — 4444",
        "5" => "5 — 4444 XQ",
        _ => "Auto",
    }
}

fn svt_tune_label(t: &str) -> &'static str {
    match t {
        "" => "Default",
        "0" => "0 — Visual Quality (VQ)",
        "1" => "1 — PSNR",
        _ => "Default",
    }
}

fn path_dedup_key(path: &str) -> String {
    let abs = std::path::absolute(path).unwrap_or_else(|_| Path::new(path).to_path_buf());
    let s = abs.to_string_lossy();
    if cfg!(windows) {
        s.replace('/', "\\").to_ascii_lowercase()
    } else {
        s.into_owned()
    }
}

fn summarize_probe_badge(probe: &ProbeResult) -> String {
    if let Some(pv) = probe.primary_video() {
        if pv.width > 0 && pv.height > 0 {
            return format!("{}x{}", pv.width, pv.height);
        }
        return "Video".to_string();
    }
    if probe.primary_audio().is_some() {
        return "Audio".to_string();
    }
    "Media".to_string()
}

const MEDIA_FILTER_EXTS: &[&str] = &[
    "mp4", "mkv", "mov", "avi", "webm", "ts", "m2ts", "flv", "wmv", "m4v", "mpg", "mpeg", "mp3",
    "flac", "wav", "m4a", "ogg", "opus", "aac",
];

type PendingProbeSlot = Arc<Mutex<VecDeque<(u64, String, Result<ProbeResult, FFprobeError>)>>>;

struct AppController {
    persistence: PersistenceManager,
    settings: AppSettings,
    profiles: Vec<Profile>,
    current_probe: Option<ProbeResult>,
    auto_output: bool,
    last_probed_input: String,
    probe_seq: u64,
    active_cancel: Option<Arc<AtomicBool>>,
    pending_probe: PendingProbeSlot,

    // Batch queue & per-file probe state
    batch_files: Vec<String>,
    active_batch_idx: usize,
    probe_cache: HashMap<String, ProbeResult>,
    probe_errors: HashMap<String, String>,
    probe_queue: VecDeque<String>,
    probing_path: Option<String>,
    pending_drop_files: Vec<String>,
    drop_batch_timer: Timer,

    // Window normal geometry & state
    last_normal_width: i32,
    last_normal_height: i32,
    last_normal_x: Option<i32>,
    last_normal_y: Option<i32>,
    window_maximized: bool,
    pending_initial_maximize: bool,
    initial_max_deadline: Option<std::time::Instant>,
    monitor_bounds_checked: bool,

    // Dynamic combo key lists mirroring current UI dropdowns
    video_rc_keys: Vec<String>,
    video_preset_keys: Vec<String>,
    video_tune_keys: Vec<String>,
    video_profile_keys: Vec<String>,
    video_level_keys: Vec<String>,
    video_pixfmt_keys: Vec<String>,
    vlib_deblock_keys: Vec<String>,
    vlib_aq_keys: Vec<String>,
    audio_bitrates: Vec<i32>,

    scale_driver: String,
    last_locked_driver: String,
    probe_duration_display: String,

    copy_timer: Timer,
    autosave_timer: Timer,
}

impl AppController {
    fn new(persistence: PersistenceManager) -> Self {
        let settings = persistence.load_settings();
        let profiles = persistence.load_all_profiles();
        let last_normal_width = settings.window_width;
        let last_normal_height = settings.window_height;
        let last_normal_x = settings.window_x;
        let last_normal_y = settings.window_y;
        let window_maximized = settings.window_maximized;
        Self {
            persistence,
            settings,
            profiles,
            current_probe: None,
            auto_output: true,
            last_probed_input: String::new(),
            probe_seq: 0,
            active_cancel: None,
            pending_probe: Arc::new(Mutex::new(VecDeque::new())),
            batch_files: Vec::new(),
            active_batch_idx: 0,
            probe_cache: HashMap::new(),
            probe_errors: HashMap::new(),
            probe_queue: VecDeque::new(),
            probing_path: None,
            pending_drop_files: Vec::new(),
            drop_batch_timer: Timer::default(),
            last_normal_width,
            last_normal_height,
            last_normal_x,
            last_normal_y,
            window_maximized,
            pending_initial_maximize: window_maximized,
            initial_max_deadline: None,
            monitor_bounds_checked: false,
            video_rc_keys: vec!["crf".into()],
            video_preset_keys: vec!["medium".into()],
            video_tune_keys: vec!["".into()],
            video_profile_keys: vec!["".into()],
            video_level_keys: vec!["".into()],
            video_pixfmt_keys: vec!["yuv420p".into()],
            vlib_deblock_keys: vec!["".into()],
            vlib_aq_keys: vec!["".into()],
            audio_bitrates: AUDIO_BITRATE_DEFAULTS.to_vec(),
            scale_driver: "height".to_string(),
            last_locked_driver: "height".to_string(),
            probe_duration_display: String::new(),
            copy_timer: Timer::default(),
            autosave_timer: Timer::default(),
        }
    }

    fn is_batch(&self) -> bool {
        self.batch_files.len() >= 2
    }

    fn active_file(&self) -> Option<&str> {
        self.batch_files
            .get(self.active_batch_idx)
            .map(String::as_str)
    }

    fn sync_window_settings(&mut self) {
        self.settings.window_width = self.last_normal_width.max(880);
        self.settings.window_height = self.last_normal_height.max(580);
        self.settings.window_x = self.last_normal_x.filter(|&v| v > -16000 && v < 32000);
        self.settings.window_y = self.last_normal_y.filter(|&v| v > -16000 && v < 32000);
        self.settings.window_maximized = self.window_maximized;
    }

    fn save_settings_synced(&mut self) {
        self.sync_window_settings();
        let _ = self.persistence.save_settings(&self.settings);
    }

    fn source_dimensions(&self) -> (i32, i32) {
        if let Some(pv) = self.current_probe.as_ref().and_then(|p| p.primary_video()) {
            if pv.width > 0 && pv.height > 0 {
                return (pv.width, pv.height);
            }
        }
        (1920, 1080)
    }

    fn current_profile(&self, idx: i32) -> Option<&Profile> {
        self.profiles.get(idx.max(0) as usize)
    }

    fn populate_static_models(&self, ui: &MainWindow) {
        let st = ui.global::<AppState>();

        st.set_container_labels(to_model(CONTAINER_SPECS.iter().map(|c| c.label)));
        st.set_video_codec_labels(to_model(VIDEO_CODEC_SPECS.iter().map(|v| v.label)));
        st.set_audio_codec_labels(to_model(AUDIO_CODEC_SPECS.iter().map(|a| a.label)));
        st.set_audio_bitrate_labels(to_model(
            self.audio_bitrates.iter().map(|b| format!("{b} kb/s")),
        ));
    }

    fn populate_profile_combo(&self, ui: &MainWindow, select_name: Option<&str>) {
        let st = ui.global::<AppState>();

        let labels: Vec<String> = self
            .profiles
            .iter()
            .map(|p| {
                if p.builtin {
                    p.name.clone()
                } else {
                    format!("{} (Custom)", p.name)
                }
            })
            .collect();
        st.set_profile_names(to_model(labels));
        let idx = select_name
            .and_then(|name| self.profiles.iter().position(|p| p.name == name))
            .unwrap_or(0);
        st.set_selected_profile_idx(idx as i32);
        let can_del = self.profiles.get(idx).map(|p| !p.builtin).unwrap_or(false);
        st.set_can_delete_profile(can_del);
    }

    fn apply_settings_to_ui(&self, ui: &MainWindow) {
        let theme = ui.global::<Theme>();
        theme.set_dark(self.settings.theme != "light");

        let st = ui.global::<AppState>();

        st.set_shell_idx(find_key_idx(SHELL_KEYS, &self.settings.shell_style));
        st.set_multiline_command(self.settings.multiline_command);
        st.set_break_command(self.settings.break_command);
        st.set_recent_files(to_model(self.settings.recent_files.iter().cloned()));
        st.set_batch_output_suffix(self.settings.default_output_suffix.clone().into());
    }

    fn refresh_video_codec_controls(&mut self, ui: &MainWindow, codec_key: &str, preserve: bool) {
        let st = ui.global::<AppState>();

        let spec = find_video_codec_spec(codec_key);

        let prev_rc = if preserve {
            self.video_rc_keys
                .get(st.get_video_rc_idx().max(0) as usize)
                .cloned()
                .unwrap_or_default()
        } else {
            String::new()
        };
        let prev_preset = if preserve {
            self.video_preset_keys
                .get(st.get_video_preset_idx().max(0) as usize)
                .cloned()
                .unwrap_or_default()
        } else {
            String::new()
        };
        let prev_tune = if preserve {
            self.video_tune_keys
                .get(st.get_video_tune_idx().max(0) as usize)
                .cloned()
                .unwrap_or_default()
        } else {
            String::new()
        };
        let prev_prof = if preserve {
            self.video_profile_keys
                .get(st.get_video_profile_idx().max(0) as usize)
                .cloned()
                .unwrap_or_default()
        } else {
            String::new()
        };
        let prev_lvl = if preserve {
            self.video_level_keys
                .get(st.get_video_level_idx().max(0) as usize)
                .cloned()
                .unwrap_or_default()
        } else {
            String::new()
        };
        let prev_pix = if preserve {
            self.video_pixfmt_keys
                .get(st.get_video_pixfmt_idx().max(0) as usize)
                .cloned()
                .unwrap_or_default()
        } else {
            String::new()
        };

        // Rate controls
        if spec.rate_controls.is_empty() {
            self.video_rc_keys = vec!["auto".into()];
            st.set_video_rc_labels(to_model(["Automatic (codec-managed)"]));
            st.set_video_rc_idx(0);
            st.set_video_rc_enabled(false);
        } else {
            self.video_rc_keys = spec
                .rate_controls
                .iter()
                .map(|s| (*s).to_string())
                .collect();
            st.set_video_rc_labels(to_model(spec.rate_controls.iter().map(|s| rc_label(s))));
            let idx = self
                .video_rc_keys
                .iter()
                .position(|k| k == &prev_rc)
                .unwrap_or(0);
            st.set_video_rc_idx(idx as i32);
            st.set_video_rc_enabled(true);
        }

        // CRF bounds
        let (cmin, cmax, cdef) = spec.crf_range;
        if cmax > cmin {
            st.set_video_crf_min(cmin);
            st.set_video_crf_max(cmax);
            if !preserve {
                st.set_video_crf(cdef);
            }
        }

        // Presets
        if spec.presets.is_empty() {
            self.video_preset_keys = vec![String::new()];
            st.set_video_preset_labels(to_model(["N/A"]));
            st.set_video_preset_idx(0);
            st.set_video_preset_enabled(false);
        } else {
            self.video_preset_keys = spec.presets.iter().map(|s| (*s).to_string()).collect();
            st.set_video_preset_labels(to_model(spec.presets.iter().copied()));
            let target = if preserve
                && !prev_preset.is_empty()
                && self.video_preset_keys.contains(&prev_preset)
            {
                prev_preset
            } else {
                spec.default_preset.to_string()
            };
            let idx = self
                .video_preset_keys
                .iter()
                .position(|k| k == &target)
                .unwrap_or(0);
            st.set_video_preset_idx(idx as i32);
            st.set_video_preset_enabled(true);
        }

        // Tunes
        if spec.tunes.is_empty() {
            self.video_tune_keys = vec![String::new()];
            st.set_video_tune_labels(to_model(["N/A"]));
            st.set_video_tune_idx(0);
            st.set_video_tune_enabled(false);
        } else {
            self.video_tune_keys = spec.tunes.iter().map(|s| (*s).to_string()).collect();
            let labels: Vec<&str> = spec
                .tunes
                .iter()
                .map(|&t| {
                    if codec_key == "libsvtav1" {
                        svt_tune_label(t)
                    } else if t.is_empty() {
                        "None / Auto"
                    } else {
                        t
                    }
                })
                .collect();
            st.set_video_tune_labels(to_model(labels));
            let idx = self
                .video_tune_keys
                .iter()
                .position(|k| k == &prev_tune)
                .unwrap_or(0);
            st.set_video_tune_idx(idx as i32);
            st.set_video_tune_enabled(true);
        }

        // Profiles
        if spec.profiles.is_empty() {
            self.video_profile_keys = vec![String::new()];
            st.set_video_profile_labels(to_model(["N/A"]));
            st.set_video_profile_idx(0);
            st.set_video_profile_enabled(false);
        } else {
            self.video_profile_keys = spec.profiles.iter().map(|s| (*s).to_string()).collect();
            let labels: Vec<&str> = spec
                .profiles
                .iter()
                .map(|&p| {
                    if codec_key == "prores_ks" {
                        prores_profile_label(p)
                    } else if p.is_empty() {
                        "Auto"
                    } else {
                        p
                    }
                })
                .collect();
            st.set_video_profile_labels(to_model(labels));
            let idx = if preserve {
                self.video_profile_keys
                    .iter()
                    .position(|k| k == &prev_prof)
                    .unwrap_or(0)
            } else if codec_key == "prores_ks" {
                self.video_profile_keys
                    .iter()
                    .position(|k| k == "3")
                    .unwrap_or(0)
            } else {
                0
            };
            st.set_video_profile_idx(idx as i32);
            st.set_video_profile_enabled(true);
        }

        // Levels
        if spec.levels.is_empty() {
            self.video_level_keys = vec![String::new()];
            st.set_video_level_labels(to_model(["N/A"]));
            st.set_video_level_idx(0);
            st.set_video_level_enabled(false);
        } else {
            self.video_level_keys = spec.levels.iter().map(|s| (*s).to_string()).collect();
            st.set_video_level_labels(to_model(spec.levels.iter().map(|&l| {
                if l.is_empty() {
                    "Auto"
                } else {
                    l
                }
            })));
            let idx = self
                .video_level_keys
                .iter()
                .position(|k| k == &prev_lvl)
                .unwrap_or(0);
            st.set_video_level_idx(idx as i32);
            st.set_video_level_enabled(true);
        }

        // Pixel formats
        if spec.pix_fmts.is_empty() {
            self.video_pixfmt_keys = vec![String::new()];
            st.set_video_pixfmt_labels(to_model(["Auto"]));
            st.set_video_pixfmt_idx(0);
            st.set_video_pixfmt_enabled(false);
        } else {
            self.video_pixfmt_keys = spec.pix_fmts.iter().map(|s| (*s).to_string()).collect();
            st.set_video_pixfmt_labels(to_model(spec.pix_fmts.iter().map(|&px| {
                if px.is_empty() {
                    "Auto / Source"
                } else {
                    px
                }
            })));
            let idx = if preserve {
                self.video_pixfmt_keys
                    .iter()
                    .position(|k| k == &prev_pix)
                    .unwrap_or(0)
            } else {
                self.video_pixfmt_keys
                    .iter()
                    .position(|k| k == "yuv420p")
                    .unwrap_or(0)
            };
            st.set_video_pixfmt_idx(idx as i32);
            st.set_video_pixfmt_enabled(true);
        }

        st.set_video_show_hvc1(matches!(codec_key, "libx265" | "hevc_nvenc"));
        st.set_video_twopass_enabled(spec.supports_2pass);
        if !spec.supports_2pass {
            st.set_video_twopass(false);
        }

        self.refresh_video_library_controls(ui, codec_key, preserve);
        self.update_video_rc_visibility(ui);
    }

    fn refresh_video_library_controls(&mut self, ui: &MainWindow, codec_key: &str, preserve: bool) {
        let st = ui.global::<AppState>();

        if !preserve {
            st.set_vlib_sao_idx(0);
            st.set_vlib_deblock_idx(0);
            st.set_vlib_deblock_alpha(0);
            st.set_vlib_deblock_beta(0);
            st.set_vlib_cdef_idx(0);
            st.set_vlib_restoration_idx(0);
            st.set_vlib_aq_idx(0);
            st.set_vlib_aq_strength(String::new().into());
            st.set_vlib_psy_rd(String::new().into());
            st.set_vlib_psy_rdoq(String::new().into());
            st.set_vlib_bframes(-1);
            st.set_vlib_refs(0);
            st.set_vlib_lookahead(-1);
            st.set_vlib_film_grain(-1);
            st.set_vlib_codec_params(String::new().into());
        }

        let prev_deblock = self
            .vlib_deblock_keys
            .get(st.get_vlib_deblock_idx().max(0) as usize)
            .cloned()
            .unwrap_or_default();
        let prev_aq = self
            .vlib_aq_keys
            .get(st.get_vlib_aq_idx().max(0) as usize)
            .cloned()
            .unwrap_or_default();

        match codec_key {
            "libx265" => {
                st.set_vlib_show_section(true);
                st.set_vlib_show_sao(true);
                st.set_vlib_show_deblock(true);
                self.vlib_deblock_keys = vec!["".into(), "off".into(), "custom".into()];
                st.set_vlib_deblock_labels(to_model([
                    "Auto (Encoder Default)",
                    "Disabled (no-deblock=1)",
                    "Custom Offset (Alpha, Beta)",
                ]));
                st.set_vlib_show_av1_filters(false);
                st.set_vlib_show_aq(true);
                self.vlib_aq_keys = vec![
                    "".into(),
                    "0".into(),
                    "1".into(),
                    "2".into(),
                    "3".into(),
                    "4".into(),
                ];
                st.set_vlib_aq_labels(to_model([
                    "Auto (Encoder Default)",
                    "0 — Disabled",
                    "1 — Uniform Variance",
                    "2 — Auto-Variance (Default)",
                    "3 — Auto-Variance + Dark Bias",
                    "4 — Auto-Variance + Edge Bias",
                ]));
                st.set_vlib_show_aq_strength(true);
                st.set_vlib_aq_strength_placeholder("Auto (e.g. 1.0)".into());
                st.set_vlib_show_psy(true);
                st.set_vlib_show_psy_rdoq(true);
                st.set_vlib_psy_rd_placeholder("Auto (e.g. 2.0)".into());
                st.set_vlib_show_bframes(true);
                st.set_vlib_bframes_max(16);
                st.set_vlib_show_refs(true);
                st.set_vlib_refs_max(8);
                st.set_vlib_show_lookahead(true);
                st.set_vlib_lookahead_max(250);
                st.set_vlib_show_grain(false);
                st.set_vlib_show_params(true);
                st.set_vlib_params_label("-x265-params:".into());
                st.set_vlib_params_placeholder(
                    "key=value:key=value (e.g. strong-intra-smoothing=0:cutree=1)".into(),
                );
                st.set_vlib_hint_text(
                    "x265 combines SAO, deblock (comma-separated inside -x265-params), AQ, psy, B-frames, refs, lookahead, and custom pairs cleanly.".into(),
                );
            }
            "libx264" => {
                st.set_vlib_show_section(true);
                st.set_vlib_show_sao(false);
                st.set_vlib_show_deblock(true);
                self.vlib_deblock_keys = vec!["".into(), "off".into(), "custom".into()];
                st.set_vlib_deblock_labels(to_model([
                    "Auto (Encoder Default)",
                    "Disabled (no-deblock=1)",
                    "Custom Offset (Alpha : Beta)",
                ]));
                st.set_vlib_show_av1_filters(false);
                st.set_vlib_show_aq(true);
                self.vlib_aq_keys = vec!["".into(), "0".into(), "1".into(), "2".into(), "3".into()];
                st.set_vlib_aq_labels(to_model([
                    "Auto (Encoder Default)",
                    "0 — Disabled",
                    "1 — Variance AQ (Default)",
                    "2 — Auto-Variance AQ",
                    "3 — Auto-Variance + Dark Bias",
                ]));
                st.set_vlib_show_aq_strength(true);
                st.set_vlib_aq_strength_placeholder("Auto (e.g. 1.0)".into());
                st.set_vlib_show_psy(true);
                st.set_vlib_show_psy_rdoq(false);
                st.set_vlib_psy_rd_placeholder("Auto (e.g. 1.0:0.15)".into());
                st.set_vlib_show_bframes(true);
                st.set_vlib_bframes_max(16);
                st.set_vlib_show_refs(true);
                st.set_vlib_refs_max(16);
                st.set_vlib_show_lookahead(true);
                st.set_vlib_lookahead_max(250);
                st.set_vlib_show_grain(false);
                st.set_vlib_show_params(true);
                st.set_vlib_params_label("-x264-params:".into());
                st.set_vlib_params_placeholder(
                    "key=value:key=value (e.g. mbtree=1:scenecut=40)".into(),
                );
                st.set_vlib_hint_text(
                    "Psy-RD accepts <rd> or <rd>:<trellis> (e.g. 1.0:0.15). Custom offsets emit -deblock alpha:beta.".into(),
                );
            }
            "libsvtav1" => {
                st.set_vlib_show_section(true);
                st.set_vlib_show_sao(false);
                st.set_vlib_show_deblock(true);
                self.vlib_deblock_keys = vec!["".into(), "on".into(), "off".into()];
                st.set_vlib_deblock_labels(to_model([
                    "Auto (Encoder Default)",
                    "Enabled (enable-dlf=1)",
                    "Disabled (enable-dlf=0)",
                ]));
                st.set_vlib_show_av1_filters(true);
                st.set_vlib_show_aq(true);
                self.vlib_aq_keys = vec!["".into(), "0".into(), "1".into(), "2".into()];
                st.set_vlib_aq_labels(to_model([
                    "Auto (Encoder Default)",
                    "0 — Disabled",
                    "1 — Variance Boost",
                    "2 — DeltaQ Pred (Default)",
                ]));
                st.set_vlib_show_aq_strength(false);
                st.set_vlib_show_psy(false);
                st.set_vlib_show_psy_rdoq(false);
                st.set_vlib_show_bframes(false);
                st.set_vlib_bframes_max(16);
                st.set_vlib_show_refs(false);
                st.set_vlib_show_lookahead(true);
                st.set_vlib_lookahead_max(120);
                st.set_vlib_show_grain(true);
                st.set_vlib_show_params(true);
                st.set_vlib_params_label("-svtav1-params:".into());
                st.set_vlib_params_placeholder(
                    "key=value:key=value (e.g. enable-overlays=1:variance-boost-strength=2)".into(),
                );
                st.set_vlib_hint_text(
                    "SVT-AV1 merges Tune, DLF, CDEF, Loop Restoration, AQ, lookahead (0-120), film grain (0-50), and custom params into -svtav1-params.".into(),
                );
            }
            "libaom-av1" => {
                st.set_vlib_show_section(true);
                st.set_vlib_show_sao(false);
                st.set_vlib_show_deblock(false);
                self.vlib_deblock_keys = vec!["".into()];
                st.set_vlib_deblock_labels(to_model(["Auto (Encoder Default)"]));
                st.set_vlib_show_av1_filters(true);
                st.set_vlib_show_aq(true);
                self.vlib_aq_keys = vec!["".into(), "0".into(), "1".into(), "2".into(), "3".into()];
                st.set_vlib_aq_labels(to_model([
                    "Auto (Encoder Default)",
                    "0 — Disabled",
                    "1 — Variance",
                    "2 — Complexity",
                    "3 — Cyclic Refresh",
                ]));
                st.set_vlib_show_aq_strength(false);
                st.set_vlib_show_psy(false);
                st.set_vlib_show_psy_rdoq(false);
                st.set_vlib_show_bframes(false);
                st.set_vlib_bframes_max(16);
                st.set_vlib_show_refs(false);
                st.set_vlib_show_lookahead(true);
                st.set_vlib_lookahead_max(48);
                st.set_vlib_show_grain(false);
                st.set_vlib_show_params(true);
                st.set_vlib_params_label("-aom-params:".into());
                st.set_vlib_params_placeholder(
                    "key=value:key=value (e.g. enable-qm=1:qm-min=0)".into(),
                );
                st.set_vlib_hint_text(
                    "libaom-av1 emits -enable-cdef, -enable-restoration, -aq-mode, -lag-in-frames (0-48), and -aom-params.".into(),
                );
            }
            "libvpx-vp9" => {
                st.set_vlib_show_section(true);
                st.set_vlib_show_sao(false);
                st.set_vlib_show_deblock(false);
                self.vlib_deblock_keys = vec!["".into()];
                st.set_vlib_deblock_labels(to_model(["Auto (Encoder Default)"]));
                st.set_vlib_show_av1_filters(false);
                st.set_vlib_show_aq(true);
                self.vlib_aq_keys = vec![
                    "".into(),
                    "0".into(),
                    "1".into(),
                    "2".into(),
                    "3".into(),
                    "4".into(),
                ];
                st.set_vlib_aq_labels(to_model([
                    "Auto (Encoder Default)",
                    "0 — Disabled",
                    "1 — Variance",
                    "2 — Complexity",
                    "3 — Cyclic Refresh",
                    "4 — Equator360",
                ]));
                st.set_vlib_show_aq_strength(false);
                st.set_vlib_show_psy(false);
                st.set_vlib_show_psy_rdoq(false);
                st.set_vlib_show_bframes(false);
                st.set_vlib_bframes_max(16);
                st.set_vlib_show_refs(false);
                st.set_vlib_show_lookahead(true);
                st.set_vlib_lookahead_max(25);
                st.set_vlib_show_grain(false);
                st.set_vlib_show_params(false);
                st.set_vlib_hint_text(
                    "VP9 supports -aq-mode (0-4) and -lag-in-frames (0-25).".into(),
                );
            }
            "h264_nvenc" | "hevc_nvenc" | "av1_nvenc" => {
                st.set_vlib_show_section(true);
                st.set_vlib_show_sao(false);
                st.set_vlib_show_deblock(false);
                self.vlib_deblock_keys = vec!["".into()];
                st.set_vlib_deblock_labels(to_model(["Auto (Encoder Default)"]));
                st.set_vlib_show_av1_filters(false);
                st.set_vlib_show_aq(true);
                self.vlib_aq_keys = vec![
                    "".into(),
                    "spatial".into(),
                    "temporal".into(),
                    "both".into(),
                ];
                st.set_vlib_aq_labels(to_model([
                    "Auto (Disabled)",
                    "Spatial AQ (-spatial-aq 1)",
                    "Temporal AQ (-temporal-aq 1)",
                    "Both Spatial + Temporal AQ",
                ]));
                st.set_vlib_show_aq_strength(true);
                st.set_vlib_aq_strength_placeholder("Auto (1-15)".into());
                st.set_vlib_show_psy(false);
                st.set_vlib_show_psy_rdoq(false);
                st.set_vlib_show_bframes(true);
                st.set_vlib_bframes_max(16);
                st.set_vlib_show_refs(false);
                st.set_vlib_show_lookahead(true);
                st.set_vlib_lookahead_max(250);
                st.set_vlib_show_grain(false);
                st.set_vlib_show_params(false);
                st.set_vlib_hint_text(
                    "NVENC supports Spatial/Temporal AQ (-aq-strength 1-15 with Spatial AQ), -bf, and -rc-lookahead.".into(),
                );
            }
            "h264_qsv" | "hevc_qsv" => {
                st.set_vlib_show_section(true);
                st.set_vlib_show_sao(false);
                st.set_vlib_show_deblock(true);
                self.vlib_deblock_keys = vec!["".into(), "off".into()];
                st.set_vlib_deblock_labels(to_model(["Auto (Enabled)", "Disabled (-dblk_idc 1)"]));
                st.set_vlib_show_av1_filters(false);
                st.set_vlib_show_aq(false);
                self.vlib_aq_keys = vec!["".into()];
                st.set_vlib_aq_labels(to_model(["Auto"]));
                st.set_vlib_show_aq_strength(false);
                st.set_vlib_show_psy(false);
                st.set_vlib_show_psy_rdoq(false);
                st.set_vlib_show_bframes(false);
                st.set_vlib_bframes_max(16);
                st.set_vlib_show_refs(false);
                st.set_vlib_show_lookahead(true);
                st.set_vlib_lookahead_max(100);
                st.set_vlib_show_grain(false);
                st.set_vlib_show_params(true);
                st.set_vlib_params_label("-qsv_params:".into());
                st.set_vlib_params_placeholder("key=value:key=value".into());
                st.set_vlib_hint_text(
                    "Intel QSV supports -dblk_idc 1 (disable deblocking), -look_ahead_depth (0-100), and -qsv_params.".into(),
                );
            }
            "h264_amf" | "hevc_amf" => {
                st.set_vlib_show_section(true);
                st.set_vlib_show_sao(false);
                st.set_vlib_show_deblock(false);
                self.vlib_deblock_keys = vec!["".into()];
                st.set_vlib_deblock_labels(to_model(["Auto (Encoder Default)"]));
                st.set_vlib_show_av1_filters(false);
                st.set_vlib_show_aq(true);
                self.vlib_aq_keys = vec!["".into(), "vbaq".into(), "off".into()];
                st.set_vlib_aq_labels(to_model([
                    "Auto (Encoder Default)",
                    "VBAQ Enabled (-vbaq 1)",
                    "VBAQ Disabled (-vbaq 0)",
                ]));
                st.set_vlib_show_aq_strength(false);
                st.set_vlib_show_psy(false);
                st.set_vlib_show_psy_rdoq(false);
                st.set_vlib_show_bframes(codec_key == "h264_amf");
                st.set_vlib_bframes_max(3);
                st.set_vlib_show_refs(false);
                st.set_vlib_show_lookahead(false);
                st.set_vlib_lookahead_max(250);
                st.set_vlib_show_grain(false);
                st.set_vlib_show_params(false);
                st.set_vlib_hint_text(
                    if codec_key == "h264_amf" {
                        "AMD AMF H.264 supports -vbaq and -bf (0-3)."
                    } else {
                        "AMD AMF HEVC supports -vbaq (Variance Based Adaptive Quantization)."
                    }
                    .into(),
                );
            }
            _ => {
                st.set_vlib_show_section(false);
                st.set_vlib_show_sao(false);
                st.set_vlib_show_deblock(false);
                self.vlib_deblock_keys = vec!["".into()];
                st.set_vlib_deblock_labels(to_model(["Auto"]));
                st.set_vlib_show_av1_filters(false);
                st.set_vlib_show_aq(false);
                self.vlib_aq_keys = vec!["".into()];
                st.set_vlib_aq_labels(to_model(["Auto"]));
                st.set_vlib_show_aq_strength(false);
                st.set_vlib_show_psy(false);
                st.set_vlib_show_psy_rdoq(false);
                st.set_vlib_show_bframes(false);
                st.set_vlib_show_refs(false);
                st.set_vlib_show_lookahead(false);
                st.set_vlib_show_grain(false);
                st.set_vlib_show_params(false);
                st.set_vlib_hint_text(String::new().into());
            }
        }

        if preserve {
            let db_idx = self
                .vlib_deblock_keys
                .iter()
                .position(|k| k == &prev_deblock)
                .unwrap_or(0);
            st.set_vlib_deblock_idx(db_idx as i32);
            let aq_idx = self
                .vlib_aq_keys
                .iter()
                .position(|k| k == &prev_aq)
                .unwrap_or(0);
            st.set_vlib_aq_idx(aq_idx as i32);
        }

        let db_key = self
            .vlib_deblock_keys
            .get(st.get_vlib_deblock_idx().max(0) as usize)
            .map(String::as_str)
            .unwrap_or("");
        st.set_vlib_show_deblock_offsets(db_key == "custom");

        let bf_max = st.get_vlib_bframes_max();
        if st.get_vlib_bframes() > bf_max {
            st.set_vlib_bframes(bf_max);
        }
        let ref_max = st.get_vlib_refs_max();
        if st.get_vlib_refs() > ref_max {
            st.set_vlib_refs(ref_max);
        }
        let la_max = st.get_vlib_lookahead_max();
        if st.get_vlib_lookahead() > la_max {
            st.set_vlib_lookahead(la_max);
        }
    }

    fn update_video_rc_visibility(&self, ui: &MainWindow) {
        let st = ui.global::<AppState>();

        let rc = self
            .video_rc_keys
            .get(st.get_video_rc_idx().max(0) as usize)
            .map(String::as_str)
            .unwrap_or("crf");
        let is_crf_like = matches!(rc, "crf" | "cq" | "qp");
        let is_bitrate = matches!(rc, "vbr" | "cbr");
        st.set_video_show_crf(is_crf_like);
        st.set_video_crf_label(format!("Quality ({}):", rc.to_ascii_uppercase()).into());
        st.set_video_show_bitrate(is_bitrate);
        st.set_video_show_vbv(matches!(rc, "crf" | "cq" | "vbr"));
        st.set_video_show_twopass(is_bitrate);
    }

    fn refresh_audio_codec_controls(
        &mut self,
        ui: &MainWindow,
        codec_key: &str,
        apply_default_br: bool,
    ) {
        let st = ui.global::<AppState>();

        let spec = find_audio_codec_spec(codec_key);
        let is_lossless = matches!(codec_key, "flac" | "pcm_s16le" | "alac");

        st.set_audio_show_rc(!is_lossless);
        st.set_audio_rc_enabled(spec.supports_vbr && !is_lossless);
        if !spec.supports_vbr {
            st.set_audio_rc_idx(0); // cbr
        }
        let (vmin, vmax) = spec.vbr_range;
        if vmax > vmin {
            st.set_audio_vbr_min(vmin);
            st.set_audio_vbr_max(vmax);
        }
        if apply_default_br && spec.default_bitrate > 0 {
            if let Some(pos) = self
                .audio_bitrates
                .iter()
                .position(|&b| b == spec.default_bitrate)
            {
                st.set_audio_bitrate_idx(pos as i32);
            }
        }
        self.update_audio_rc_visibility(ui);
    }

    fn update_audio_rc_visibility(&self, ui: &MainWindow) {
        let st = ui.global::<AppState>();

        let codec_key = AUDIO_CODEC_SPECS
            .get(st.get_audio_codec_idx().max(0) as usize)
            .map(|a| a.key)
            .unwrap_or("aac");
        let is_lossless = matches!(codec_key, "flac" | "pcm_s16le" | "alac");
        let is_vbr = st.get_audio_rc_idx() == 1;
        st.set_audio_show_bitrate(!is_lossless && !is_vbr);
        st.set_audio_show_vbr(!is_lossless && is_vbr);
    }

    fn apply_scale_preset_dimensions(&mut self, ui: &MainWindow, preset_key: &str) {
        let st = ui.global::<AppState>();

        let target_px = preset_pixels(preset_key).unwrap_or(1080);
        let (src_w, src_h) = self.source_dimensions();
        st.set_scale_lock_ar(true);
        if src_h > src_w {
            self.scale_driver = "width".to_string();
            self.last_locked_driver = "width".to_string();
            st.set_scale_w(target_px);
            st.set_scale_h(compute_even_aspect_dimension(
                target_px, src_w, src_h, "width",
            ));
        } else {
            self.scale_driver = "height".to_string();
            self.last_locked_driver = "height".to_string();
            st.set_scale_h(target_px);
            st.set_scale_w(compute_even_aspect_dimension(
                target_px, src_w, src_h, "height",
            ));
        }
    }

    fn update_scale_summary(&self, ui: &MainWindow) {
        let st = ui.global::<AppState>();

        let preset_key = key_at(SCALE_PRESET_KEYS, st.get_scale_preset_idx());
        if preset_key == "source" {
            return;
        }
        let w = st.get_scale_w();
        let h = st.get_scale_h();
        let policy = key_at(SCALE_POLICY_KEYS, st.get_scale_policy_idx());

        let (badge, cmd_note) = match self.scale_driver.as_str() {
            "width" => (
                format!("FFmpeg: {w}:-2"),
                format!("Command specifies width {w} and lets FFmpeg compute height (-2)."),
            ),
            "height" => (
                format!("FFmpeg: -2:{h}"),
                format!("Command specifies height {h} and lets FFmpeg compute width (-2)."),
            ),
            _ => (
                format!("FFmpeg: {w}:{h}"),
                format!("Command forces exact {w}x{h} dimensions (aspect ratio unlocked)."),
            ),
        };
        st.set_scale_driver_badge(badge.into());

        let size_note = if let Some(pv) =
            self.current_probe.as_ref().and_then(|p| p.primary_video())
        {
            if pv.width > 0 && pv.height > 0 {
                let (src_w, src_h) = (pv.width, pv.height);
                let direction = if w < src_w || h < src_h {
                    "Downscale"
                } else if w > src_w || h > src_h {
                    "Upscale"
                } else {
                    "Same Size"
                };
                if policy == "downscale_only" && direction == "Upscale" {
                    format!("Source {src_w}x{src_h} is smaller than {w}x{h} — Downscale Only keeps original size.")
                } else if policy == "upscale_only" && direction == "Downscale" {
                    format!("Source {src_w}x{src_h} is larger than {w}x{h} — Upscale Only keeps original size.")
                } else {
                    let pct = ((w as f64 / src_w as f64) * 100.0).round() as i32;
                    format!("{direction}: {src_w}x{src_h} -> {w}x{h} ({pct}%)")
                }
            } else {
                format!("Preview {w}x{h} @ 16:9 (add a file to compute exact aspect ratio)")
            }
        } else {
            format!("Preview {w}x{h} @ 16:9 (add a file to compute exact aspect ratio)")
        };

        st.set_scale_summary(format!("{size_note} · {cmd_note}").into());
    }

    fn suggest_output_path(&self, ui: &MainWindow, force_ext_update: bool) {
        let st = ui.global::<AppState>();

        let inp = st.get_input_path().to_string();
        let inp_trim = inp.trim();
        let container_key = CONTAINER_SPECS
            .get(st.get_container_idx().max(0) as usize)
            .map(|c| c.key)
            .unwrap_or("mp4");
        let ext = find_container_spec(container_key).ext;
        st.set_batch_output_ext(ext.into());
        let current_out = st.get_output_path().to_string();

        if inp_trim.is_empty() {
            if current_out.trim().is_empty() || force_ext_update {
                st.set_output_path(format!("output{ext}").into());
            }
            return;
        }

        let p = Path::new(inp_trim);
        if self.auto_output || current_out.trim().is_empty() {
            let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or("output");
            let suffix = &self.settings.default_output_suffix;
            let mut candidate = p.with_file_name(format!("{stem}{suffix}{ext}"));
            let same_path = if cfg!(windows) {
                candidate
                    .to_string_lossy()
                    .eq_ignore_ascii_case(&p.to_string_lossy())
            } else {
                candidate == p
            };
            if same_path {
                candidate = p.with_file_name(format!("{stem}_out{ext}"));
            }
            st.set_output_path(candidate.to_string_lossy().into_owned().into());
        } else if force_ext_update {
            let cur = Path::new(current_out.trim());
            if cur.file_name().is_some() {
                let updated = cur.with_extension(ext.trim_start_matches('.'));
                st.set_output_path(updated.to_string_lossy().into_owned().into());
            }
        }
    }

    fn set_input_display(ui: &MainWindow, path: &str) {
        let st = ui.global::<AppState>();

        let trimmed = path.trim();
        if trimmed.is_empty() {
            st.set_input_file_name("Drop video or audio files here".into());
            st.set_input_file_dir("or click to browse single or batch files".into());
        } else {
            let p = Path::new(trimmed);
            let name = p.file_name().and_then(|n| n.to_str()).unwrap_or(trimmed);
            let parent = p.parent().and_then(|d| d.to_str()).unwrap_or("");
            st.set_input_file_name(name.into());
            st.set_input_file_dir(parent.into());
        }
    }

    fn sync_batch_ui(&self, ui: &MainWindow) {
        let st = ui.global::<AppState>();
        let is_batch = self.is_batch();
        st.set_is_batch_mode(is_batch);
        st.set_active_batch_idx(self.active_batch_idx as i32);

        let container_key = CONTAINER_SPECS
            .get(st.get_container_idx().max(0) as usize)
            .map(|c| c.key)
            .unwrap_or("mp4");
        st.set_batch_output_ext(find_container_spec(container_key).ext.into());

        let rows: Vec<BatchFileItem> = self
            .batch_files
            .iter()
            .map(|p| {
                let name = Path::new(p)
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or(p)
                    .to_string();
                let (meta, has_error) = if let Some(probe) = self.probe_cache.get(p) {
                    (summarize_probe_badge(probe), false)
                } else if self.probe_errors.contains_key(p) {
                    ("err".to_string(), true)
                } else if self.probing_path.as_deref() == Some(p.as_str()) {
                    ("...".to_string(), false)
                } else {
                    (String::new(), false)
                };
                BatchFileItem {
                    name: name.into(),
                    meta: meta.into(),
                    has_error,
                }
            })
            .collect();
        st.set_batch_files(ModelRc::new(VecModel::from(rows)));

        if is_batch {
            let count = self.batch_files.len();
            let active_name = self
                .active_file()
                .and_then(|p| Path::new(p).file_name().and_then(|n| n.to_str()))
                .unwrap_or("");
            st.set_input_file_name(format!("{count} files queued for batch").into());
            st.set_input_file_dir(format!("Inspecting: {active_name}").into());
        } else if let Some(single) = self.batch_files.first() {
            Self::set_input_display(ui, single);
        } else {
            Self::set_input_display(ui, &st.get_input_path());
        }
    }

    fn load_encoding_config(
        &mut self,
        ui: &MainWindow,
        config: &EncodingConfig,
        preserve_paths: bool,
    ) {
        let st = ui.global::<AppState>();

        if !preserve_paths {
            st.set_input_path(config.input_path.clone().into());
            Self::set_input_display(ui, &config.input_path);
            st.set_output_path(config.output_path.clone().into());
        }

        let c_idx = CONTAINER_SPECS
            .iter()
            .position(|c| c.key == config.container)
            .unwrap_or(0);
        st.set_container_idx(c_idx as i32);
        st.set_batch_output_ext(find_container_spec(&config.container).ext.into());
        self.suggest_output_path(ui, true);

        // Video
        let v = &config.video;
        st.set_video_mode_idx(match v.mode.as_str() {
            "copy" => 1,
            "none" => 2,
            _ => 0,
        });
        let vc_idx = VIDEO_CODEC_SPECS
            .iter()
            .position(|c| c.key == v.codec)
            .unwrap_or(0);
        st.set_video_codec_idx(vc_idx as i32);
        self.refresh_video_codec_controls(ui, &v.codec, false);

        if let Some(rc_pos) = self.video_rc_keys.iter().position(|k| k == &v.rate_control) {
            st.set_video_rc_idx(rc_pos as i32);
        }
        self.update_video_rc_visibility(ui);

        st.set_video_crf(v.crf.clamp(st.get_video_crf_min(), st.get_video_crf_max()));
        st.set_video_bitrate_kbps(v.bitrate_kbps.max(100));
        st.set_video_maxrate_kbps(v.maxrate_kbps.max(0));
        st.set_video_bufsize_kbps(v.bufsize_kbps.max(0));
        st.set_video_twopass(v.two_pass);

        if let Some(p) = self.video_preset_keys.iter().position(|k| k == &v.preset) {
            st.set_video_preset_idx(p as i32);
        }
        if let Some(p) = self.video_tune_keys.iter().position(|k| k == &v.tune) {
            st.set_video_tune_idx(p as i32);
        }
        if let Some(p) = self.video_profile_keys.iter().position(|k| k == &v.profile) {
            st.set_video_profile_idx(p as i32);
        }
        if let Some(p) = self.video_level_keys.iter().position(|k| k == &v.level) {
            st.set_video_level_idx(p as i32);
        }
        if let Some(p) = self.video_pixfmt_keys.iter().position(|k| k == &v.pix_fmt) {
            st.set_video_pixfmt_idx(p as i32);
        }

        if let Some(fps_idx) = FPS_PRESET_VALUES.iter().position(|&f| f == v.fps.trim()) {
            st.set_video_fps_idx(fps_idx as i32);
            st.set_video_fps_custom(String::new().into());
        } else {
            st.set_video_fps_idx(9); // Custom...
            st.set_video_fps_custom(v.fps.clone().into());
        }
        st.set_video_gop(v.gop_size.max(0));
        st.set_video_hvc1(v.hevc_hvc1_tag);

        st.set_vlib_sao_idx(find_key_idx(VLIB_SAO_KEYS, &v.sao_mode));
        let db_idx = self
            .vlib_deblock_keys
            .iter()
            .position(|k| k == &v.deblock_mode)
            .unwrap_or(0);
        st.set_vlib_deblock_idx(db_idx as i32);
        st.set_vlib_show_deblock_offsets(
            self.vlib_deblock_keys
                .get(db_idx)
                .map(String::as_str)
                .unwrap_or("")
                == "custom",
        );
        st.set_vlib_deblock_alpha(v.deblock_alpha.clamp(-6, 6));
        st.set_vlib_deblock_beta(v.deblock_beta.clamp(-6, 6));
        st.set_vlib_cdef_idx(find_key_idx(VLIB_TOGGLE_KEYS, &v.loop_cdef));
        st.set_vlib_restoration_idx(find_key_idx(VLIB_TOGGLE_KEYS, &v.loop_restoration));
        let aq_idx = self
            .vlib_aq_keys
            .iter()
            .position(|k| k == &v.aq_mode)
            .unwrap_or(0);
        st.set_vlib_aq_idx(aq_idx as i32);
        st.set_vlib_aq_strength(v.aq_strength.clone().into());
        st.set_vlib_psy_rd(v.psy_rd.clone().into());
        st.set_vlib_psy_rdoq(v.psy_rdoq.clone().into());
        let bf_max = st.get_vlib_bframes_max();
        st.set_vlib_bframes(v.bframes.clamp(-1, bf_max));
        let ref_max = st.get_vlib_refs_max();
        st.set_vlib_refs(if v.ref_frames <= 0 {
            0
        } else {
            v.ref_frames.clamp(1, ref_max)
        });
        let la_max = st.get_vlib_lookahead_max();
        st.set_vlib_lookahead(v.lookahead.clamp(-1, la_max));
        st.set_vlib_film_grain(v.film_grain.clamp(-1, 50));
        st.set_vlib_codec_params(v.codec_params.clone().into());

        // Scaling (from config.filters)
        let f = &config.filters;
        let (src_w, src_h) = self.source_dimensions();
        let mut preset = if f.scale_preset.is_empty() {
            "source".to_string()
        } else {
            f.scale_preset.clone()
        };
        let mut driver = if f.scale_driver.is_empty() {
            "height".to_string()
        } else {
            f.scale_driver.clone()
        };
        let (mut w_val, mut h_val) = (0i32, 0i32);

        if let Some(lw) = legacy_preset_width(&preset) {
            preset = "custom".to_string();
            driver = "width".to_string();
            w_val = lw;
            h_val = compute_even_aspect_dimension(lw, src_w, src_h, "width");
        } else {
            if let Ok(w) = f.scale_width.trim().parse::<i32>() {
                if w >= 2 {
                    w_val = w;
                }
            }
            if let Ok(h) = f.scale_height.trim().parse::<i32>() {
                if h >= 2 {
                    h_val = h;
                }
            }
        }

        st.set_scale_preset_idx(find_key_idx(SCALE_PRESET_KEYS, &preset));
        st.set_scale_show_details(preset != "source");
        st.set_scale_policy_idx(find_key_idx(SCALE_POLICY_KEYS, &f.scale_policy));
        st.set_scale_algo_idx(find_key_idx(SCALE_ALGO_KEYS, &f.scale_algo));

        if preset_pixels(&preset).is_some() {
            self.apply_scale_preset_dimensions(ui, &preset);
        } else if preset == "custom" {
            self.scale_driver = if matches!(driver.as_str(), "width" | "height" | "exact") {
                driver
            } else {
                "height".to_string()
            };
            if self.scale_driver != "exact" {
                self.last_locked_driver = self.scale_driver.clone();
            }
            st.set_scale_lock_ar(self.scale_driver != "exact");
            let (wf, hf) = if self.scale_driver == "width" {
                let w = if w_val > 0 { w_val } else { 1280 };
                (w, compute_even_aspect_dimension(w, src_w, src_h, "width"))
            } else if self.scale_driver == "height" {
                let h = if h_val > 0 { h_val } else { 720 };
                (compute_even_aspect_dimension(h, src_w, src_h, "height"), h)
            } else {
                (
                    if w_val > 0 { w_val } else { src_w },
                    if h_val > 0 { h_val } else { src_h },
                )
            };
            st.set_scale_w(wf);
            st.set_scale_h(hf);
        }
        self.update_scale_summary(ui);

        // Audio
        let a = &config.audio;
        st.set_audio_mode_idx(match a.mode.as_str() {
            "copy" => 1,
            "none" => 2,
            _ => 0,
        });
        let ac_idx = AUDIO_CODEC_SPECS
            .iter()
            .position(|c| c.key == a.codec)
            .unwrap_or(0);
        st.set_audio_codec_idx(ac_idx as i32);
        self.refresh_audio_codec_controls(ui, &a.codec, false);
        st.set_audio_rc_idx(if a.rate_control == "vbr" { 1 } else { 0 });
        self.update_audio_rc_visibility(ui);

        if a.bitrate_kbps > 0 && !self.audio_bitrates.contains(&a.bitrate_kbps) {
            self.audio_bitrates.push(a.bitrate_kbps);
            self.audio_bitrates.sort_unstable();
            st.set_audio_bitrate_labels(to_model(
                self.audio_bitrates.iter().map(|b| format!("{b} kb/s")),
            ));
        }
        if let Some(pos) = self
            .audio_bitrates
            .iter()
            .position(|&b| b == a.bitrate_kbps)
        {
            st.set_audio_bitrate_idx(pos as i32);
        }
        st.set_audio_vbr(a.vbr_quality);
        st.set_audio_samplerate_idx(find_key_idx(AUDIO_SAMPLERATE_KEYS, &a.sample_rate));
        st.set_audio_channels_idx(find_key_idx(AUDIO_CHANNELS_KEYS, &a.channels));
        st.set_audio_volume_tenths((a.volume_db * 10.0).round() as i32);
        st.set_audio_loudnorm(a.loudnorm);

        // Filters & Subtitles
        st.set_deinterlace_idx(find_key_idx(DEINTERLACE_KEYS, &f.deinterlace));
        st.set_rotate_idx(find_key_idx(ROTATE_KEYS, &f.rotate));
        st.set_hflip(f.hflip);
        st.set_vflip(f.vflip);
        st.set_crop_enabled(f.crop_enabled);
        st.set_crop_w(f.crop_w.clone().into());
        st.set_crop_h(f.crop_h.clone().into());
        st.set_crop_x(f.crop_x.clone().into());
        st.set_crop_y(f.crop_y.clone().into());
        st.set_denoise_idx(find_key_idx(DENOISE_KEYS, &f.denoise));
        st.set_sharpen(f.sharpen);
        st.set_eq_enabled(f.eq_enabled);
        st.set_eq_brightness_hundredths((f.brightness * 100.0).round() as i32);
        st.set_eq_contrast_hundredths((f.contrast * 100.0).round() as i32);
        st.set_eq_saturation_hundredths((f.saturation * 100.0).round() as i32);
        st.set_sub_mode_idx(find_key_idx(SUB_MODE_KEYS, &f.subtitle_mode));
        st.set_sub_burn_path(f.subtitle_burn_path.clone().into());

        // Trim & Mux
        let tm = &config.trim_mux;
        st.set_trim_enabled(tm.trim_enabled);
        st.set_trim_start(tm.start_time.clone().into());
        st.set_trim_end(tm.end_time.clone().into());
        st.set_seek_mode_idx(find_key_idx(SEEK_MODE_KEYS, &tm.seek_mode));
        st.set_map_mode_idx(find_key_idx(MAP_MODE_KEYS, &tm.map_mode));
        st.set_map_video_idx(tm.selected_video_stream.max(0));
        st.set_map_audio_idx((tm.selected_audio_stream + 1).max(0));
        st.set_map_sub_idx((tm.selected_subtitle_stream + 1).max(0));
        st.set_overwrite_idx(find_key_idx(OVERWRITE_KEYS, &tm.overwrite));
        st.set_faststart(tm.faststart);
        st.set_copy_chapters(tm.copy_chapters);
        st.set_strip_metadata(tm.strip_metadata);
        st.set_meta_title(tm.meta_title.clone().into());
        st.set_meta_artist(tm.meta_artist.clone().into());
        st.set_meta_comment(tm.meta_comment.clone().into());

        // Advanced
        let adv = &config.advanced;
        st.set_hwaccel_idx(find_key_idx(HWACCEL_KEYS, &adv.hwaccel));
        st.set_threads(adv.threads.max(0));
        st.set_hide_banner(adv.hide_banner);
        st.set_loglevel_idx(find_key_idx(LOGLEVEL_KEYS, &adv.loglevel));
        st.set_extra_input_flags(adv.extra_input_flags.clone().into());
        st.set_extra_output_flags(adv.extra_output_flags.clone().into());
    }

    fn read_encoding_config(&self, ui: &MainWindow) -> EncodingConfig {
        let st = ui.global::<AppState>();

        let container = CONTAINER_SPECS
            .get(st.get_container_idx().max(0) as usize)
            .map(|c| c.key)
            .unwrap_or("mp4")
            .to_string();

        let v_codec = VIDEO_CODEC_SPECS
            .get(st.get_video_codec_idx().max(0) as usize)
            .map(|v| v.key)
            .unwrap_or("libx264")
            .to_string();
        let v_rc = self
            .video_rc_keys
            .get(st.get_video_rc_idx().max(0) as usize)
            .cloned()
            .unwrap_or_else(|| "crf".into());
        let fps = if st.get_video_fps_idx() == 9 {
            st.get_video_fps_custom().trim().to_string()
        } else {
            key_at(FPS_PRESET_VALUES, st.get_video_fps_idx()).to_string()
        };

        let video = VideoConfig {
            mode: match st.get_video_mode_idx() {
                1 => "copy",
                2 => "none",
                _ => "encode",
            }
            .to_string(),
            codec: v_codec,
            rate_control: v_rc,
            crf: st.get_video_crf(),
            bitrate_kbps: st.get_video_bitrate_kbps(),
            maxrate_kbps: st.get_video_maxrate_kbps(),
            bufsize_kbps: st.get_video_bufsize_kbps(),
            preset: self
                .video_preset_keys
                .get(st.get_video_preset_idx().max(0) as usize)
                .cloned()
                .unwrap_or_default(),
            tune: self
                .video_tune_keys
                .get(st.get_video_tune_idx().max(0) as usize)
                .cloned()
                .unwrap_or_default(),
            profile: self
                .video_profile_keys
                .get(st.get_video_profile_idx().max(0) as usize)
                .cloned()
                .unwrap_or_default(),
            level: self
                .video_level_keys
                .get(st.get_video_level_idx().max(0) as usize)
                .cloned()
                .unwrap_or_default(),
            pix_fmt: self
                .video_pixfmt_keys
                .get(st.get_video_pixfmt_idx().max(0) as usize)
                .cloned()
                .unwrap_or_default(),
            fps,
            gop_size: st.get_video_gop(),
            hevc_hvc1_tag: st.get_video_hvc1(),
            two_pass: st.get_video_twopass(),
            sao_mode: key_at(VLIB_SAO_KEYS, st.get_vlib_sao_idx()).to_string(),
            deblock_mode: self
                .vlib_deblock_keys
                .get(st.get_vlib_deblock_idx().max(0) as usize)
                .cloned()
                .unwrap_or_default(),
            deblock_alpha: st.get_vlib_deblock_alpha(),
            deblock_beta: st.get_vlib_deblock_beta(),
            aq_mode: self
                .vlib_aq_keys
                .get(st.get_vlib_aq_idx().max(0) as usize)
                .cloned()
                .unwrap_or_default(),
            aq_strength: st.get_vlib_aq_strength().trim().to_string(),
            psy_rd: st.get_vlib_psy_rd().trim().to_string(),
            psy_rdoq: st.get_vlib_psy_rdoq().trim().to_string(),
            loop_cdef: key_at(VLIB_TOGGLE_KEYS, st.get_vlib_cdef_idx()).to_string(),
            loop_restoration: key_at(VLIB_TOGGLE_KEYS, st.get_vlib_restoration_idx()).to_string(),
            bframes: st.get_vlib_bframes(),
            ref_frames: if st.get_vlib_refs() <= 0 {
                -1
            } else {
                st.get_vlib_refs()
            },
            lookahead: st.get_vlib_lookahead(),
            film_grain: st.get_vlib_film_grain(),
            codec_params: st.get_vlib_codec_params().trim().to_string(),
        };

        let a_codec = AUDIO_CODEC_SPECS
            .get(st.get_audio_codec_idx().max(0) as usize)
            .map(|a| a.key)
            .unwrap_or("aac")
            .to_string();
        let a_bitrate = self
            .audio_bitrates
            .get(st.get_audio_bitrate_idx().max(0) as usize)
            .copied()
            .unwrap_or(192);
        let audio = AudioConfig {
            mode: match st.get_audio_mode_idx() {
                1 => "copy",
                2 => "none",
                _ => "encode",
            }
            .to_string(),
            codec: a_codec,
            rate_control: if st.get_audio_rc_idx() == 1 {
                "vbr"
            } else {
                "cbr"
            }
            .to_string(),
            bitrate_kbps: a_bitrate,
            vbr_quality: st.get_audio_vbr(),
            sample_rate: key_at(AUDIO_SAMPLERATE_KEYS, st.get_audio_samplerate_idx()).to_string(),
            channels: key_at(AUDIO_CHANNELS_KEYS, st.get_audio_channels_idx()).to_string(),
            volume_db: (st.get_audio_volume_tenths() as f64) / 10.0,
            loudnorm: st.get_audio_loudnorm(),
        };

        let filters = FilterConfig {
            deinterlace: key_at(DEINTERLACE_KEYS, st.get_deinterlace_idx()).to_string(),
            scale_preset: key_at(SCALE_PRESET_KEYS, st.get_scale_preset_idx()).to_string(),
            scale_driver: self.scale_driver.clone(),
            scale_policy: key_at(SCALE_POLICY_KEYS, st.get_scale_policy_idx()).to_string(),
            scale_width: st.get_scale_w().to_string(),
            scale_height: st.get_scale_h().to_string(),
            scale_algo: key_at(SCALE_ALGO_KEYS, st.get_scale_algo_idx()).to_string(),
            crop_enabled: st.get_crop_enabled(),
            crop_w: st.get_crop_w().trim().to_string(),
            crop_h: st.get_crop_h().trim().to_string(),
            crop_x: st.get_crop_x().trim().to_string(),
            crop_y: st.get_crop_y().trim().to_string(),
            rotate: key_at(ROTATE_KEYS, st.get_rotate_idx()).to_string(),
            hflip: st.get_hflip(),
            vflip: st.get_vflip(),
            denoise: key_at(DENOISE_KEYS, st.get_denoise_idx()).to_string(),
            sharpen: st.get_sharpen(),
            eq_enabled: st.get_eq_enabled(),
            brightness: (st.get_eq_brightness_hundredths() as f64) / 100.0,
            contrast: (st.get_eq_contrast_hundredths() as f64) / 100.0,
            saturation: (st.get_eq_saturation_hundredths() as f64) / 100.0,
            subtitle_mode: key_at(SUB_MODE_KEYS, st.get_sub_mode_idx()).to_string(),
            subtitle_burn_path: st.get_sub_burn_path().trim().to_string(),
        };

        let trim_mux = TrimMuxConfig {
            trim_enabled: st.get_trim_enabled(),
            start_time: st.get_trim_start().trim().to_string(),
            end_time: st.get_trim_end().trim().to_string(),
            seek_mode: key_at(SEEK_MODE_KEYS, st.get_seek_mode_idx()).to_string(),
            map_mode: key_at(MAP_MODE_KEYS, st.get_map_mode_idx()).to_string(),
            selected_video_stream: st.get_map_video_idx().max(0),
            selected_audio_stream: st.get_map_audio_idx() - 1,
            selected_subtitle_stream: st.get_map_sub_idx() - 1,
            faststart: st.get_faststart(),
            strip_metadata: st.get_strip_metadata(),
            copy_chapters: st.get_copy_chapters(),
            meta_title: st.get_meta_title().trim().to_string(),
            meta_artist: st.get_meta_artist().trim().to_string(),
            meta_comment: st.get_meta_comment().trim().to_string(),
            overwrite: key_at(OVERWRITE_KEYS, st.get_overwrite_idx()).to_string(),
        };

        let advanced = AdvancedConfig {
            hwaccel: key_at(HWACCEL_KEYS, st.get_hwaccel_idx()).to_string(),
            threads: st.get_threads().max(0),
            loglevel: key_at(LOGLEVEL_KEYS, st.get_loglevel_idx()).to_string(),
            hide_banner: st.get_hide_banner(),
            extra_input_flags: st.get_extra_input_flags().trim().to_string(),
            extra_output_flags: st.get_extra_output_flags().trim().to_string(),
        };

        EncodingConfig {
            input_path: st.get_input_path().trim().to_string(),
            output_path: st.get_output_path().trim().to_string(),
            container,
            video,
            audio,
            filters,
            trim_mux,
            advanced,
        }
    }

    fn rebuild_command(&self, ui: &MainWindow) {
        let st = ui.global::<AppState>();

        let cfg = self.read_encoding_config(ui);
        let shell = ShellStyle::from_key(key_at(SHELL_KEYS, st.get_shell_idx()));
        let res = if self.is_batch() {
            let b_dir = st.get_batch_output_dir().to_string();
            let b_suf = st.get_batch_output_suffix().to_string();
            let batch_opts = BatchBuildOptions {
                inputs: &self.batch_files,
                probes: &self.probe_cache,
                output_dir: &b_dir,
                suffix: &b_suf,
            };
            validate_and_build_batch(
                &cfg,
                &batch_opts,
                &self.settings.ffmpeg_path,
                shell,
                st.get_multiline_command(),
                st.get_break_command(),
            )
        } else {
            validate_and_build(
                &cfg,
                self.current_probe.as_ref(),
                &self.settings.ffmpeg_path,
                shell,
                st.get_multiline_command(),
                st.get_break_command(),
            )
        };

        let has_errors = res.has_errors();
        let has_cmd = !res.formatted_command.trim().is_empty();
        st.set_generated_command(res.formatted_command.into());
        st.set_command_actions_enabled(!has_errors && has_cmd);

        if res.messages.is_empty() {
            st.set_banner_visible(false);
        } else {
            let errors: Vec<_> = res
                .messages
                .iter()
                .filter(|m| m.level == MessageLevel::Error)
                .collect();
            let warnings: Vec<_> = res
                .messages
                .iter()
                .filter(|m| m.level == MessageLevel::Warning)
                .collect();
            let infos: Vec<_> = res
                .messages
                .iter()
                .filter(|m| m.level == MessageLevel::Info)
                .collect();
            let (level_num, shown) = if !errors.is_empty() {
                (2, errors)
            } else if !warnings.is_empty() {
                (1, warnings)
            } else {
                (0, infos)
            };
            let text = shown
                .into_iter()
                .take(2)
                .map(|m| format!("[{}] {}", m.level.tag(), m.message))
                .collect::<Vec<_>>()
                .join("   |   ");
            st.set_banner_level(level_num);
            st.set_banner_text(text.into());
            st.set_banner_visible(true);
        }
    }

    fn populate_stream_pickers(&mut self, ui: &MainWindow, probe: Option<&ProbeResult>) {
        let st = ui.global::<AppState>();

        self.probe_duration_display = probe
            .filter(|p| p.duration > 0.0)
            .map(|p| p.duration_display())
            .unwrap_or_default();
        st.set_can_fill_duration(!self.probe_duration_display.is_empty());

        let v_list: Vec<String> = match probe {
            Some(p) if !p.video_streams().is_empty() => p
                .video_streams()
                .into_iter()
                .enumerate()
                .map(|(i, s)| format!("0:v:{i} — {}", s.summary_text()))
                .collect(),
            _ => vec!["0:v:0 (First video stream)".to_string()],
        };
        st.set_map_video_streams(to_model(v_list));

        let mut a_list = vec!["None".to_string()];
        match probe {
            Some(p) if !p.audio_streams().is_empty() => {
                for (i, s) in p.audio_streams().into_iter().enumerate() {
                    a_list.push(format!("0:a:{i} — {}", s.summary_text()));
                }
            }
            Some(_) => {}
            None => a_list.push("0:a:0 (First audio stream)".to_string()),
        }
        st.set_map_audio_streams(to_model(a_list));

        let mut s_list = vec!["None".to_string()];
        match probe {
            Some(p) if !p.subtitle_streams().is_empty() => {
                for (i, s) in p.subtitle_streams().into_iter().enumerate() {
                    s_list.push(format!("0:s:{i} — {}", s.summary_text()));
                }
            }
            Some(_) => {}
            None => s_list.push("0:s:0 (First subtitle stream)".to_string()),
        }
        st.set_map_sub_streams(to_model(s_list));
    }

    fn show_probe_result(&mut self, ui: &MainWindow, result: ProbeResult) {
        let st = ui.global::<AppState>();

        st.set_probe_is_error(false);
        st.set_probe_status(
            format!(
                "Inspected: {} video, {} audio, {} subtitle stream(s)",
                result.video_streams().len(),
                result.audio_streams().len(),
                result.subtitle_streams().len()
            )
            .into(),
        );
        st.set_probe_format(if result.format_name.is_empty() {
            "-".into()
        } else {
            result.format_name.clone().into()
        });
        st.set_probe_duration(result.duration_display().into());
        st.set_probe_size(result.size_display().into());
        st.set_probe_bitrate(result.bitrate_display().into());
        st.set_probe_chapters(result.chapters_count.to_string().into());
        st.set_probe_has_data(true);
        st.set_probe_streams(to_model(result.streams.iter().map(|s| s.summary_text())));

        self.populate_stream_pickers(ui, Some(&result));
        self.current_probe = Some(result);

        // Recalculate intelligent scaling preview using actual probed aspect ratio
        let preset = key_at(SCALE_PRESET_KEYS, st.get_scale_preset_idx());
        if preset != "source" {
            if preset_pixels(preset).is_some() {
                self.apply_scale_preset_dimensions(ui, preset);
            } else if st.get_scale_lock_ar() {
                let (src_w, src_h) = self.source_dimensions();
                if self.scale_driver == "width" {
                    let w = st.get_scale_w();
                    st.set_scale_h(compute_even_aspect_dimension(w, src_w, src_h, "width"));
                } else {
                    let h = st.get_scale_h();
                    st.set_scale_w(compute_even_aspect_dimension(h, src_w, src_h, "height"));
                }
            }
            self.update_scale_summary(ui);
        }

        self.rebuild_command(ui);
    }

    fn show_probe_error(&mut self, ui: &MainWindow, err: String) {
        let st = ui.global::<AppState>();

        st.set_probe_is_error(true);
        st.set_probe_status(err.into());
        st.set_probe_has_data(false);
        st.set_probe_streams(to_model(std::iter::empty::<String>()));
        self.current_probe = None;
        self.populate_stream_pickers(ui, None);
        self.update_scale_summary(ui);
        self.rebuild_command(ui);
    }

    fn show_clear_probe(&mut self, ui: &MainWindow) {
        let st = ui.global::<AppState>();
        st.set_probe_is_error(false);
        st.set_probe_status("No file analyzed yet.".into());
        st.set_probe_has_data(false);
        st.set_probe_streams(to_model(std::iter::empty::<String>()));
        self.current_probe = None;
        self.populate_stream_pickers(ui, None);
        self.update_scale_summary(ui);
        self.rebuild_command(ui);
    }

    fn sync_active_probe_display(&mut self, ui: &MainWindow) {
        let Some(active) = self.active_file().map(str::to_string) else {
            self.show_clear_probe(ui);
            return;
        };
        if let Some(probe) = self.probe_cache.get(&active).cloned() {
            self.show_probe_result(ui, probe);
        } else if let Some(err) = self.probe_errors.get(&active).cloned() {
            self.show_probe_error(ui, err);
        } else {
            let st = ui.global::<AppState>();
            let name = Path::new(&active)
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or(&active);
            st.set_probe_is_error(false);
            if self.probing_path.as_deref() == Some(active.as_str()) {
                st.set_probe_status(format!("Analyzing {name} with ffprobe...").into());
            } else {
                st.set_probe_status(format!("Queued {name} for ffprobe inspection...").into());
            }
            st.set_probe_has_data(false);
            st.set_probe_streams(to_model(std::iter::empty::<String>()));
            self.current_probe = None;
            self.populate_stream_pickers(ui, None);
        }
    }

    fn schedule_autosave(
        &mut self,
        ui_weak: slint::Weak<MainWindow>,
        ctrl_weak: Rc<RefCell<Self>>,
    ) {
        let weak_ctrl = Rc::downgrade(&ctrl_weak);
        self.autosave_timer.start(
            TimerMode::SingleShot,
            Duration::from_millis(900),
            move || {
                if let (Some(ui), Some(ctrl_rc)) = (ui_weak.upgrade(), weak_ctrl.upgrade()) {
                    let mut c = ctrl_rc.borrow_mut();
                    c.sync_window_settings();
                    let cfg = c.read_encoding_config(&ui);
                    c.settings.last_config = Some(cfg.without_paths());
                    let _ = c.persistence.save_settings(&c.settings);
                }
            },
        );
    }
}

fn start_probe(ctrl_rc: &Rc<RefCell<AppController>>, ui: &MainWindow, file_path: String) {
    let (seq, ffprobe_path, cancel_flag, pending_slot, is_active) = {
        let mut c = ctrl_rc.borrow_mut();
        if let Some(prev) = c.active_cancel.take() {
            prev.store(true, Ordering::Relaxed);
        }
        c.probe_seq += 1;
        let cancel = Arc::new(AtomicBool::new(false));
        c.active_cancel = Some(cancel.clone());
        c.probing_path = Some(file_path.clone());
        let active = c.active_file() == Some(file_path.as_str());
        (
            c.probe_seq,
            c.settings.ffprobe_path.clone(),
            cancel,
            c.pending_probe.clone(),
            active,
        )
    };

    if is_active {
        let file_name = Path::new(&file_path)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or(&file_path)
            .to_string();

        let st = ui.global::<AppState>();
        st.set_probe_is_error(false);
        st.set_probe_status(format!("Analyzing {file_name} with ffprobe...").into());
        st.set_probe_has_data(false);
        st.set_probe_streams(to_model(std::iter::empty::<String>()));
    }
    ctrl_rc.borrow().sync_batch_ui(ui);

    let ui_weak = ui.as_weak();
    let target_path = file_path;

    std::thread::spawn(move || {
        let res = probe_media_file(
            &target_path,
            &ffprobe_path,
            Duration::from_secs(20),
            Some(&cancel_flag),
        );
        if let Ok(mut guard) = pending_slot.lock() {
            if !matches!(res, Err(FFprobeError::Cancelled)) {
                guard.push_back((seq, target_path, res));
            }
        }
        let _ = slint::invoke_from_event_loop(move || {
            if let Some(ui) = ui_weak.upgrade() {
                ui.global::<AppState>().invoke_probe_ready();
            }
        });
    });
}

fn pump_probe_queue(ctrl_rc: &Rc<RefCell<AppController>>, ui: &MainWindow) {
    let next_path = {
        let mut c = ctrl_rc.borrow_mut();
        if c.probing_path.is_some() {
            None
        } else {
            let mut chosen = None;
            while let Some(candidate) = c.probe_queue.pop_front() {
                if c.batch_files.contains(&candidate) && !c.probe_cache.contains_key(&candidate) {
                    chosen = Some(candidate);
                    break;
                }
            }
            chosen
        }
    };
    if let Some(path) = next_path {
        start_probe(ctrl_rc, ui, path);
    }
}

fn set_input_files(
    ctrl_rc: &Rc<RefCell<AppController>>,
    ui: &MainWindow,
    paths: Vec<String>,
    append: bool,
) {
    let clean_paths: Vec<String> = paths
        .into_iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    if clean_paths.is_empty() {
        return;
    }

    let immediate_probe = {
        let mut c = ctrl_rc.borrow_mut();
        let had_files = !c.batch_files.is_empty();
        if !append {
            if let Some(prev) = c.active_cancel.take() {
                prev.store(true, Ordering::Relaxed);
            }
            c.probing_path = None;
            c.probe_queue.clear();
            c.batch_files.clear();
            c.active_batch_idx = 0;
        }

        let mut existing_keys: std::collections::HashSet<String> =
            c.batch_files.iter().map(|p| path_dedup_key(p)).collect();
        let mut newly_added = Vec::new();
        for p in clean_paths {
            let k = path_dedup_key(&p);
            if existing_keys.insert(k) {
                c.batch_files.push(p.clone());
                newly_added.push(p);
            }
        }

        if !append || !had_files {
            c.active_batch_idx = 0;
        }
        if c.active_batch_idx >= c.batch_files.len() && !c.batch_files.is_empty() {
            c.active_batch_idx = 0;
        }

        // Record newly added paths in Recent Files
        let mut recents = c.settings.recent_files.clone();
        for p in newly_added.iter().rev() {
            recents.retain(|f| f != p);
            recents.insert(0, p.clone());
        }
        recents.truncate(10);
        c.settings.recent_files = recents.clone();
        c.save_settings_synced();

        let st = ui.global::<AppState>();
        st.set_recent_files(to_model(recents));

        c.auto_output = true;
        if let Some(active) = c.active_file().map(str::to_string) {
            c.last_probed_input = active.clone();
            st.set_input_path(active.into());
        }
        c.suggest_output_path(ui, false);

        // Enqueue uncached files, prioritizing active file first
        let active_opt = c.active_file().map(str::to_string);
        let batch_snapshot = c.batch_files.clone();
        for p in &batch_snapshot {
            if !c.probe_cache.contains_key(p)
                && !c.probe_errors.contains_key(p)
                && !c.probe_queue.contains(p)
                && c.probing_path.as_deref() != Some(p.as_str())
            {
                if active_opt.as_deref() == Some(p.as_str()) {
                    c.probe_queue.push_front(p.clone());
                } else {
                    c.probe_queue.push_back(p.clone());
                }
            }
        }

        c.sync_active_probe_display(ui);
        c.sync_batch_ui(ui);
        c.rebuild_command(ui);

        active_opt.filter(|a| {
            !c.probe_cache.contains_key(a)
                && !c.probe_errors.contains_key(a)
                && c.probing_path.as_deref() != Some(a.as_str())
        })
    };

    if let Some(active) = immediate_probe {
        ctrl_rc.borrow_mut().probe_queue.retain(|q| q != &active);
        start_probe(ctrl_rc, ui, active);
    } else {
        pump_probe_queue(ctrl_rc, ui);
    }
}

fn pick_input_file(ctrl_rc: &Rc<RefCell<AppController>>, ui: &MainWindow, path: String) {
    set_input_files(ctrl_rc, ui, vec![path], false);
}

fn ensure_window_on_screen(window: &slint::Window, wx: i32, wy: i32) {
    window.with_winit_window(|w| {
        if w.is_maximized() {
            return;
        }
        let sz = w.outer_size();
        let phys_w = (sz.width as i32).max(400);
        let phys_h = (sz.height as i32).max(300);
        let right = wx + phys_w;
        let bottom = wy + phys_h;

        let mut monitors = w.available_monitors().peekable();
        if monitors.peek().is_none() {
            return;
        }
        let on_any = monitors.any(|m| {
            let mp = m.position();
            let ms = m.size();
            let mr = mp.x + ms.width as i32;
            let mb = mp.y + ms.height as i32;
            right > mp.x + 40 && wx < mr - 40 && bottom > mp.y + 40 && wy < mb - 40
        });
        if !on_any {
            if let Some(primary) = w.primary_monitor().or_else(|| w.current_monitor()) {
                let mp = primary.position();
                let ms = primary.size();
                let nx = mp.x + ((ms.width as i32 - phys_w) / 2).max(0);
                let ny = mp.y + ((ms.height as i32 - phys_h) / 2).max(0);
                w.set_outer_position(slint::winit_030::winit::dpi::PhysicalPosition::new(nx, ny));
            }
        }
    });
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().collect();
    let smoke_test = args.iter().any(|a| a == "--smoke-test");

    let ui = MainWindow::new()?;
    let persistence = PersistenceManager::new(None);
    let ctrl = Rc::new(RefCell::new(AppController::new(persistence)));

    // Initial UI population & saved window state/size/position restoration
    {
        let mut c = ctrl.borrow_mut();
        c.populate_static_models(&ui);
        c.apply_settings_to_ui(&ui);
        let last_prof = c.settings.last_profile_name.clone();
        c.populate_profile_combo(&ui, Some(&last_prof));
        c.populate_stream_pickers(&ui, None);

        let initial_cfg = c.settings.last_config.clone().unwrap_or_else(|| {
            let idx = ui.global::<AppState>().get_selected_profile_idx();
            c.current_profile(idx)
                .map(|p| p.config.clone())
                .unwrap_or_default()
        });
        c.load_encoding_config(&ui, &initial_cfg, false);
        c.sync_batch_ui(&ui);
        c.rebuild_command(&ui);

        let w = c.settings.window_width.max(880) as f32;
        let h = c.settings.window_height.max(580) as f32;
        ui.window().set_size(slint::LogicalSize::new(w, h));
        if let (Some(wx), Some(wy)) = (c.settings.window_x, c.settings.window_y) {
            if wx > -16000 && wy > -16000 && wx < 32000 && wy < 32000 {
                ui.window()
                    .set_position(slint::PhysicalPosition::new(wx, wy));
            }
        }
        // NOTE: Do NOT call set_maximized(true) before ui.run(): on Windows, winit calls
        // ShowWindow(SW_MAXIMIZE) inside CreateWindow before frame 0 is drawn, flashing an
        // unrendered window then hiding it. Maximizing once visible avoids the startup flash.
    }

    if smoke_test {
        let cmd = ui.global::<AppState>().get_generated_command().to_string();
        assert!(
            cmd.contains("ffmpeg"),
            "Generated command missing ffmpeg: {cmd}"
        );
        return Ok(());
    }

    // Native OS file drag-and-drop (supports multi-file batch drop) & live window geometry tracking
    {
        let ui_weak = ui.as_weak();
        let ctrl_weak = Rc::downgrade(&ctrl);
        ui.window().on_winit_window_event(move |window, event| {
            if let (Some(ui), Some(ctrl_rc)) = (ui_weak.upgrade(), ctrl_weak.upgrade()) {
                match event {
                    WindowEvent::HoveredFile(_) => {
                        ui.global::<AppState>().set_drag_over(true);
                    }
                    WindowEvent::HoveredFileCancelled => {
                        ui.global::<AppState>().set_drag_over(false);
                    }
                    WindowEvent::DroppedFile(path) => {
                        ui.global::<AppState>().set_drag_over(false);
                        if path.is_file() {
                            let path_str = path.to_string_lossy().into_owned();
                            let ui_w = ui.as_weak();
                            let cw = Rc::downgrade(&ctrl_rc);
                            let mut c = ctrl_rc.borrow_mut();
                            c.pending_drop_files.push(path_str);
                            c.drop_batch_timer.start(
                                TimerMode::SingleShot,
                                Duration::from_millis(45),
                                move || {
                                    if let (Some(u), Some(cr)) = (ui_w.upgrade(), cw.upgrade()) {
                                        let dropped = {
                                            let mut c_mut = cr.borrow_mut();
                                            std::mem::take(&mut c_mut.pending_drop_files)
                                        };
                                        if !dropped.is_empty() {
                                            set_input_files(&cr, &u, dropped, false);
                                        }
                                    }
                                },
                            );
                        }
                    }
                    WindowEvent::Moved(_)
                    | WindowEvent::Resized(_)
                    | WindowEvent::Focused(true)
                        if window.is_visible() =>
                    {
                        let mut do_autosave = false;
                        {
                            let mut c = ctrl_rc.borrow_mut();
                            if !c.monitor_bounds_checked {
                                c.monitor_bounds_checked = true;
                                if c.pending_initial_maximize && !window.is_maximized() {
                                    c.initial_max_deadline =
                                        Some(std::time::Instant::now() + Duration::from_secs(2));
                                    window.set_maximized(true);
                                } else {
                                    c.pending_initial_maximize = false;
                                    if let (Some(wx), Some(wy)) =
                                        (c.settings.window_x, c.settings.window_y)
                                    {
                                        let ui_w = ui.as_weak();
                                        let _ = slint::invoke_from_event_loop(move || {
                                            if let Some(u) = ui_w.upgrade() {
                                                ensure_window_on_screen(u.window(), wx, wy);
                                            }
                                        });
                                    }
                                }
                            } else if c.pending_initial_maximize {
                                if window.is_maximized() {
                                    c.pending_initial_maximize = false;
                                    c.initial_max_deadline = None;
                                    c.window_maximized = true;
                                } else if c
                                    .initial_max_deadline
                                    .is_some_and(|d| std::time::Instant::now() >= d)
                                {
                                    c.pending_initial_maximize = false;
                                    c.initial_max_deadline = None;
                                }
                            } else {
                                let maximized = window.is_maximized();
                                let minimized = window.is_minimized();
                                c.window_maximized = maximized;
                                if !maximized && !minimized {
                                    let pos = window.position();
                                    if pos.x > -16000
                                        && pos.y > -16000
                                        && pos.x < 32000
                                        && pos.y < 32000
                                    {
                                        c.last_normal_x = Some(pos.x);
                                        c.last_normal_y = Some(pos.y);
                                    }
                                    let inner = window.size();
                                    let sf = window.scale_factor().max(1.0);
                                    let lw = (inner.width as f32 / sf).round() as i32;
                                    let lh = (inner.height as f32 / sf).round() as i32;
                                    if lw >= 880 && lh >= 580 {
                                        c.last_normal_width = lw;
                                        c.last_normal_height = lh;
                                    }
                                }
                                do_autosave = true;
                            }
                        }
                        if do_autosave {
                            let ui_w = ui.as_weak();
                            let ctrl_c = ctrl_rc.clone();
                            ctrl_rc.borrow_mut().schedule_autosave(ui_w, ctrl_c);
                        }
                    }
                    _ => {}
                }
            }
            EventResult::Propagate
        });
    }

    // Close handler: cancel active probes & persist exact window state + geometry + last config
    {
        let ui_weak = ui.as_weak();
        let ctrl_weak = Rc::downgrade(&ctrl);
        ui.window().on_close_requested(move || {
            if let (Some(ui), Some(ctrl_rc)) = (ui_weak.upgrade(), ctrl_weak.upgrade()) {
                let mut c = ctrl_rc.borrow_mut();
                c.autosave_timer.stop();
                c.copy_timer.stop();
                c.drop_batch_timer.stop();
                if let Some(cancel) = c.active_cancel.take() {
                    cancel.store(true, Ordering::Relaxed);
                }
                let maximized = ui.window().is_maximized();
                let minimized = ui.window().is_minimized();
                c.window_maximized = maximized;
                if !maximized && !minimized {
                    let sz = ui.window().size();
                    let sf = ui.window().scale_factor().max(1.0);
                    let lw = (sz.width as f32 / sf).round() as i32;
                    let lh = (sz.height as f32 / sf).round() as i32;
                    if lw >= 880 && lh >= 580 {
                        c.last_normal_width = lw;
                        c.last_normal_height = lh;
                    }
                    let pos = ui.window().position();
                    if pos.x > -16000 && pos.y > -16000 && pos.x < 32000 && pos.y < 32000 {
                        c.last_normal_x = Some(pos.x);
                        c.last_normal_y = Some(pos.y);
                    }
                }
                c.sync_window_settings();
                let cfg = c.read_encoding_config(&ui);
                c.settings.last_config = Some(cfg.without_paths());
                let _ = c.persistence.save_settings(&c.settings);
            }
            CloseRequestResponse::HideWindow
        });
    }

    let st = ui.global::<AppState>();

    {
        let ui_weak = ui.as_weak();
        let ctrl_rc = ctrl.clone();
        st.on_probe_ready(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            loop {
                let item = {
                    let c = ctrl_rc.borrow();
                    c.pending_probe.lock().ok().and_then(|mut g| g.pop_front())
                };
                let Some((seq, path, res)) = item else {
                    break;
                };
                let mut c = ctrl_rc.borrow_mut();
                if seq == c.probe_seq {
                    c.probing_path = None;
                }
                let is_active = c.active_file() == Some(path.as_str());
                match res {
                    Ok(probe) => {
                        c.probe_errors.remove(&path);
                        c.probe_cache.insert(path.clone(), probe.clone());
                        if is_active {
                            c.show_probe_result(&ui, probe);
                        } else {
                            c.rebuild_command(&ui);
                        }
                    }
                    Err(FFprobeError::Cancelled) => {}
                    Err(FFprobeError::Message(msg)) => {
                        c.probe_errors.insert(path.clone(), msg.clone());
                        if is_active {
                            c.show_probe_error(&ui, msg);
                        } else {
                            c.rebuild_command(&ui);
                        }
                    }
                }
                c.sync_batch_ui(&ui);
            }
            pump_probe_queue(&ctrl_rc, &ui);
        });
    }

    // --- Input / Probe / Output Callbacks ---
    {
        let ui_weak = ui.as_weak();
        let ctrl_rc = ctrl.clone();
        st.on_browse_input(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let cur = ui.global::<AppState>().get_input_path().to_string();
            let mut dlg = rfd::FileDialog::new().add_filter("Media Files", MEDIA_FILTER_EXTS);
            if let Some(parent) = Path::new(cur.trim()).parent() {
                if parent.is_dir() {
                    dlg = dlg.set_directory(parent);
                }
            }
            if let Some(paths) = dlg.pick_files() {
                let picked: Vec<String> = paths
                    .into_iter()
                    .map(|p| p.to_string_lossy().into_owned())
                    .collect();
                set_input_files(&ctrl_rc, &ui, picked, false);
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl_rc = ctrl.clone();
        st.on_add_batch_files(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let cur = ui.global::<AppState>().get_input_path().to_string();
            let mut dlg = rfd::FileDialog::new().add_filter("Media Files", MEDIA_FILTER_EXTS);
            if let Some(parent) = Path::new(cur.trim()).parent() {
                if parent.is_dir() {
                    dlg = dlg.set_directory(parent);
                }
            }
            if let Some(paths) = dlg.pick_files() {
                let picked: Vec<String> = paths
                    .into_iter()
                    .map(|p| p.to_string_lossy().into_owned())
                    .collect();
                set_input_files(&ctrl_rc, &ui, picked, true);
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl_rc = ctrl.clone();
        st.on_select_batch_file(move |idx| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let need_probe = {
                let mut c = ctrl_rc.borrow_mut();
                let u = idx.max(0) as usize;
                if u >= c.batch_files.len() {
                    return;
                }
                c.active_batch_idx = u;
                let active = c.batch_files[u].clone();
                ui.global::<AppState>()
                    .set_input_path(active.clone().into());
                c.sync_active_probe_display(&ui);
                c.sync_batch_ui(&ui);
                c.rebuild_command(&ui);
                if !c.probe_cache.contains_key(&active)
                    && !c.probe_errors.contains_key(&active)
                    && c.probing_path.as_deref() != Some(active.as_str())
                {
                    c.probe_queue.retain(|q| q != &active);
                    Some(active)
                } else {
                    None
                }
            };
            if let Some(p) = need_probe {
                start_probe(&ctrl_rc, &ui, p);
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl_rc = ctrl.clone();
        st.on_remove_batch_file(move |idx| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let removed_probing = {
                let mut c = ctrl_rc.borrow_mut();
                let u = idx.max(0) as usize;
                if u >= c.batch_files.len() {
                    return;
                }
                let removed = c.batch_files.remove(u);
                c.probe_queue.retain(|q| q != &removed);
                let was_probing = c.probing_path.as_deref() == Some(removed.as_str());
                if was_probing {
                    if let Some(cancel) = c.active_cancel.take() {
                        cancel.store(true, Ordering::Relaxed);
                    }
                    c.probing_path = None;
                }
                if c.batch_files.is_empty() {
                    c.active_batch_idx = 0;
                    c.auto_output = true;
                    c.last_probed_input.clear();
                    ui.global::<AppState>().set_input_path("".into());
                    c.suggest_output_path(&ui, false);
                    c.show_clear_probe(&ui);
                } else {
                    if c.active_batch_idx >= c.batch_files.len() {
                        c.active_batch_idx = c.batch_files.len() - 1;
                    } else if u < c.active_batch_idx {
                        c.active_batch_idx -= 1;
                    }
                    let active = c.batch_files[c.active_batch_idx].clone();
                    c.last_probed_input = active.clone();
                    ui.global::<AppState>().set_input_path(active.into());
                    c.auto_output = true;
                    c.suggest_output_path(&ui, false);
                    c.sync_active_probe_display(&ui);
                }
                c.sync_batch_ui(&ui);
                c.rebuild_command(&ui);
                was_probing
            };
            if removed_probing {
                pump_probe_queue(&ctrl_rc, &ui);
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl_rc = ctrl.clone();
        st.on_clear_batch_files(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut c = ctrl_rc.borrow_mut();
            if let Some(cancel) = c.active_cancel.take() {
                cancel.store(true, Ordering::Relaxed);
            }
            c.probing_path = None;
            c.probe_queue.clear();
            c.batch_files.clear();
            c.active_batch_idx = 0;
            c.auto_output = true;
            c.last_probed_input.clear();
            let st_g = ui.global::<AppState>();
            st_g.set_input_path("".into());
            c.suggest_output_path(&ui, false);
            c.show_clear_probe(&ui);
            c.sync_batch_ui(&ui);
            c.rebuild_command(&ui);
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl_rc = ctrl.clone();
        st.on_pick_recent_file(move |idx| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let path = ctrl_rc
                .borrow()
                .settings
                .recent_files
                .get(idx.max(0) as usize)
                .cloned();
            if let Some(p) = path {
                pick_input_file(&ctrl_rc, &ui, p);
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl_rc = ctrl.clone();
        st.on_reprobe_input(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let first_probe = {
                let mut c = ctrl_rc.borrow_mut();
                if c.is_batch() {
                    if let Some(cancel) = c.active_cancel.take() {
                        cancel.store(true, Ordering::Relaxed);
                    }
                    c.probing_path = None;
                    c.probe_queue.clear();
                    let all_files = c.batch_files.clone();
                    for p in &all_files {
                        c.probe_cache.remove(p);
                        c.probe_errors.remove(p);
                    }
                    let active_opt = c.active_file().map(str::to_string);
                    for p in &all_files {
                        if active_opt.as_deref() == Some(p.as_str()) {
                            c.probe_queue.push_front(p.clone());
                        } else {
                            c.probe_queue.push_back(p.clone());
                        }
                    }
                    c.sync_active_probe_display(&ui);
                    c.sync_batch_ui(&ui);
                    c.probe_queue.pop_front()
                } else {
                    let p = ui.global::<AppState>().get_input_path().trim().to_string();
                    if p.is_empty() {
                        None
                    } else {
                        c.probe_cache.remove(&p);
                        c.probe_errors.remove(&p);
                        Some(p)
                    }
                }
            };
            if let Some(p) = first_probe {
                start_probe(&ctrl_rc, &ui, p);
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl_rc = ctrl.clone();
        st.on_input_text_edited(move |text| {
            let Some(ui) = ui_weak.upgrade() else { return };
            AppController::set_input_display(&ui, &text);
            let mut c = ctrl_rc.borrow_mut();
            let trimmed = text.trim().to_string();
            if trimmed.is_empty() {
                if let Some(cancel) = c.active_cancel.take() {
                    cancel.store(true, Ordering::Relaxed);
                }
                c.probing_path = None;
                c.probe_queue.clear();
                c.batch_files.clear();
                c.active_batch_idx = 0;
                c.last_probed_input.clear();
                c.show_clear_probe(&ui);
            } else if !c.is_batch() {
                if trimmed != c.last_probed_input && c.current_probe.is_some() {
                    c.last_probed_input.clear();
                    c.show_clear_probe(&ui);
                    ui.global::<AppState>().set_probe_status(
                        "Path edited. Click Probe or press Enter to analyze with ffprobe.".into(),
                    );
                }
                c.batch_files = vec![trimmed];
                c.active_batch_idx = 0;
            }
            c.sync_batch_ui(&ui);
            c.suggest_output_path(&ui, false);
            c.rebuild_command(&ui);
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl_rc = ctrl.clone();
        st.on_input_text_accepted(move |text| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let trimmed = text.trim().to_string();
            let should_probe = {
                let c = ctrl_rc.borrow();
                !trimmed.is_empty() && trimmed != c.last_probed_input
            };
            if should_probe {
                pick_input_file(&ctrl_rc, &ui, trimmed);
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl_rc = ctrl.clone();
        st.on_browse_output(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let st_g = ui.global::<AppState>();
            let container = CONTAINER_SPECS
                .get(st_g.get_container_idx().max(0) as usize)
                .map(|c| c.key)
                .unwrap_or("mp4");
            let ext = find_container_spec(container).ext.trim_start_matches('.');
            let cur_out = st_g.get_output_path().to_string();
            let mut dlg = rfd::FileDialog::new().add_filter("Target", &[ext]);
            if !cur_out.trim().is_empty() {
                let p = Path::new(cur_out.trim());
                if let Some(parent) = p.parent() {
                    if parent.is_dir() {
                        dlg = dlg.set_directory(parent);
                    }
                }
                if let Some(name) = p.file_name().and_then(|n| n.to_str()) {
                    dlg = dlg.set_file_name(name);
                }
            } else {
                dlg = dlg.set_file_name(format!("output.{ext}"));
            }
            if let Some(path) = dlg.save_file() {
                let mut c = ctrl_rc.borrow_mut();
                c.auto_output = false;
                st_g.set_output_path(path.to_string_lossy().into_owned().into());
                c.rebuild_command(&ui);
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl_rc = ctrl.clone();
        st.on_browse_batch_output_dir(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let st_g = ui.global::<AppState>();
            let cur = st_g.get_batch_output_dir().to_string();
            let mut dlg = rfd::FileDialog::new();
            let start_dir = if !cur.trim().is_empty() && Path::new(cur.trim()).is_dir() {
                Some(Path::new(cur.trim()).to_path_buf())
            } else {
                ctrl_rc
                    .borrow()
                    .active_file()
                    .and_then(|f| Path::new(f).parent().map(Path::to_path_buf))
                    .filter(|d| d.is_dir())
            };
            if let Some(d) = start_dir {
                dlg = dlg.set_directory(d);
            }
            if let Some(folder) = dlg.pick_folder() {
                st_g.set_batch_output_dir(folder.to_string_lossy().into_owned().into());
                ctrl_rc.borrow().rebuild_command(&ui);
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl_rc = ctrl.clone();
        st.on_clear_batch_output_dir(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            ui.global::<AppState>().set_batch_output_dir("".into());
            ctrl_rc.borrow().rebuild_command(&ui);
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl_rc = ctrl.clone();
        st.on_batch_output_changed(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            ctrl_rc.borrow().rebuild_command(&ui);
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl_rc = ctrl.clone();
        st.on_output_text_edited(move |_| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut c = ctrl_rc.borrow_mut();
            c.auto_output = false;
            c.rebuild_command(&ui);
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl_rc = ctrl.clone();
        st.on_container_changed(move |idx| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let ext = CONTAINER_SPECS
                .get(idx.max(0) as usize)
                .map(|c| c.ext)
                .unwrap_or(".mp4");
            ui.global::<AppState>().set_batch_output_ext(ext.into());
            let mut c = ctrl_rc.borrow_mut();
            c.suggest_output_path(&ui, true);
            c.rebuild_command(&ui);
            c.schedule_autosave(ui.as_weak(), ctrl_rc.clone());
        });
    }

    // --- Profiles & Theme & Settings ---
    {
        let ui_weak = ui.as_weak();
        let ctrl_rc = ctrl.clone();
        st.on_profile_selected(move |idx| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut c = ctrl_rc.borrow_mut();
            let Some(prof) = c.current_profile(idx).cloned() else {
                return;
            };
            ui.global::<AppState>()
                .set_can_delete_profile(!prof.builtin);
            c.settings.last_profile_name = prof.name;
            c.save_settings_synced();
            c.load_encoding_config(&ui, &prof.config, true);
            c.rebuild_command(&ui);
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl_rc = ctrl.clone();
        st.on_open_save_profile(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let st_g = ui.global::<AppState>();
            let idx = st_g.get_selected_profile_idx();
            let initial = ctrl_rc
                .borrow()
                .current_profile(idx)
                .filter(|p| !p.builtin)
                .map(|p| p.name.clone())
                .unwrap_or_default();
            st_g.set_dlg_prof_name(initial.into());
            st_g.set_dlg_prof_desc("".into());
            st_g.set_dlg_prof_error("".into());
            st_g.set_modal_kind(1);
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl_rc = ctrl.clone();
        st.on_confirm_save_profile(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let st_g = ui.global::<AppState>();
            let name = st_g.get_dlg_prof_name().trim().to_string();
            let desc = st_g.get_dlg_prof_desc().trim().to_string();
            if name.is_empty() {
                st_g.set_dlg_prof_error("Please enter a profile name.".into());
                return;
            }
            let mut c = ctrl_rc.borrow_mut();
            if c.profiles
                .iter()
                .any(|p| p.builtin && p.name.eq_ignore_ascii_case(&name))
            {
                st_g.set_dlg_prof_error(
                    format!("'{name}' is a built-in profile name. Choose a distinct name.").into(),
                );
                return;
            }
            let cfg = c.read_encoding_config(&ui);
            if let Ok(updated) = c.persistence.upsert_custom_profile(&name, &desc, &cfg) {
                c.profiles = updated;
                c.settings.last_profile_name = name.clone();
                c.save_settings_synced();
                c.populate_profile_combo(&ui, Some(&name));
            }
            st_g.set_modal_kind(0);
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl_rc = ctrl.clone();
        st.on_request_delete_profile(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let idx = ui.global::<AppState>().get_selected_profile_idx();
            let is_custom = ctrl_rc
                .borrow()
                .current_profile(idx)
                .map(|p| !p.builtin)
                .unwrap_or(false);
            if is_custom {
                ui.global::<AppState>().set_modal_kind(3);
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl_rc = ctrl.clone();
        st.on_confirm_delete_profile(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let st_g = ui.global::<AppState>();
            let idx = st_g.get_selected_profile_idx();
            let mut c = ctrl_rc.borrow_mut();
            if let Some(prof) = c.current_profile(idx).filter(|p| !p.builtin).cloned() {
                if let Ok(updated) = c.persistence.delete_custom_profile(&prof.name) {
                    c.profiles = updated;
                    let fallback = c.profiles[0].name.clone();
                    let fallback_cfg = c.profiles[0].config.clone();
                    c.settings.last_profile_name = fallback.clone();
                    c.save_settings_synced();
                    c.populate_profile_combo(&ui, Some(&fallback));
                    c.load_encoding_config(&ui, &fallback_cfg, true);
                    c.rebuild_command(&ui);
                }
            }
            st_g.set_modal_kind(0);
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl_rc = ctrl.clone();
        st.on_reset_encoding_defaults(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut c = ctrl_rc.borrow_mut();
            let def_prof = get_builtin_profiles().into_iter().next().unwrap();
            c.settings.last_profile_name = def_prof.name.clone();
            c.save_settings_synced();
            c.populate_profile_combo(&ui, Some(&def_prof.name));
            c.load_encoding_config(&ui, &def_prof.config, true);
            c.rebuild_command(&ui);
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl_rc = ctrl.clone();
        st.on_reload_current_profile(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let idx = ui.global::<AppState>().get_selected_profile_idx();
            let mut c = ctrl_rc.borrow_mut();
            if let Some(prof) = c.current_profile(idx).cloned() {
                c.load_encoding_config(&ui, &prof.config, true);
                c.rebuild_command(&ui);
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        st.on_request_restore_all(move || {
            if let Some(ui) = ui_weak.upgrade() {
                ui.global::<AppState>().set_modal_kind(4);
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl_rc = ctrl.clone();
        st.on_confirm_restore_all(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut c = ctrl_rc.borrow_mut();
            if let Ok((settings, profiles)) = c.persistence.restore_all_defaults() {
                c.last_normal_width = settings.window_width;
                c.last_normal_height = settings.window_height;
                c.last_normal_x = settings.window_x;
                c.last_normal_y = settings.window_y;
                c.window_maximized = settings.window_maximized;
                c.settings = settings;
                c.profiles = profiles;
                c.apply_settings_to_ui(&ui);
                let name = c.settings.last_profile_name.clone();
                let cfg = c.profiles[0].config.clone();
                c.populate_profile_combo(&ui, Some(&name));
                c.load_encoding_config(&ui, &cfg, true);
                c.suggest_output_path(&ui, false);
                c.rebuild_command(&ui);
                ui.window().set_maximized(false);
                ui.window().set_size(slint::LogicalSize::new(
                    c.settings.window_width as f32,
                    c.settings.window_height as f32,
                ));
            }
            ui.global::<AppState>().set_modal_kind(0);
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl_rc = ctrl.clone();
        st.on_toggle_theme(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut c = ctrl_rc.borrow_mut();
            c.settings.theme = if c.settings.theme == "dark" {
                "light".to_string()
            } else {
                "dark".to_string()
            };
            c.save_settings_synced();
            ui.global::<Theme>().set_dark(c.settings.theme == "dark");
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl_rc = ctrl.clone();
        st.on_open_settings(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let c = ctrl_rc.borrow();
            let st_g = ui.global::<AppState>();
            st_g.set_dlg_ffmpeg_path(c.settings.ffmpeg_path.clone().into());
            st_g.set_dlg_ffprobe_path(c.settings.ffprobe_path.clone().into());
            st_g.set_dlg_verify_status("Click Verify to check versions.".into());
            st_g.set_dlg_theme_idx(if c.settings.theme == "light" { 1 } else { 0 });
            st_g.set_dlg_shell_idx(find_key_idx(SHELL_KEYS, &c.settings.shell_style));
            st_g.set_dlg_multiline(c.settings.multiline_command);
            st_g.set_dlg_break_command(c.settings.break_command);
            st_g.set_dlg_suffix(c.settings.default_output_suffix.clone().into());
            st_g.set_modal_kind(2);
        });
    }

    {
        let ui_weak = ui.as_weak();
        st.on_browse_ffmpeg_exe(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut dlg = rfd::FileDialog::new();
            if cfg!(windows) {
                dlg = dlg.add_filter("Executables", &["exe"]);
            }
            if let Some(p) = dlg.pick_file() {
                ui.global::<AppState>()
                    .set_dlg_ffmpeg_path(p.to_string_lossy().into_owned().into());
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        st.on_browse_ffprobe_exe(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut dlg = rfd::FileDialog::new();
            if cfg!(windows) {
                dlg = dlg.add_filter("Executables", &["exe"]);
            }
            if let Some(p) = dlg.pick_file() {
                ui.global::<AppState>()
                    .set_dlg_ffprobe_path(p.to_string_lossy().into_owned().into());
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        st.on_verify_binaries(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let st_g = ui.global::<AppState>();
            let (ok_ff, msg_ff) = check_binary_version(&st_g.get_dlg_ffmpeg_path(), "ffmpeg");
            let (ok_fp, msg_fp) = check_binary_version(&st_g.get_dlg_ffprobe_path(), "ffprobe");
            let p1 = if ok_ff { "OK" } else { "MISSING" };
            let p2 = if ok_fp { "OK" } else { "MISSING" };
            st_g.set_dlg_verify_status(format!("[{p1}] {msg_ff}\n[{p2}] {msg_fp}").into());
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl_rc = ctrl.clone();
        st.on_save_settings(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let st_g = ui.global::<AppState>();
            let mut c = ctrl_rc.borrow_mut();
            let ff = st_g.get_dlg_ffmpeg_path().trim().to_string();
            let fp = st_g.get_dlg_ffprobe_path().trim().to_string();
            let suf = st_g.get_dlg_suffix().trim().to_string();
            c.settings.ffmpeg_path = if ff.is_empty() { "ffmpeg".into() } else { ff };
            c.settings.ffprobe_path = if fp.is_empty() { "ffprobe".into() } else { fp };
            c.settings.theme = if st_g.get_dlg_theme_idx() == 1 {
                "light".into()
            } else {
                "dark".into()
            };
            c.settings.shell_style = key_at(SHELL_KEYS, st_g.get_dlg_shell_idx()).to_string();
            c.settings.multiline_command = st_g.get_dlg_multiline();
            c.settings.break_command = st_g.get_dlg_break_command();
            c.settings.default_output_suffix = if suf.is_empty() {
                "_encoded".into()
            } else {
                suf
            };
            c.save_settings_synced();

            c.apply_settings_to_ui(&ui);
            c.suggest_output_path(&ui, false);
            c.rebuild_command(&ui);
            st_g.set_modal_kind(0);
        });
    }

    // --- Video / Scaling / Audio / Filter Callbacks ---
    {
        let ui_weak = ui.as_weak();
        let ctrl_rc = ctrl.clone();
        st.on_video_codec_changed(move |idx| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let codec_key = VIDEO_CODEC_SPECS
                .get(idx.max(0) as usize)
                .map(|v| v.key)
                .unwrap_or("libx264");
            let mut c = ctrl_rc.borrow_mut();
            c.refresh_video_codec_controls(&ui, codec_key, false);
            c.rebuild_command(&ui);
            c.schedule_autosave(ui.as_weak(), ctrl_rc.clone());
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl_rc = ctrl.clone();
        st.on_video_rc_changed(move |_| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut c = ctrl_rc.borrow_mut();
            c.update_video_rc_visibility(&ui);
            c.rebuild_command(&ui);
            c.schedule_autosave(ui.as_weak(), ctrl_rc.clone());
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl_rc = ctrl.clone();
        st.on_vlib_deblock_changed(move |idx| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let st_g = ui.global::<AppState>();
            let mut c = ctrl_rc.borrow_mut();
            let key = c
                .vlib_deblock_keys
                .get(idx.max(0) as usize)
                .map(String::as_str)
                .unwrap_or("");
            st_g.set_vlib_show_deblock_offsets(key == "custom");
            c.rebuild_command(&ui);
            c.schedule_autosave(ui.as_weak(), ctrl_rc.clone());
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl_rc = ctrl.clone();
        st.on_scale_preset_changed(move |idx| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let st_g = ui.global::<AppState>();
            let preset_key = key_at(SCALE_PRESET_KEYS, idx);
            st_g.set_scale_show_details(preset_key != "source");
            let mut c = ctrl_rc.borrow_mut();
            if preset_pixels(preset_key).is_some() {
                c.apply_scale_preset_dimensions(&ui, preset_key);
            } else if preset_key == "custom" && st_g.get_scale_lock_ar() {
                let (src_w, src_h) = c.source_dimensions();
                if c.scale_driver == "width" {
                    st_g.set_scale_h(compute_even_aspect_dimension(
                        st_g.get_scale_w(),
                        src_w,
                        src_h,
                        "width",
                    ));
                } else {
                    st_g.set_scale_w(compute_even_aspect_dimension(
                        st_g.get_scale_h(),
                        src_w,
                        src_h,
                        "height",
                    ));
                }
            }
            c.update_scale_summary(&ui);
            c.rebuild_command(&ui);
            c.schedule_autosave(ui.as_weak(), ctrl_rc.clone());
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl_rc = ctrl.clone();
        st.on_scale_w_changed(move |val| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let st_g = ui.global::<AppState>();
            st_g.set_scale_preset_idx(find_key_idx(SCALE_PRESET_KEYS, "custom"));
            let mut c = ctrl_rc.borrow_mut();
            if st_g.get_scale_lock_ar() {
                c.scale_driver = "width".to_string();
                c.last_locked_driver = "width".to_string();
                let (src_w, src_h) = c.source_dimensions();
                st_g.set_scale_h(compute_even_aspect_dimension(val, src_w, src_h, "width"));
            } else {
                c.scale_driver = "exact".to_string();
            }
            c.update_scale_summary(&ui);
            c.rebuild_command(&ui);
            c.schedule_autosave(ui.as_weak(), ctrl_rc.clone());
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl_rc = ctrl.clone();
        st.on_scale_h_changed(move |val| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let st_g = ui.global::<AppState>();
            st_g.set_scale_preset_idx(find_key_idx(SCALE_PRESET_KEYS, "custom"));
            let mut c = ctrl_rc.borrow_mut();
            if st_g.get_scale_lock_ar() {
                c.scale_driver = "height".to_string();
                c.last_locked_driver = "height".to_string();
                let (src_w, src_h) = c.source_dimensions();
                st_g.set_scale_w(compute_even_aspect_dimension(val, src_w, src_h, "height"));
            } else {
                c.scale_driver = "exact".to_string();
            }
            c.update_scale_summary(&ui);
            c.rebuild_command(&ui);
            c.schedule_autosave(ui.as_weak(), ctrl_rc.clone());
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl_rc = ctrl.clone();
        st.on_scale_lock_ar_toggled(move |checked| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let st_g = ui.global::<AppState>();
            let mut c = ctrl_rc.borrow_mut();
            if checked {
                c.scale_driver = if c.last_locked_driver.is_empty() {
                    "height".to_string()
                } else {
                    c.last_locked_driver.clone()
                };
                let (src_w, src_h) = c.source_dimensions();
                if c.scale_driver == "width" {
                    st_g.set_scale_h(compute_even_aspect_dimension(
                        st_g.get_scale_w(),
                        src_w,
                        src_h,
                        "width",
                    ));
                } else {
                    st_g.set_scale_w(compute_even_aspect_dimension(
                        st_g.get_scale_h(),
                        src_w,
                        src_h,
                        "height",
                    ));
                }
            } else {
                c.scale_driver = "exact".to_string();
                st_g.set_scale_preset_idx(find_key_idx(SCALE_PRESET_KEYS, "custom"));
            }
            c.update_scale_summary(&ui);
            c.rebuild_command(&ui);
            c.schedule_autosave(ui.as_weak(), ctrl_rc.clone());
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl_rc = ctrl.clone();
        st.on_audio_codec_changed(move |idx| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let codec_key = AUDIO_CODEC_SPECS
                .get(idx.max(0) as usize)
                .map(|a| a.key)
                .unwrap_or("aac");
            let mut c = ctrl_rc.borrow_mut();
            c.refresh_audio_codec_controls(&ui, codec_key, true);
            c.rebuild_command(&ui);
            c.schedule_autosave(ui.as_weak(), ctrl_rc.clone());
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl_rc = ctrl.clone();
        st.on_audio_rc_changed(move |_| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut c = ctrl_rc.borrow_mut();
            c.update_audio_rc_visibility(&ui);
            c.rebuild_command(&ui);
            c.schedule_autosave(ui.as_weak(), ctrl_rc.clone());
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl_rc = ctrl.clone();
        st.on_browse_subtitle_file(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            if let Some(path) = rfd::FileDialog::new()
                .add_filter("Subtitle Files", &["srt", "ass", "ssa", "vtt"])
                .pick_file()
            {
                ui.global::<AppState>()
                    .set_sub_burn_path(path.to_string_lossy().into_owned().into());
                let c = ctrl_rc.borrow();
                c.rebuild_command(&ui);
                drop(c);
                ctrl_rc
                    .borrow_mut()
                    .schedule_autosave(ui.as_weak(), ctrl_rc.clone());
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl_rc = ctrl.clone();
        st.on_fill_trim_duration(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let dur_opt = {
                let c = ctrl_rc.borrow();
                if c.probe_duration_display.is_empty() {
                    None
                } else {
                    Some(c.probe_duration_display.clone())
                }
            };
            if let Some(dur) = dur_opt {
                ui.global::<AppState>().set_trim_end(dur.into());
                ctrl_rc.borrow().rebuild_command(&ui);
                ctrl_rc
                    .borrow_mut()
                    .schedule_autosave(ui.as_weak(), ctrl_rc.clone());
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl_rc = ctrl.clone();
        st.on_config_changed(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut c = ctrl_rc.borrow_mut();
            c.update_scale_summary(&ui);
            c.rebuild_command(&ui);
            c.schedule_autosave(ui.as_weak(), ctrl_rc.clone());
        });
    }

    // --- Command Dock Callbacks ---
    {
        let ui_weak = ui.as_weak();
        let ctrl_rc = ctrl.clone();
        st.on_shell_changed(move |idx| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut c = ctrl_rc.borrow_mut();
            c.settings.shell_style = key_at(SHELL_KEYS, idx).to_string();
            c.save_settings_synced();
            c.rebuild_command(&ui);
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl_rc = ctrl.clone();
        st.on_multiline_changed(move |checked| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut c = ctrl_rc.borrow_mut();
            c.settings.multiline_command = checked;
            c.save_settings_synced();
            c.rebuild_command(&ui);
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl_rc = ctrl.clone();
        st.on_break_command_changed(move |checked| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut c = ctrl_rc.borrow_mut();
            c.settings.break_command = checked;
            c.save_settings_synced();
            c.rebuild_command(&ui);
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl_rc = ctrl.clone();
        st.on_copy_command(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let st_g = ui.global::<AppState>();
            let cmd = st_g.get_generated_command().trim().to_string();
            if cmd.is_empty() {
                return;
            }
            match arboard::Clipboard::new().and_then(|mut cb| cb.set_text(cmd)) {
                Ok(()) => {
                    st_g.set_copy_button_text("Copied!".into());
                    let ui_w = ui.as_weak();
                    ctrl_rc.borrow().copy_timer.start(
                        TimerMode::SingleShot,
                        Duration::from_millis(1600),
                        move || {
                            if let Some(u) = ui_w.upgrade() {
                                u.global::<AppState>()
                                    .set_copy_button_text("Copy Command".into());
                            }
                        },
                    );
                }
                Err(e) => {
                    st_g.set_banner_level(2);
                    st_g.set_banner_text(format!("[ERROR] Clipboard error: {e}").into());
                    st_g.set_banner_visible(true);
                }
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        st.on_export_script(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let st_g = ui.global::<AppState>();
            let cmd = st_g.get_generated_command().trim().to_string();
            if cmd.is_empty() {
                return;
            }
            let shell = key_at(SHELL_KEYS, st_g.get_shell_idx());
            let is_batch = st_g.get_is_batch_mode();
            let skip_existing = key_at(OVERWRITE_KEYS, st_g.get_overwrite_idx()) == "skip";
            let (ext, body) = match shell {
                "bash" => {
                    let strict = if is_batch && skip_existing {
                        "set -uo pipefail"
                    } else {
                        "set -euo pipefail"
                    };
                    ("sh", format!("#!/usr/bin/env bash\n{strict}\n\n{cmd}\n"))
                }
                "cmd" => ("bat", format!("@echo off\r\n{cmd}\r\n")),
                _ => (
                    "ps1",
                    format!("$ErrorActionPreference = 'Stop'\r\n{cmd}\r\n"),
                ),
            };
            let default_name = if is_batch {
                format!("batch_encode.{ext}")
            } else {
                format!("encode.{ext}")
            };
            if let Some(path) = rfd::FileDialog::new()
                .add_filter("Script", &[ext])
                .set_file_name(default_name)
                .save_file()
            {
                match std::fs::write(&path, body) {
                    Ok(()) => {
                        if shell == "bash" {
                            #[cfg(unix)]
                            {
                                use std::os::unix::fs::PermissionsExt;
                                let _ = std::fs::set_permissions(
                                    &path,
                                    std::fs::Permissions::from_mode(0o755),
                                );
                            }
                        }
                    }
                    Err(e) => {
                        st_g.set_banner_level(2);
                        st_g.set_banner_text(format!("[ERROR] Failed to save script: {e}").into());
                        st_g.set_banner_visible(true);
                    }
                }
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        st.on_run_in_runner(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let st_g = ui.global::<AppState>();
            let cmd = st_g.get_generated_command().trim().to_string();
            if cmd.is_empty() {
                return;
            }

            let Some(runner_bin) = resolve_runner_executable() else {
                st_g.set_banner_level(2);
                st_g.set_banner_text(
                    "[ERROR] FFsake Runner executable (ffsake-runner) was not found alongside FFsake or on PATH.".into(),
                );
                st_g.set_banner_visible(true);
                return;
            };

            let stamp = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos();
            let handoff_path = std::env::temp_dir()
                .join(format!("ffsake_handoff_{}_{stamp}.txt", std::process::id()));
            if let Err(e) = std::fs::write(&handoff_path, &cmd) {
                st_g.set_banner_level(2);
                st_g.set_banner_text(
                    format!("[ERROR] Failed to stage commands for Runner: {e}").into(),
                );
                st_g.set_banner_visible(true);
                return;
            }

            let mut launch = std::process::Command::new(&runner_bin);
            launch
                .arg("--commands-file")
                .arg(&handoff_path)
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null());

            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                const DETACHED_PROCESS: u32 = 0x0000_0008;
                const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
                launch.creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP);
            }

            match launch.spawn() {
                Ok(mut child) => {
                    std::thread::spawn(move || {
                        let _ = child.wait();
                    });
                }
                Err(e) => {
                    let _ = std::fs::remove_file(&handoff_path);
                    st_g.set_banner_level(2);
                    st_g.set_banner_text(
                        format!("[ERROR] Failed to launch FFsake Runner: {e}").into(),
                    );
                    st_g.set_banner_visible(true);
                }
            }
        });
    }

    ui.run()?;
    Ok(())
}

fn resolve_runner_executable() -> Option<std::path::PathBuf> {
    let exe_suffix = std::env::consts::EXE_SUFFIX;
    let candidates = [
        format!("ffsake-runner{exe_suffix}"),
        format!("FFsakeRunner{exe_suffix}"),
        format!("FFsake-Runner{exe_suffix}"),
    ];
    if let Ok(cur_exe) = std::env::current_exe() {
        if let Some(dir) = cur_exe.parent() {
            for name in &candidates {
                let p = dir.join(name);
                if p.is_file() {
                    return Some(p);
                }
            }
        }
    }
    for name in ["ffsake-runner", "FFsakeRunner"] {
        if let Ok(found) = which::which(name) {
            return Some(found);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use slint::platform::software_renderer::{
        MinimalSoftwareWindow, PremultipliedRgbaColor, RepaintBufferType,
    };
    use slint::platform::{
        set_platform, Platform, PointerEventButton, WindowAdapter, WindowEvent as SlintWinEv,
    };
    use std::rc::Rc;

    struct DummyPlatform {
        win: Rc<MinimalSoftwareWindow>,
    }
    impl Platform for DummyPlatform {
        fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, slint::PlatformError> {
            Ok(self.win.clone())
        }
    }

    #[test]
    fn test_fcombo_scale_preset_click_reveals_scaling_controls() {
        let win = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
        win.set_size(slint::PhysicalSize::new(1220, 1100));
        let _ = set_platform(Box::new(DummyPlatform { win: win.clone() }));

        let tmp_dir =
            std::env::temp_dir().join(format!("ffsake_ui_scale_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp_dir);

        let ui = MainWindow::new().unwrap();
        let persistence = PersistenceManager::new(Some(tmp_dir.clone()));
        let mut c = AppController::new(persistence);
        c.populate_static_models(&ui);
        c.apply_settings_to_ui(&ui);
        c.populate_profile_combo(&ui, None);
        c.populate_stream_pickers(&ui, None);
        let cfg = EncodingConfig::default();
        c.load_encoding_config(&ui, &cfg, false);
        c.rebuild_command(&ui);

        let st = ui.global::<AppState>();
        assert_eq!(st.get_scale_preset_idx(), 0);
        assert!(!st.get_scale_show_details());

        let ui_weak = ui.as_weak();
        let ctrl_rc = Rc::new(RefCell::new(c));
        {
            let ui_w = ui_weak.clone();
            let cr = ctrl_rc.clone();
            st.on_scale_preset_changed(move |idx| {
                let Some(ui) = ui_w.upgrade() else { return };
                let st_g = ui.global::<AppState>();
                let preset_key = key_at(SCALE_PRESET_KEYS, idx);
                st_g.set_scale_show_details(preset_key != "source");
                let mut c = cr.borrow_mut();
                if preset_pixels(preset_key).is_some() {
                    c.apply_scale_preset_dimensions(&ui, preset_key);
                }
                c.update_scale_summary(&ui);
                c.rebuild_command(&ui);
            });
        }

        let mut buf1 = vec![PremultipliedRgbaColor::default(); 1220 * 1100];
        win.draw_if_needed(|renderer| {
            renderer.render(&mut buf1, 1220);
        });

        // Open Target Resolution FCombo and click "Custom Dimensions..." (index 7).
        win.dispatch_event(SlintWinEv::PointerMoved {
            position: slint::LogicalPosition::new(750.0, 522.0),
        });
        win.dispatch_event(SlintWinEv::PointerPressed {
            position: slint::LogicalPosition::new(750.0, 522.0),
            button: PointerEventButton::Left,
        });
        win.dispatch_event(SlintWinEv::PointerReleased {
            position: slint::LogicalPosition::new(750.0, 522.0),
            button: PointerEventButton::Left,
        });
        let mut tmp = vec![PremultipliedRgbaColor::default(); 1220 * 1100];
        win.draw_if_needed(|renderer| {
            renderer.render(&mut tmp, 1220);
        });

        win.dispatch_event(SlintWinEv::PointerMoved {
            position: slint::LogicalPosition::new(750.0, 770.0),
        });
        win.dispatch_event(SlintWinEv::PointerPressed {
            position: slint::LogicalPosition::new(750.0, 770.0),
            button: PointerEventButton::Left,
        });
        win.dispatch_event(SlintWinEv::PointerReleased {
            position: slint::LogicalPosition::new(750.0, 770.0),
            button: PointerEventButton::Left,
        });

        assert_eq!(st.get_scale_preset_idx(), 7);
        assert!(
            st.get_scale_show_details(),
            "Selecting Custom Dimensions must invoke scale_preset_changed and show scaling controls"
        );
        assert!(st.get_generated_command().contains("-vf "));

        let mut buf2 = vec![PremultipliedRgbaColor::default(); 1220 * 1100];
        win.draw_if_needed(|renderer| {
            renderer.render(&mut buf2, 1220);
        });

        // Verify pixels in the newly expanded controls region (y=555..730) actually rendered.
        let mut detail_diff = 0usize;
        for y in 555..730 {
            for x in 380..1150 {
                let p1 = buf1[y * 1220 + x];
                let p2 = buf2[y * 1220 + x];
                if (p1.red, p1.green, p1.blue) != (p2.red, p2.green, p2.blue) {
                    detail_diff += 1;
                }
            }
        }
        assert!(
            detail_diff > 1000,
            "Expanded resolution/scaling rows should render visibly (diff pixels={detail_diff})"
        );

        let _ = std::fs::remove_dir_all(&tmp_dir);
    }
}
