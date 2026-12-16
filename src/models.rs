use serde::{Deserialize, Serialize};
use std::collections::HashMap;

pub fn default_shell_style() -> String {
    if cfg!(windows) {
        "powershell".to_string()
    } else {
        "bash".to_string()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct StreamInfo {
    pub index: i32,
    pub codec_type: String,
    pub codec_name: String,
    pub codec_long_name: String,
    pub profile: String,
    pub width: i32,
    pub height: i32,
    pub pix_fmt: String,
    pub r_frame_rate: String,
    pub avg_frame_rate: String,
    pub bit_rate: i64,
    pub sample_rate: i32,
    pub channels: i32,
    pub channel_layout: String,
    pub language: String,
    pub title: String,
    pub disposition_default: bool,
    pub disposition_forced: bool,
    pub duration: f64,
}

impl StreamInfo {
    pub fn fps_float(&self) -> Option<f64> {
        let raw = if !self.avg_frame_rate.is_empty() && self.avg_frame_rate != "0/0" {
            &self.avg_frame_rate
        } else {
            &self.r_frame_rate
        };
        if raw.is_empty() || raw == "0/0" {
            return None;
        }
        if let Some((num_s, den_s)) = raw.split_once('/') {
            let num: f64 = num_s.parse().ok()?;
            let den: f64 = den_s.parse().ok()?;
            if den != 0.0 {
                Some(num / den)
            } else {
                None
            }
        } else {
            raw.parse::<f64>().ok()
        }
    }

    pub fn fps_display(&self) -> String {
        match self.fps_float() {
            Some(fps) if fps > 0.0 => {
                if (fps - fps.round()).abs() < 0.01 {
                    format!("{} fps", fps.round() as i64)
                } else {
                    let s = format!("{fps:.3}");
                    let trimmed = s.trim_end_matches('0').trim_end_matches('.');
                    format!("{trimmed} fps")
                }
            }
            _ => "-".to_string(),
        }
    }

    pub fn summary_text(&self) -> String {
        let lang = if self.language.is_empty() {
            String::new()
        } else {
            format!(" [{}]", self.language)
        };
        match self.codec_type.as_str() {
            "video" => {
                let mut parts = vec![if self.codec_name.is_empty() {
                    "VIDEO".to_string()
                } else {
                    self.codec_name.to_uppercase()
                }];
                if self.width > 0 && self.height > 0 {
                    parts.push(format!("{}x{}", self.width, self.height));
                }
                let fps = self.fps_display();
                if fps != "-" {
                    parts.push(fps);
                }
                if !self.pix_fmt.is_empty() {
                    parts.push(self.pix_fmt.clone());
                }
                if self.bit_rate > 0 {
                    parts.push(format!("{} kb/s", self.bit_rate / 1000));
                }
                format!("#{}{lang} {}", self.index, parts.join(" · "))
            }
            "audio" => {
                let mut parts = vec![if self.codec_name.is_empty() {
                    "AUDIO".to_string()
                } else {
                    self.codec_name.to_uppercase()
                }];
                if !self.channel_layout.is_empty() {
                    parts.push(self.channel_layout.clone());
                } else if self.channels > 0 {
                    parts.push(format!("{}ch", self.channels));
                }
                if self.sample_rate > 0 {
                    parts.push(format!("{} Hz", self.sample_rate));
                }
                if self.bit_rate > 0 {
                    parts.push(format!("{} kb/s", self.bit_rate / 1000));
                }
                format!("#{}{lang} {}", self.index, parts.join(" · "))
            }
            "subtitle" => {
                let mut parts = vec![if self.codec_name.is_empty() {
                    "SUB".to_string()
                } else {
                    self.codec_name.to_uppercase()
                }];
                if !self.title.is_empty() {
                    parts.push(self.title.clone());
                }
                if self.disposition_forced {
                    parts.push("forced".to_string());
                }
                format!("#{}{lang} {}", self.index, parts.join(" · "))
            }
            other => format!("#{}{lang} {other}: {}", self.index, self.codec_name),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ProbeResult {
    pub file_path: String,
    pub format_name: String,
    pub format_long_name: String,
    pub duration: f64,
    pub size_bytes: u64,
    pub bit_rate: i64,
    pub streams: Vec<StreamInfo>,
    pub chapters_count: usize,
    pub format_tags: HashMap<String, String>,
}

impl ProbeResult {
    pub fn video_streams(&self) -> Vec<&StreamInfo> {
        self.streams
            .iter()
            .filter(|s| s.codec_type == "video")
            .collect()
    }

    pub fn audio_streams(&self) -> Vec<&StreamInfo> {
        self.streams
            .iter()
            .filter(|s| s.codec_type == "audio")
            .collect()
    }

    pub fn subtitle_streams(&self) -> Vec<&StreamInfo> {
        self.streams
            .iter()
            .filter(|s| s.codec_type == "subtitle")
            .collect()
    }

    pub fn primary_video(&self) -> Option<&StreamInfo> {
        self.streams.iter().find(|s| s.codec_type == "video")
    }

    pub fn primary_audio(&self) -> Option<&StreamInfo> {
        self.streams.iter().find(|s| s.codec_type == "audio")
    }

    pub fn duration_display(&self) -> String {
        if self.duration <= 0.0 {
            return "-".to_string();
        }
        let total_ms = (self.duration * 1000.0).round() as u64;
        let hours = total_ms / 3_600_000;
        let rem = total_ms % 3_600_000;
        let minutes = rem / 60_000;
        let rem = rem % 60_000;
        let seconds = rem / 1000;
        let centis = (rem % 1000) / 10;
        if hours > 0 {
            format!("{hours:02}:{minutes:02}:{seconds:02}.{centis:02}")
        } else {
            format!("{minutes:02}:{seconds:02}.{centis:02}")
        }
    }

    pub fn size_display(&self) -> String {
        if self.size_bytes == 0 {
            return "-".to_string();
        }
        let mut size = self.size_bytes as f64;
        for unit in ["B", "KB", "MB", "GB", "TB"] {
            if size < 1024.0 || unit == "TB" {
                return if unit == "B" {
                    format!("{} B", self.size_bytes)
                } else {
                    format!("{size:.2} {unit}")
                };
            }
            size /= 1024.0;
        }
        format!("{} B", self.size_bytes)
    }

    pub fn bitrate_display(&self) -> String {
        if self.bit_rate <= 0 {
            return "-".to_string();
        }
        if self.bit_rate >= 1_000_000 {
            format!("{:.2} Mb/s", self.bit_rate as f64 / 1_000_000.0)
        } else {
            format!("{} kb/s", self.bit_rate / 1000)
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct VideoConfig {
    pub mode: String,
    pub codec: String,
    pub rate_control: String,
    pub crf: i32,
    pub bitrate_kbps: i32,
    pub maxrate_kbps: i32,
    pub bufsize_kbps: i32,
    pub preset: String,
    pub tune: String,
    pub profile: String,
    pub level: String,
    pub pix_fmt: String,
    pub fps: String,
    pub gop_size: i32,
    pub hevc_hvc1_tag: bool,
    pub two_pass: bool,
    // Codec library tuning & parameter overrides ("" / -1 = Auto)
    pub sao_mode: String,
    pub deblock_mode: String,
    pub deblock_alpha: i32,
    pub deblock_beta: i32,
    pub aq_mode: String,
    pub aq_strength: String,
    pub psy_rd: String,
    pub psy_rdoq: String,
    pub loop_cdef: String,
    pub loop_restoration: String,
    pub bframes: i32,
    pub ref_frames: i32,
    pub lookahead: i32,
    pub film_grain: i32,
    pub codec_params: String,
}

impl Default for VideoConfig {
    fn default() -> Self {
        Self {
            mode: "encode".to_string(),
            codec: "libx264".to_string(),
            rate_control: "crf".to_string(),
            crf: 20,
            bitrate_kbps: 5000,
            maxrate_kbps: 0,
            bufsize_kbps: 0,
            preset: "medium".to_string(),
            tune: String::new(),
            profile: String::new(),
            level: String::new(),
            pix_fmt: "yuv420p".to_string(),
            fps: String::new(),
            gop_size: 0,
            hevc_hvc1_tag: true,
            two_pass: false,
            sao_mode: String::new(),
            deblock_mode: String::new(),
            deblock_alpha: 0,
            deblock_beta: 0,
            aq_mode: String::new(),
            aq_strength: String::new(),
            psy_rd: String::new(),
            psy_rdoq: String::new(),
            loop_cdef: String::new(),
            loop_restoration: String::new(),
            bframes: -1,
            ref_frames: -1,
            lookahead: -1,
            film_grain: -1,
            codec_params: String::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct AudioConfig {
    pub mode: String,
    pub codec: String,
    pub rate_control: String,
    pub bitrate_kbps: i32,
    pub vbr_quality: i32,
    pub sample_rate: String,
    pub channels: String,
    pub volume_db: f64,
    pub loudnorm: bool,
}

impl Default for AudioConfig {
    fn default() -> Self {
        Self {
            mode: "encode".to_string(),
            codec: "aac".to_string(),
            rate_control: "cbr".to_string(),
            bitrate_kbps: 192,
            vbr_quality: 4,
            sample_rate: String::new(),
            channels: String::new(),
            volume_db: 0.0,
            loudnorm: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct FilterConfig {
    pub deinterlace: String,
    pub scale_preset: String,
    pub scale_driver: String,
    pub scale_policy: String,
    pub scale_width: String,
    pub scale_height: String,
    pub scale_algo: String,
    pub crop_enabled: bool,
    pub crop_w: String,
    pub crop_h: String,
    pub crop_x: String,
    pub crop_y: String,
    pub rotate: String,
    pub hflip: bool,
    pub vflip: bool,
    pub denoise: String,
    pub sharpen: bool,
    pub eq_enabled: bool,
    pub brightness: f64,
    pub contrast: f64,
    pub saturation: f64,
    pub subtitle_mode: String,
    pub subtitle_burn_path: String,
}

impl Default for FilterConfig {
    fn default() -> Self {
        Self {
            deinterlace: "none".to_string(),
            scale_preset: "source".to_string(),
            scale_driver: "height".to_string(),
            scale_policy: "always".to_string(),
            scale_width: String::new(),
            scale_height: String::new(),
            scale_algo: "lanczos".to_string(),
            crop_enabled: false,
            crop_w: String::new(),
            crop_h: String::new(),
            crop_x: String::new(),
            crop_y: String::new(),
            rotate: "none".to_string(),
            hflip: false,
            vflip: false,
            denoise: "none".to_string(),
            sharpen: false,
            eq_enabled: false,
            brightness: 0.0,
            contrast: 1.0,
            saturation: 1.0,
            subtitle_mode: "copy".to_string(),
            subtitle_burn_path: String::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct TrimMuxConfig {
    pub trim_enabled: bool,
    pub start_time: String,
    pub end_time: String,
    pub seek_mode: String,
    pub map_mode: String,
    pub selected_video_stream: i32,
    pub selected_audio_stream: i32,
    pub selected_subtitle_stream: i32,
    pub faststart: bool,
    pub strip_metadata: bool,
    pub copy_chapters: bool,
    pub meta_title: String,
    pub meta_artist: String,
    pub meta_comment: String,
    pub overwrite: String,
}

impl Default for TrimMuxConfig {
    fn default() -> Self {
        Self {
            trim_enabled: false,
            start_time: String::new(),
            end_time: String::new(),
            seek_mode: "fast".to_string(),
            map_mode: "default".to_string(),
            selected_video_stream: 0,
            selected_audio_stream: 0,
            selected_subtitle_stream: -1,
            faststart: true,
            strip_metadata: false,
            copy_chapters: true,
            meta_title: String::new(),
            meta_artist: String::new(),
            meta_comment: String::new(),
            overwrite: "overwrite".to_string(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct AdvancedConfig {
    pub hwaccel: String,
    pub threads: i32,
    pub loglevel: String,
    pub hide_banner: bool,
    pub extra_input_flags: String,
    pub extra_output_flags: String,
}

impl Default for AdvancedConfig {
    fn default() -> Self {
        Self {
            hwaccel: "none".to_string(),
            threads: 0,
            loglevel: "info".to_string(),
            hide_banner: true,
            extra_input_flags: String::new(),
            extra_output_flags: String::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct EncodingConfig {
    pub input_path: String,
    pub output_path: String,
    pub container: String,
    pub video: VideoConfig,
    pub audio: AudioConfig,
    pub filters: FilterConfig,
    pub trim_mux: TrimMuxConfig,
    pub advanced: AdvancedConfig,
}

impl Default for EncodingConfig {
    fn default() -> Self {
        Self {
            input_path: String::new(),
            output_path: String::new(),
            container: "mp4".to_string(),
            video: VideoConfig::default(),
            audio: AudioConfig::default(),
            filters: FilterConfig::default(),
            trim_mux: TrimMuxConfig::default(),
            advanced: AdvancedConfig::default(),
        }
    }
}

impl EncodingConfig {
    pub fn without_paths(&self) -> Self {
        let mut copy = self.clone();
        copy.input_path.clear();
        copy.output_path.clear();
        copy
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Profile {
    pub name: String,
    pub description: String,
    pub config: EncodingConfig,
    pub builtin: bool,
}

impl Default for Profile {
    fn default() -> Self {
        Self {
            name: "Custom".to_string(),
            description: String::new(),
            config: EncodingConfig::default(),
            builtin: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppSettings {
    pub theme: String,
    pub shell_style: String,
    pub multiline_command: bool,
    pub break_command: bool,
    pub ffmpeg_path: String,
    pub ffprobe_path: String,
    pub default_output_suffix: String,
    pub last_profile_name: String,
    pub recent_files: Vec<String>,
    pub window_width: i32,
    pub window_height: i32,
    pub window_x: Option<i32>,
    pub window_y: Option<i32>,
    pub window_maximized: bool,
    pub last_config: Option<EncodingConfig>,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            theme: "dark".to_string(),
            shell_style: default_shell_style(),
            multiline_command: true,
            break_command: false,
            ffmpeg_path: "ffmpeg".to_string(),
            ffprobe_path: "ffprobe".to_string(),
            default_output_suffix: "_encoded".to_string(),
            last_profile_name: "Balanced H.264 (MP4)".to_string(),
            recent_files: Vec::new(),
            window_width: 1280,
            window_height: 800,
            window_x: None,
            window_y: None,
            window_maximized: false,
            last_config: None,
        }
    }
}

impl AppSettings {
    pub fn normalized(mut self) -> Self {
        if self.theme != "dark" && self.theme != "light" {
            self.theme = "dark".to_string();
        }
        if !matches!(self.shell_style.as_str(), "powershell" | "cmd" | "bash") {
            self.shell_style = default_shell_style();
        }
        if self.ffmpeg_path.trim().is_empty() {
            self.ffmpeg_path = "ffmpeg".to_string();
        }
        if self.ffprobe_path.trim().is_empty() {
            self.ffprobe_path = "ffprobe".to_string();
        }
        if self.default_output_suffix.trim().is_empty() {
            self.default_output_suffix = "_encoded".to_string();
        }
        self.window_width = self.window_width.max(880);
        self.window_height = self.window_height.max(580);
        let valid_coord = |c: Option<i32>| c.filter(|&v| v > -16000 && v < 32000);
        self.window_x = valid_coord(self.window_x);
        self.window_y = valid_coord(self.window_y);
        self
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct RunnerSettings {
    pub theme: String,
    pub ffmpeg_path: String,
    pub ffprobe_path: String,
    pub auto_scroll: bool,
    pub cpu_limit_mode: String, // "all" | "count" | "custom"
    pub cpu_thread_count: i32,
    pub cpu_prefer_physical: bool,
    pub cpu_custom_cores: Vec<usize>,
    pub window_width: i32,
    pub window_height: i32,
    pub window_x: Option<i32>,
    pub window_y: Option<i32>,
    pub window_maximized: bool,
}

impl Default for RunnerSettings {
    fn default() -> Self {
        let total = std::thread::available_parallelism()
            .map(|n| n.get() as i32)
            .unwrap_or(4);
        Self {
            theme: "dark".to_string(),
            ffmpeg_path: "ffmpeg".to_string(),
            ffprobe_path: "ffprobe".to_string(),
            auto_scroll: true,
            cpu_limit_mode: "all".to_string(),
            cpu_thread_count: (total / 2).max(1),
            cpu_prefer_physical: true,
            cpu_custom_cores: Vec::new(),
            window_width: 1120,
            window_height: 760,
            window_x: None,
            window_y: None,
            window_maximized: false,
        }
    }
}

impl RunnerSettings {
    pub fn normalized(mut self) -> Self {
        if self.theme != "dark" && self.theme != "light" {
            self.theme = "dark".to_string();
        }
        if self.ffmpeg_path.trim().is_empty() {
            self.ffmpeg_path = "ffmpeg".to_string();
        }
        if self.ffprobe_path.trim().is_empty() {
            self.ffprobe_path = "ffprobe".to_string();
        }
        if !matches!(self.cpu_limit_mode.as_str(), "all" | "count" | "custom") {
            self.cpu_limit_mode = "all".to_string();
        }
        if cfg!(target_os = "macos") && self.cpu_limit_mode == "custom" {
            self.cpu_limit_mode = "count".to_string();
        }
        self.cpu_thread_count = self.cpu_thread_count.max(1);
        self.window_width = self.window_width.max(760);
        self.window_height = self.window_height.max(540);
        let valid_coord = |c: Option<i32>| c.filter(|&v| v > -16000 && v < 32000);
        self.window_x = valid_coord(self.window_x);
        self.window_y = valid_coord(self.window_y);
        self
    }
}
