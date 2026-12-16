use crate::models::{EncodingConfig, ProbeResult};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShellStyle {
    PowerShell,
    Cmd,
    Bash,
}

impl ShellStyle {
    pub fn from_key(s: &str) -> Self {
        match s {
            "cmd" => Self::Cmd,
            "bash" => Self::Bash,
            _ => Self::PowerShell,
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::PowerShell => "powershell",
            Self::Cmd => "cmd",
            Self::Bash => "bash",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MessageLevel {
    Error,
    Warning,
    Info,
}

impl MessageLevel {
    pub fn tag(&self) -> &'static str {
        match self {
            Self::Error => "ERROR",
            Self::Warning => "WARNING",
            Self::Info => "INFO",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ValidationMessage {
    pub level: MessageLevel,
    pub message: String,
}

impl ValidationMessage {
    fn new(level: MessageLevel, msg: impl Into<String>) -> Self {
        Self {
            level,
            message: msg.into(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct BuildResult {
    pub commands: Vec<Vec<String>>,
    pub formatted_command: String,
    pub messages: Vec<ValidationMessage>,
}

impl BuildResult {
    pub fn has_errors(&self) -> bool {
        self.messages.iter().any(|m| m.level == MessageLevel::Error)
    }
}

pub struct ContainerSpec {
    pub key: &'static str,
    pub label: &'static str,
    pub ext: &'static str,
    pub audio_only: bool,
    pub faststart: bool,
    pub video_codecs: &'static [&'static str],
    pub audio_codecs: &'static [&'static str],
}

pub const CONTAINER_SPECS: &[ContainerSpec] = &[
    ContainerSpec {
        key: "mp4",
        label: "MP4 (.mp4)",
        ext: ".mp4",
        audio_only: false,
        faststart: true,
        video_codecs: &[
            "libx264",
            "libx265",
            "libsvtav1",
            "libaom-av1",
            "h264_nvenc",
            "hevc_nvenc",
            "av1_nvenc",
            "h264_qsv",
            "hevc_qsv",
            "h264_amf",
            "hevc_amf",
            "copy",
        ],
        audio_codecs: &[
            "aac",
            "libmp3lame",
            "ac3",
            "eac3",
            "libopus",
            "flac",
            "alac",
            "copy",
        ],
    },
    ContainerSpec {
        key: "mkv",
        label: "Matroska (.mkv)",
        ext: ".mkv",
        audio_only: false,
        faststart: false,
        video_codecs: &[
            "libx264",
            "libx265",
            "libsvtav1",
            "libaom-av1",
            "libvpx-vp9",
            "h264_nvenc",
            "hevc_nvenc",
            "av1_nvenc",
            "h264_qsv",
            "hevc_qsv",
            "h264_amf",
            "hevc_amf",
            "prores_ks",
            "ffv1",
            "copy",
        ],
        audio_codecs: &[
            "aac",
            "libopus",
            "libmp3lame",
            "flac",
            "ac3",
            "eac3",
            "libvorbis",
            "pcm_s16le",
            "alac",
            "copy",
        ],
    },
    ContainerSpec {
        key: "webm",
        label: "WebM (.webm)",
        ext: ".webm",
        audio_only: false,
        faststart: false,
        video_codecs: &["libvpx-vp9", "libaom-av1", "libsvtav1", "av1_nvenc", "copy"],
        audio_codecs: &["libopus", "libvorbis", "copy"],
    },
    ContainerSpec {
        key: "mov",
        label: "QuickTime (.mov)",
        ext: ".mov",
        audio_only: false,
        faststart: true,
        video_codecs: &[
            "libx264",
            "libx265",
            "prores_ks",
            "h264_nvenc",
            "hevc_nvenc",
            "h264_qsv",
            "hevc_qsv",
            "h264_amf",
            "hevc_amf",
            "copy",
        ],
        audio_codecs: &["aac", "pcm_s16le", "alac", "libmp3lame", "ac3", "copy"],
    },
    ContainerSpec {
        key: "avi",
        label: "AVI (.avi)",
        ext: ".avi",
        audio_only: false,
        faststart: false,
        video_codecs: &["libx264", "ffv1", "copy"],
        audio_codecs: &["libmp3lame", "ac3", "pcm_s16le", "copy"],
    },
    ContainerSpec {
        key: "gif",
        label: "Animated GIF (.gif)",
        ext: ".gif",
        audio_only: false,
        faststart: false,
        video_codecs: &["gif"],
        audio_codecs: &[],
    },
    ContainerSpec {
        key: "mp3",
        label: "MP3 Audio (.mp3)",
        ext: ".mp3",
        audio_only: true,
        faststart: false,
        video_codecs: &[],
        audio_codecs: &["libmp3lame", "copy"],
    },
    ContainerSpec {
        key: "m4a",
        label: "M4A Audio (.m4a)",
        ext: ".m4a",
        audio_only: true,
        faststart: true,
        video_codecs: &[],
        audio_codecs: &["aac", "alac", "copy"],
    },
    ContainerSpec {
        key: "flac",
        label: "FLAC Audio (.flac)",
        ext: ".flac",
        audio_only: true,
        faststart: false,
        video_codecs: &[],
        audio_codecs: &["flac", "copy"],
    },
    ContainerSpec {
        key: "wav",
        label: "WAV Audio (.wav)",
        ext: ".wav",
        audio_only: true,
        faststart: false,
        video_codecs: &[],
        audio_codecs: &["pcm_s16le", "copy"],
    },
    ContainerSpec {
        key: "ogg",
        label: "Ogg Vorbis/Opus (.ogg)",
        ext: ".ogg",
        audio_only: true,
        faststart: false,
        video_codecs: &[],
        audio_codecs: &["libopus", "libvorbis", "flac", "copy"],
    },
];

pub fn find_container_spec(key: &str) -> &'static ContainerSpec {
    CONTAINER_SPECS
        .iter()
        .find(|c| c.key == key)
        .unwrap_or(&CONTAINER_SPECS[0])
}

pub struct VideoCodecSpec {
    pub key: &'static str,
    pub label: &'static str,
    pub rate_controls: &'static [&'static str],
    pub crf_range: (i32, i32, i32),
    pub presets: &'static [&'static str],
    pub default_preset: &'static str,
    pub tunes: &'static [&'static str],
    pub profiles: &'static [&'static str],
    pub levels: &'static [&'static str],
    pub pix_fmts: &'static [&'static str],
    pub supports_2pass: bool,
}

pub const VIDEO_CODEC_SPECS: &[VideoCodecSpec] = &[
    VideoCodecSpec {
        key: "libx264",
        label: "H.264 / AVC (libx264)",
        rate_controls: &["crf", "vbr", "cbr", "lossless"],
        crf_range: (0, 51, 20),
        presets: &[
            "ultrafast",
            "superfast",
            "veryfast",
            "faster",
            "fast",
            "medium",
            "slow",
            "slower",
            "veryslow",
            "placebo",
        ],
        default_preset: "medium",
        tunes: &[
            "",
            "film",
            "animation",
            "grain",
            "stillimage",
            "fastdecode",
            "zerolatency",
        ],
        profiles: &[
            "", "baseline", "main", "high", "high10", "high422", "high444",
        ],
        levels: &["", "3.0", "3.1", "4.0", "4.1", "4.2", "5.0", "5.1", "5.2"],
        pix_fmts: &["", "yuv420p", "yuv422p", "yuv444p", "yuv420p10le"],
        supports_2pass: true,
    },
    VideoCodecSpec {
        key: "libx265",
        label: "H.265 / HEVC (libx265)",
        rate_controls: &["crf", "vbr", "cbr", "lossless"],
        crf_range: (0, 51, 24),
        presets: &[
            "ultrafast",
            "superfast",
            "veryfast",
            "faster",
            "fast",
            "medium",
            "slow",
            "slower",
            "veryslow",
            "placebo",
        ],
        default_preset: "medium",
        tunes: &[
            "",
            "psnr",
            "ssim",
            "grain",
            "fastdecode",
            "zerolatency",
            "animation",
        ],
        profiles: &["", "main", "main10", "main12", "main422-10"],
        levels: &["", "3.0", "3.1", "4.0", "4.1", "5.0", "5.1", "5.2", "6.0"],
        pix_fmts: &["", "yuv420p", "yuv420p10le", "yuv422p10le", "yuv444p10le"],
        supports_2pass: true,
    },
    VideoCodecSpec {
        key: "libsvtav1",
        label: "AV1 (libsvtav1)",
        rate_controls: &["crf", "vbr", "cbr"],
        crf_range: (1, 63, 28),
        presets: &[
            "0", "1", "2", "3", "4", "5", "6", "7", "8", "9", "10", "11", "12", "13",
        ],
        default_preset: "6",
        tunes: &["", "0", "1"],
        profiles: &["", "main"],
        levels: &[],
        pix_fmts: &["", "yuv420p", "yuv420p10le"],
        supports_2pass: false,
    },
    VideoCodecSpec {
        key: "libaom-av1",
        label: "AV1 Reference (libaom-av1)",
        rate_controls: &["crf", "vbr", "cbr"],
        crf_range: (0, 63, 30),
        presets: &["0", "1", "2", "3", "4", "5", "6", "7", "8"],
        default_preset: "4",
        tunes: &["", "psnr", "ssim"],
        profiles: &["", "main", "high"],
        levels: &[],
        pix_fmts: &["", "yuv420p", "yuv420p10le"],
        supports_2pass: true,
    },
    VideoCodecSpec {
        key: "libvpx-vp9",
        label: "VP9 (libvpx-vp9)",
        rate_controls: &["crf", "vbr", "cbr"],
        crf_range: (0, 63, 30),
        presets: &["0", "1", "2", "3", "4", "5"],
        default_preset: "2",
        tunes: &["", "psnr", "ssim"],
        profiles: &["", "0", "1", "2", "3"],
        levels: &[],
        pix_fmts: &["", "yuv420p", "yuv420p10le", "yuva420p"],
        supports_2pass: true,
    },
    VideoCodecSpec {
        key: "h264_nvenc",
        label: "H.264 NVIDIA NVENC (h264_nvenc)",
        rate_controls: &["cq", "qp", "vbr", "cbr", "lossless"],
        crf_range: (0, 51, 21),
        presets: &["p1", "p2", "p3", "p4", "p5", "p6", "p7"],
        default_preset: "p5",
        tunes: &["", "hq", "ll", "ull", "lossless"],
        profiles: &["", "baseline", "main", "high", "high444p"],
        levels: &["", "auto", "4.0", "4.1", "4.2", "5.0", "5.1", "5.2"],
        pix_fmts: &["", "yuv420p", "nv12", "yuv444p"],
        supports_2pass: false,
    },
    VideoCodecSpec {
        key: "hevc_nvenc",
        label: "HEVC NVIDIA NVENC (hevc_nvenc)",
        rate_controls: &["cq", "qp", "vbr", "cbr", "lossless"],
        crf_range: (0, 51, 24),
        presets: &["p1", "p2", "p3", "p4", "p5", "p6", "p7"],
        default_preset: "p5",
        tunes: &["", "hq", "ll", "ull", "lossless"],
        profiles: &["", "main", "main10", "rext"],
        levels: &["", "auto", "4.0", "4.1", "5.0", "5.1", "5.2", "6.0"],
        pix_fmts: &["", "yuv420p", "nv12", "p010le"],
        supports_2pass: false,
    },
    VideoCodecSpec {
        key: "av1_nvenc",
        label: "AV1 NVIDIA NVENC (av1_nvenc)",
        rate_controls: &["cq", "qp", "vbr", "cbr"],
        crf_range: (0, 63, 28),
        presets: &["p1", "p2", "p3", "p4", "p5", "p6", "p7"],
        default_preset: "p5",
        tunes: &["", "hq", "ll", "ull"],
        profiles: &["", "main"],
        levels: &[],
        pix_fmts: &["", "yuv420p", "nv12", "p010le"],
        supports_2pass: false,
    },
    VideoCodecSpec {
        key: "h264_qsv",
        label: "H.264 Intel QSV (h264_qsv)",
        rate_controls: &["cq", "vbr", "cbr"],
        crf_range: (1, 51, 22),
        presets: &[
            "veryfast", "faster", "fast", "medium", "slow", "slower", "veryslow",
        ],
        default_preset: "medium",
        tunes: &[],
        profiles: &["", "baseline", "main", "high"],
        levels: &[],
        pix_fmts: &["", "nv12"],
        supports_2pass: false,
    },
    VideoCodecSpec {
        key: "hevc_qsv",
        label: "HEVC Intel QSV (hevc_qsv)",
        rate_controls: &["cq", "vbr", "cbr"],
        crf_range: (1, 51, 24),
        presets: &[
            "veryfast", "faster", "fast", "medium", "slow", "slower", "veryslow",
        ],
        default_preset: "medium",
        tunes: &[],
        profiles: &["", "main", "main10"],
        levels: &[],
        pix_fmts: &["", "nv12", "p010le"],
        supports_2pass: false,
    },
    VideoCodecSpec {
        key: "h264_amf",
        label: "H.264 AMD AMF (h264_amf)",
        rate_controls: &["cq", "qp", "vbr", "cbr"],
        crf_range: (0, 51, 22),
        presets: &["speed", "balanced", "quality"],
        default_preset: "quality",
        tunes: &[],
        profiles: &["", "main", "high"],
        levels: &[],
        pix_fmts: &["", "nv12", "yuv420p"],
        supports_2pass: false,
    },
    VideoCodecSpec {
        key: "hevc_amf",
        label: "HEVC AMD AMF (hevc_amf)",
        rate_controls: &["cq", "qp", "vbr", "cbr"],
        crf_range: (0, 51, 24),
        presets: &["speed", "balanced", "quality"],
        default_preset: "quality",
        tunes: &[],
        profiles: &["", "main"],
        levels: &[],
        pix_fmts: &["", "nv12", "yuv420p"],
        supports_2pass: false,
    },
    VideoCodecSpec {
        key: "prores_ks",
        label: "Apple ProRes (prores_ks)",
        rate_controls: &[],
        crf_range: (0, 0, 0),
        presets: &[],
        default_preset: "",
        tunes: &[],
        profiles: &["0", "1", "2", "3", "4", "5"],
        levels: &[],
        pix_fmts: &["", "yuv422p10le", "yuv444p10le"],
        supports_2pass: false,
    },
    VideoCodecSpec {
        key: "ffv1",
        label: "FFV1 Lossless Archival (ffv1)",
        rate_controls: &["lossless"],
        crf_range: (0, 0, 0),
        presets: &[],
        default_preset: "",
        tunes: &[],
        profiles: &[],
        levels: &[],
        pix_fmts: &["", "yuv420p", "yuv422p10le", "yuv444p10le", "bgr0"],
        supports_2pass: false,
    },
    VideoCodecSpec {
        key: "gif",
        label: "Animated GIF Palette (gif)",
        rate_controls: &[],
        crf_range: (0, 0, 0),
        presets: &[],
        default_preset: "",
        tunes: &[],
        profiles: &[],
        levels: &[],
        pix_fmts: &[],
        supports_2pass: false,
    },
];

pub fn find_video_codec_spec(key: &str) -> &'static VideoCodecSpec {
    VIDEO_CODEC_SPECS
        .iter()
        .find(|v| v.key == key)
        .unwrap_or(&VIDEO_CODEC_SPECS[0])
}

pub struct AudioCodecSpec {
    pub key: &'static str,
    pub label: &'static str,
    pub supports_vbr: bool,
    pub vbr_range: (i32, i32),
    pub default_bitrate: i32,
}

pub const AUDIO_CODEC_SPECS: &[AudioCodecSpec] = &[
    AudioCodecSpec {
        key: "aac",
        label: "AAC (aac)",
        supports_vbr: true,
        vbr_range: (1, 5),
        default_bitrate: 192,
    },
    AudioCodecSpec {
        key: "libopus",
        label: "Opus (libopus)",
        supports_vbr: true,
        vbr_range: (0, 10),
        default_bitrate: 128,
    },
    AudioCodecSpec {
        key: "libmp3lame",
        label: "MP3 (libmp3lame)",
        supports_vbr: true,
        vbr_range: (0, 9),
        default_bitrate: 192,
    },
    AudioCodecSpec {
        key: "flac",
        label: "FLAC Lossless (flac)",
        supports_vbr: false,
        vbr_range: (0, 0),
        default_bitrate: 0,
    },
    AudioCodecSpec {
        key: "ac3",
        label: "Dolby Digital AC-3 (ac3)",
        supports_vbr: false,
        vbr_range: (0, 0),
        default_bitrate: 384,
    },
    AudioCodecSpec {
        key: "eac3",
        label: "Dolby Digital Plus E-AC-3 (eac3)",
        supports_vbr: false,
        vbr_range: (0, 0),
        default_bitrate: 448,
    },
    AudioCodecSpec {
        key: "libvorbis",
        label: "Vorbis (libvorbis)",
        supports_vbr: true,
        vbr_range: (0, 10),
        default_bitrate: 160,
    },
    AudioCodecSpec {
        key: "pcm_s16le",
        label: "Uncompressed PCM 16-bit (pcm_s16le)",
        supports_vbr: false,
        vbr_range: (0, 0),
        default_bitrate: 0,
    },
    AudioCodecSpec {
        key: "alac",
        label: "Apple Lossless (alac)",
        supports_vbr: false,
        vbr_range: (0, 0),
        default_bitrate: 0,
    },
];

pub fn find_audio_codec_spec(key: &str) -> &'static AudioCodecSpec {
    AUDIO_CODEC_SPECS
        .iter()
        .find(|a| a.key == key)
        .unwrap_or(&AUDIO_CODEC_SPECS[0])
}

pub fn preset_pixels(preset: &str) -> Option<i32> {
    match preset {
        "2160p" => Some(2160),
        "1440p" => Some(1440),
        "1080p" => Some(1080),
        "720p" => Some(720),
        "480p" => Some(480),
        "360p" => Some(360),
        _ => None,
    }
}

pub fn legacy_preset_width(preset: &str) -> Option<i32> {
    match preset {
        "3840x-2" => Some(3840),
        "2560x-2" => Some(2560),
        "1920x-2" => Some(1920),
        "1280x-2" => Some(1280),
        "854x-2" => Some(854),
        "640x-2" => Some(640),
        _ => None,
    }
}

pub fn compute_even_aspect_dimension(value: i32, src_w: i32, src_h: i32, given_side: &str) -> i32 {
    let (w, h) = if src_w > 0 && src_h > 0 {
        (src_w as f64, src_h as f64)
    } else {
        (16.0, 9.0)
    };
    let raw = if given_side == "width" {
        (value as f64) * (h / w)
    } else {
        (value as f64) * (w / h)
    };
    let even = ((raw / 2.0).round() as i32) * 2;
    even.max(2)
}

pub fn parse_timestamp_seconds(text: &str) -> Option<f64> {
    let cleaned = text.trim();
    if cleaned.is_empty() {
        return None;
    }
    if let Ok(v) = cleaned.parse::<f64>() {
        if v >= 0.0 && !cleaned.starts_with('+') && !cleaned.starts_with('-') {
            return Some(v);
        }
    }
    let parts: Vec<&str> = cleaned.split(':').collect();
    if parts.len() != 2 && parts.len() != 3 {
        return None;
    }
    let mut vals = Vec::with_capacity(parts.len());
    for p in parts {
        let v: f64 = p.parse().ok()?;
        if v < 0.0 {
            return None;
        }
        vals.push(v);
    }
    if vals.len() == 2 {
        let (m, s) = (vals[0], vals[1]);
        if s >= 60.0 {
            return None;
        }
        Some(m * 60.0 + s)
    } else {
        let (h, m, s) = (vals[0], vals[1], vals[2]);
        if m >= 60.0 || s >= 60.0 {
            return None;
        }
        Some(h * 3600.0 + m * 60.0 + s)
    }
}

pub fn format_seconds_duration(seconds: f64) -> String {
    if (seconds - seconds.round()).abs() < 1e-4 {
        format!("{}", seconds.round() as i64)
    } else {
        let s = format!("{seconds:.3}");
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    }
}

pub fn escape_filter_path(path: &str) -> String {
    let normalized = path
        .replace('\\', "/")
        .replace(':', r"\:")
        .replace('\'', r"\'");
    format!("'{normalized}'")
}

fn is_safe_unquoted_token(arg: &str) -> bool {
    !arg.is_empty()
        && arg
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_./:\\+=-".contains(&b))
}

pub fn quote_arg(arg: &str, shell: ShellStyle) -> String {
    if arg.is_empty() {
        return if shell == ShellStyle::Cmd {
            "\"\"".to_string()
        } else {
            "''".to_string()
        };
    }

    match shell {
        ShellStyle::Bash => {
            if is_safe_unquoted_token(arg) {
                arg.to_string()
            } else {
                format!("'{}'", arg.replace('\'', "'\"'\"'"))
            }
        }
        ShellStyle::PowerShell => {
            if is_safe_unquoted_token(arg) {
                arg.to_string()
            } else {
                format!("'{}'", arg.replace('\'', "''"))
            }
        }
        ShellStyle::Cmd => {
            if is_safe_unquoted_token(arg) {
                arg.to_string()
            } else {
                format!("\"{}\"", arg.replace('"', "\\\""))
            }
        }
    }
}

fn is_negative_value_token(s: &str) -> bool {
    let bytes = s.as_bytes();
    bytes.len() >= 2 && bytes[0] == b'-' && bytes[1].is_ascii_digit()
}

pub fn format_command(tokens: &[String], shell: ShellStyle, multiline: bool) -> String {
    if tokens.is_empty() {
        return String::new();
    }
    let quoted: Vec<String> = tokens.iter().map(|t| quote_arg(t, shell)).collect();
    if !multiline || quoted.len() <= 4 {
        return quoted.join(" ");
    }

    let cont = match shell {
        ShellStyle::PowerShell => " `",
        ShellStyle::Cmd => " ^",
        ShellStyle::Bash => " \\",
    };

    let mut lines = Vec::new();
    let mut head = vec![quoted[0].clone()];
    let mut i = 1usize;
    while i < quoted.len() && matches!(tokens[i].as_str(), "-hide_banner" | "-y" | "-n") {
        head.push(quoted[i].clone());
        i += 1;
    }
    lines.push(format!("{}{cont}", head.join(" ")));

    while i < quoted.len() {
        let tok = &tokens[i];
        let has_next = i + 1 < quoted.len();
        let next_is_value = has_next
            && (!tokens[i + 1].starts_with('-') || is_negative_value_token(&tokens[i + 1]));
        if tok.starts_with('-') && next_is_value && i + 1 < quoted.len() - 1 {
            lines.push(format!("  {} {}{cont}", quoted[i], quoted[i + 1]));
            i += 2;
        } else if i == quoted.len() - 1 {
            lines.push(format!("  {}", quoted[i]));
            i += 1;
        } else {
            lines.push(format!("  {}{cont}", quoted[i]));
            i += 1;
        }
    }

    if let Some(last) = lines.last_mut() {
        if last.ends_with(cont) {
            let new_len = last.len() - cont.len();
            last.truncate(new_len);
        }
    }
    lines.join("\n")
}

pub fn split_extra_flags(raw: &str) -> Vec<String> {
    let text = raw.trim();
    if text.is_empty() {
        return Vec::new();
    }
    if !cfg!(windows) {
        return shlex::split(text)
            .unwrap_or_else(|| text.split_whitespace().map(str::to_string).collect());
    }

    let mut tokens = Vec::new();
    let mut buf = String::new();
    let mut quote_char: Option<char> = None;
    let mut in_token = false;
    for ch in text.chars() {
        if let Some(q) = quote_char {
            if ch == q {
                quote_char = None;
            } else {
                buf.push(ch);
            }
            in_token = true;
        } else if ch == '"' || ch == '\'' {
            quote_char = Some(ch);
            in_token = true;
        } else if ch.is_whitespace() {
            if in_token {
                tokens.push(std::mem::take(&mut buf));
                in_token = false;
            }
        } else {
            buf.push(ch);
            in_token = true;
        }
    }
    if in_token {
        tokens.push(buf);
    }
    tokens
}

pub fn is_valid_fps_expr(fps_text: &str) -> bool {
    let t = fps_text.trim();
    if t.is_empty() {
        return true;
    }
    if matches!(
        t.to_ascii_lowercase().as_str(),
        "ntsc" | "pal" | "film" | "qntsc" | "qpal" | "sntsc" | "spal" | "ntsc-film"
    ) {
        return true;
    }
    if let Some((num_s, den_s)) = t.split_once('/') {
        let Ok(num) = num_s.parse::<f64>() else {
            return false;
        };
        let Ok(den) = den_s.parse::<f64>() else {
            return false;
        };
        return num > 0.0 && den > 0.0;
    }
    t.parse::<f64>().map(|v| v > 0.0).unwrap_or(false)
}

fn same_filesystem_path(path_a: &str, path_b: &str) -> bool {
    if path_a.trim().is_empty() || path_b.trim().is_empty() {
        return false;
    }
    let norm = |p: &str| -> String {
        let abs = std::path::absolute(p).unwrap_or_else(|_| Path::new(p).to_path_buf());
        let s = abs.to_string_lossy().replace('/', "\\");
        if cfg!(windows) {
            s.to_ascii_lowercase()
        } else {
            abs.to_string_lossy().into_owned()
        }
    };
    norm(path_a) == norm(path_b)
}

fn positive_int(text: &str) -> Option<i32> {
    let t = text.trim();
    if !t.is_empty() && t.bytes().all(|b| b.is_ascii_digit()) {
        let v = t.parse::<i32>().ok()?;
        if v > 0 {
            return Some(v);
        }
    }
    None
}

fn format_scale_dim_expr(target: i32, axis: &str, policy: &str) -> String {
    match policy {
        "downscale_only" => format!(r"trunc(min({target}\,{axis})/2)*2"),
        "upscale_only" => format!(r"trunc(max({target}\,{axis})/2)*2"),
        _ => target.to_string(),
    }
}

fn is_420_pix_fmt(pix_fmt: &str) -> bool {
    matches!(pix_fmt, "yuv420p" | "nv12" | "yuv420p10le" | "p010le" | "")
}

pub fn resolve_scale_filter(
    config: &EncodingConfig,
    probe: Option<&ProbeResult>,
) -> (Option<String>, Vec<ValidationMessage>) {
    let f = &config.filters;
    let mut messages = Vec::new();
    if f.scale_preset == "source" {
        return (None, messages);
    }

    let algo = if f.scale_algo.is_empty() {
        "lanczos"
    } else {
        f.scale_algo.as_str()
    };
    let policy = if f.scale_policy.is_empty() {
        "always"
    } else {
        f.scale_policy.as_str()
    };

    let (src_w, src_h) = probe
        .and_then(|p| p.primary_video())
        .map(|pv| (pv.width.max(0), pv.height.max(0)))
        .unwrap_or((0, 0));

    let mut driver = if f.scale_driver.is_empty() {
        "height".to_string()
    } else {
        f.scale_driver.clone()
    };
    let mut target_w = String::new();
    let mut target_h = String::new();

    if let Some(preset_px) = preset_pixels(&f.scale_preset) {
        if src_w > 0 && src_h > 0 && src_h > src_w {
            driver = "width".to_string();
            target_w = preset_px.to_string();
        } else {
            driver = "height".to_string();
            target_h = preset_px.to_string();
        }
    } else if let Some(lw) = legacy_preset_width(&f.scale_preset) {
        driver = "width".to_string();
        target_w = lw.to_string();
    } else if f.scale_preset == "custom" {
        target_w = f.scale_width.trim().to_string();
        target_h = f.scale_height.trim().to_string();
        if matches!(target_h.as_str(), "" | "-1" | "-2") && positive_int(&target_w).is_some() {
            driver = "width".to_string();
        } else if matches!(target_w.as_str(), "" | "-1" | "-2") && positive_int(&target_h).is_some()
        {
            driver = "height".to_string();
        }
    } else if let Some((sw, sh)) = f.scale_preset.split_once('x') {
        return (Some(format!("scale={sw}:{sh}:flags={algo}")), messages);
    }

    if driver == "width" {
        let Some(w_int) = positive_int(&target_w) else {
            if matches!(target_w.as_str(), "-1" | "-2") {
                messages.push(ValidationMessage::new(
                    MessageLevel::Error,
                    "Width-driven scaling requires a positive target width.",
                ));
                return (None, messages);
            }
            if !target_w.is_empty() {
                return (Some(format!("scale={target_w}:-2:flags={algo}")), messages);
            }
            messages.push(ValidationMessage::new(
                MessageLevel::Warning,
                "Custom scale width is empty; scaling skipped.",
            ));
            return (None, messages);
        };
        if w_int % 2 != 0 && is_420_pix_fmt(&config.video.pix_fmt) {
            messages.push(ValidationMessage::new(
                MessageLevel::Warning,
                format!("Custom scale width '{w_int}' is odd; 4:2:0 pixel formats require even dimensions."),
            ));
        }
        let w_expr = format_scale_dim_expr(w_int, "iw", policy);
        if src_w > 0 {
            if policy == "downscale_only" && src_w <= w_int {
                messages.push(ValidationMessage::new(
                    MessageLevel::Info,
                    format!("Source ({src_w}x{src_h}) is not wider than {w_int}px; Downscale Only preserves original size."),
                ));
            } else if policy == "upscale_only" && src_w >= w_int {
                messages.push(ValidationMessage::new(
                    MessageLevel::Info,
                    format!("Source ({src_w}x{src_h}) is already >= {w_int}px wide; Upscale Only preserves original size."),
                ));
            } else if policy == "always" && src_w < w_int {
                messages.push(ValidationMessage::new(
                    MessageLevel::Info,
                    format!("Upscaling video from {src_w}px to {w_int}px wide."),
                ));
            }
        }
        return (Some(format!("scale={w_expr}:-2:flags={algo}")), messages);
    }

    if driver == "height" {
        let Some(h_int) = positive_int(&target_h) else {
            if matches!(target_h.as_str(), "-1" | "-2") {
                messages.push(ValidationMessage::new(
                    MessageLevel::Error,
                    "Height-driven scaling requires a positive target height.",
                ));
                return (None, messages);
            }
            if !target_h.is_empty() {
                return (Some(format!("scale=-2:{target_h}:flags={algo}")), messages);
            }
            messages.push(ValidationMessage::new(
                MessageLevel::Warning,
                "Custom scale height is empty; scaling skipped.",
            ));
            return (None, messages);
        };
        if h_int % 2 != 0 && is_420_pix_fmt(&config.video.pix_fmt) {
            messages.push(ValidationMessage::new(
                MessageLevel::Warning,
                format!("Custom scale height '{h_int}' is odd; 4:2:0 pixel formats require even dimensions."),
            ));
        }
        let h_expr = format_scale_dim_expr(h_int, "ih", policy);
        if src_h > 0 {
            if policy == "downscale_only" && src_h <= h_int {
                messages.push(ValidationMessage::new(
                    MessageLevel::Info,
                    format!("Source ({src_w}x{src_h}) is not taller than {h_int}px; Downscale Only preserves original size."),
                ));
            } else if policy == "upscale_only" && src_h >= h_int {
                messages.push(ValidationMessage::new(
                    MessageLevel::Info,
                    format!("Source ({src_w}x{src_h}) is already >= {h_int}px tall; Upscale Only preserves original size."),
                ));
            } else if policy == "always" && src_h < h_int {
                messages.push(ValidationMessage::new(
                    MessageLevel::Info,
                    format!("Upscaling video from {src_h}px to {h_int}px tall."),
                ));
            }
        }
        return (Some(format!("scale=-2:{h_expr}:flags={algo}")), messages);
    }

    // Exact (aspect ratio unlocked)
    let sw = if target_w.is_empty() {
        "-2".to_string()
    } else {
        target_w
    };
    let sh = if target_h.is_empty() {
        "-2".to_string()
    } else {
        target_h
    };
    let w_int = positive_int(&sw);
    let h_int = positive_int(&sh);
    if is_420_pix_fmt(&config.video.pix_fmt) {
        if let Some(wi) = w_int {
            if wi % 2 != 0 {
                messages.push(ValidationMessage::new(
                    MessageLevel::Warning,
                    format!("Custom scale width '{wi}' is odd; 4:2:0 pixel formats require even dimensions."),
                ));
            }
        }
        if let Some(hi) = h_int {
            if hi % 2 != 0 {
                messages.push(ValidationMessage::new(
                    MessageLevel::Warning,
                    format!("Custom scale height '{hi}' is odd; 4:2:0 pixel formats require even dimensions."),
                ));
            }
        }
    }
    let w_expr = w_int
        .map(|wi| format_scale_dim_expr(wi, "iw", policy))
        .unwrap_or(sw);
    let h_expr = h_int
        .map(|hi| format_scale_dim_expr(hi, "ih", policy))
        .unwrap_or(sh);
    (
        Some(format!("scale={w_expr}:{h_expr}:flags={algo}")),
        messages,
    )
}

pub fn build_video_filtergraph(
    config: &EncodingConfig,
    for_gif: bool,
    probe: Option<&ProbeResult>,
) -> (Vec<String>, Vec<ValidationMessage>) {
    let f = &config.filters;
    let mut filters = Vec::new();
    let mut messages = Vec::new();

    if f.deinterlace == "yadif" {
        filters.push("yadif=mode=0:parity=-1:deint=0".to_string());
    } else if f.deinterlace == "bwdif" {
        filters.push("bwdif=mode=0:parity=-1:deint=0".to_string());
    }

    if f.crop_enabled {
        let cw = f.crop_w.trim();
        let ch = f.crop_h.trim();
        let cx = f.crop_x.trim();
        let cy = f.crop_y.trim();
        let bad_size =
            |s: &str| s.contains(char::is_whitespace) || s.parse::<i32>().is_ok_and(|n| n <= 0);
        if cw.is_empty() || ch.is_empty() {
            messages.push(ValidationMessage::new(
                MessageLevel::Warning,
                "Crop is enabled but width/height are empty; crop skipped.",
            ));
        } else if bad_size(cw) || bad_size(ch) {
            messages.push(ValidationMessage::new(
                MessageLevel::Warning,
                "Crop width and height must be positive numbers or valid expressions without spaces; crop skipped.",
            ));
        } else if !cx.is_empty() || !cy.is_empty() {
            let x_val = if cx.is_empty() { "0" } else { cx };
            let y_val = if cy.is_empty() { "0" } else { cy };
            filters.push(format!("crop={cw}:{ch}:{x_val}:{y_val}"));
        } else {
            filters.push(format!("crop={cw}:{ch}"));
        }
    }

    match f.rotate.as_str() {
        "90cw" => filters.push("transpose=1".to_string()),
        "90ccw" => filters.push("transpose=2".to_string()),
        "180" => filters.push("transpose=1,transpose=1".to_string()),
        _ => {}
    }

    if f.hflip {
        filters.push("hflip".to_string());
    }
    if f.vflip {
        filters.push("vflip".to_string());
    }

    let (scale_filter, scale_msgs) = resolve_scale_filter(config, probe);
    messages.extend(scale_msgs);
    if let Some(sf) = scale_filter {
        filters.push(sf);
    }

    if f.eq_enabled {
        let mut eq_parts = Vec::new();
        if f.brightness.abs() > 1e-4 {
            eq_parts.push(format!("brightness={:.2}", f.brightness));
        }
        if (f.contrast - 1.0).abs() > 1e-4 {
            eq_parts.push(format!("contrast={:.2}", f.contrast));
        }
        if (f.saturation - 1.0).abs() > 1e-4 {
            eq_parts.push(format!("saturation={:.2}", f.saturation));
        }
        if !eq_parts.is_empty() {
            filters.push(format!("eq={}", eq_parts.join(":")));
        }
    }

    match f.denoise.as_str() {
        "light" => filters.push("hqdn3d=1.5:1.5:3:3".to_string()),
        "medium" => filters.push("hqdn3d=3:3:6:6".to_string()),
        "strong" => filters.push("hqdn3d=6:4:9:9".to_string()),
        _ => {}
    }

    if f.sharpen {
        filters.push("unsharp=5:5:0.8:3:3:0.4".to_string());
    }

    if f.subtitle_mode == "burn" {
        let sub_path = f.subtitle_burn_path.trim();
        if !sub_path.is_empty() {
            let ext = Path::new(sub_path)
                .extension()
                .and_then(|e| e.to_str())
                .map(|e| format!(".{}", e.to_ascii_lowercase()))
                .unwrap_or_default();
            if ext == ".sup" || ext == ".idx" {
                messages.push(ValidationMessage::new(
                    MessageLevel::Warning,
                    format!("'{ext}' is an image-based subtitle format; the subtitles filter only burns text subtitles (.srt, .ass, .vtt)."),
                ));
            } else if !Path::new(sub_path).is_file() {
                let fname = Path::new(sub_path)
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or(sub_path);
                messages.push(ValidationMessage::new(
                    MessageLevel::Warning,
                    format!("Subtitle burn-in file was not found on disk: '{fname}'."),
                ));
            }
            filters.push(format!("subtitles={}", escape_filter_path(sub_path)));
        } else {
            messages.push(ValidationMessage::new(
                MessageLevel::Warning,
                "Subtitle burn-in selected without a subtitle file; skipped.",
            ));
        }
    }

    if for_gif {
        if !config.video.fps.trim().is_empty() {
            filters.push(format!("fps={}", config.video.fps.trim()));
        }
        let chain = filters.join(",");
        let gif_graph = if chain.is_empty() {
            "split[s0][s1];[s0]palettegen[p];[s1][p]paletteuse".to_string()
        } else {
            format!("{chain},split[s0][s1];[s0]palettegen[p];[s1][p]paletteuse")
        };
        return (vec![gif_graph], messages);
    }

    (filters, messages)
}

pub fn build_audio_filtergraph(config: &EncodingConfig) -> Vec<String> {
    let mut filters = Vec::new();
    if config.audio.volume_db.abs() > 0.05 {
        filters.push(format!("volume={:.1}dB", config.audio.volume_db));
    }
    if config.audio.loudnorm {
        filters.push("loudnorm=I=-16:TP=-1.5:LRA=11".to_string());
    }
    filters
}

fn merge_colon_params(
    chunks: &[String],
    messages: &mut Vec<ValidationMessage>,
    param_flag: &str,
) -> Option<String> {
    let mut keys: Vec<String> = Vec::new();
    let mut vals: Vec<Option<String>> = Vec::new();
    let mut prev_was_deblock = false;

    for chunk in chunks {
        for raw_part in chunk.split(':') {
            let part = raw_part.trim();
            if part.is_empty() {
                continue;
            }
            if prev_was_deblock && !part.contains('=') && part.parse::<i32>().is_ok() {
                messages.push(ValidationMessage::new(
                    MessageLevel::Warning,
                    format!(
                        "Inside {param_flag}, use a comma for deblock offsets (e.g. deblock=-1,-1), not a colon."
                    ),
                ));
                prev_was_deblock = false;
                continue;
            }

            let (k, v) = if let Some((left, right)) = part.split_once('=') {
                (left.trim().to_string(), Some(right.trim().to_string()))
            } else {
                (part.to_string(), None)
            };
            prev_was_deblock = k.eq_ignore_ascii_case("deblock") && v.is_some();

            if k.is_empty() {
                continue;
            }
            if let Some(idx) = keys.iter().position(|existing| existing == &k) {
                vals[idx] = v;
            } else {
                keys.push(k);
                vals.push(v);
            }
        }
    }

    if keys.is_empty() {
        return None;
    }

    let joined: Vec<String> = keys
        .into_iter()
        .zip(vals)
        .map(|(k, v)| match v {
            Some(val) => format!("{k}={val}"),
            None => k,
        })
        .collect();
    Some(joined.join(":"))
}

fn parse_bounded_non_neg_float(raw: &str, max_val: f64) -> Option<String> {
    let s = raw.trim();
    if s.is_empty() {
        return None;
    }
    if let Ok(v) = s.parse::<f64>() {
        if v.is_finite() && (0.0..=max_val).contains(&v) {
            return Some(s.to_string());
        }
    }
    None
}

fn parse_non_neg_float(raw: &str) -> Option<String> {
    let s = raw.trim();
    if s.is_empty() {
        return None;
    }
    if let Ok(v) = s.parse::<f64>() {
        if v.is_finite() && v >= 0.0 {
            return Some(s.to_string());
        }
    }
    None
}

fn parse_psy_rd_pair(raw: &str) -> Option<String> {
    let s = raw.trim();
    if s.is_empty() {
        return None;
    }
    if let Some((a, b)) = s.split_once(':') {
        let fa = a.trim().parse::<f64>().ok()?;
        let fb = b.trim().parse::<f64>().ok()?;
        if fa.is_finite() && fb.is_finite() && fa >= 0.0 && fb >= 0.0 {
            return Some(format!("{}:{}", a.trim(), b.trim()));
        }
        None
    } else {
        parse_non_neg_float(s)
    }
}

fn append_video_library_args(
    v: &crate::models::VideoConfig,
    rc: &str,
    pass_num: Option<i32>,
    pass_logfile: &str,
    args: &mut Vec<String>,
    messages: &mut Vec<ValidationMessage>,
) {
    let custom = v.codec_params.trim();

    match v.codec.as_str() {
        "libx265" => {
            let mut x265_parts: Vec<String> = Vec::new();
            if rc == "lossless" {
                x265_parts.push("lossless=1".to_string());
            }
            match v.sao_mode.as_str() {
                "on" => x265_parts.push("sao=1".to_string()),
                "limited" => {
                    x265_parts.push("sao=1".to_string());
                    x265_parts.push("limit-sao=1".to_string());
                }
                "off" => x265_parts.push("sao=0".to_string()),
                _ => {}
            }
            match v.deblock_mode.as_str() {
                "off" => x265_parts.push("no-deblock=1".to_string()),
                "custom" => x265_parts.push(format!(
                    "deblock={},{}",
                    v.deblock_alpha.clamp(-6, 6),
                    v.deblock_beta.clamp(-6, 6)
                )),
                _ => {}
            }
            if matches!(v.aq_mode.as_str(), "0" | "1" | "2" | "3" | "4") {
                x265_parts.push(format!("aq-mode={}", v.aq_mode));
            }
            if !v.aq_strength.trim().is_empty() {
                if let Some(val) = parse_bounded_non_neg_float(&v.aq_strength, 3.0) {
                    x265_parts.push(format!("aq-strength={val}"));
                } else {
                    messages.push(ValidationMessage::new(
                        MessageLevel::Warning,
                        format!(
                            "Invalid libx265 AQ Strength '{}'; expected a number between 0.0 and 3.0.",
                            v.aq_strength.trim()
                        ),
                    ));
                }
            }
            if !v.psy_rd.trim().is_empty() {
                if let Some(val) = parse_bounded_non_neg_float(&v.psy_rd, 5.0) {
                    x265_parts.push(format!("psy-rd={val}"));
                } else {
                    messages.push(ValidationMessage::new(
                        MessageLevel::Warning,
                        format!(
                            "Invalid libx265 Psy-RD '{}'; expected a number between 0.0 and 5.0 (e.g. 2.0).",
                            v.psy_rd.trim()
                        ),
                    ));
                }
            }
            if !v.psy_rdoq.trim().is_empty() {
                if let Some(val) = parse_bounded_non_neg_float(&v.psy_rdoq, 50.0) {
                    x265_parts.push(format!("psy-rdoq={val}"));
                } else {
                    messages.push(ValidationMessage::new(
                        MessageLevel::Warning,
                        format!(
                            "Invalid libx265 Psy-RDOQ '{}'; expected a number between 0.0 and 50.0 (e.g. 1.0).",
                            v.psy_rdoq.trim()
                        ),
                    ));
                }
            }
            if v.bframes >= 0 {
                x265_parts.push(format!("bframes={}", v.bframes.clamp(0, 16)));
            }
            if v.ref_frames > 0 {
                if v.ref_frames > 8 {
                    messages.push(ValidationMessage::new(
                        MessageLevel::Warning,
                        "libx265 allows at most 8 reference frames (clamped to ref=8 for HEVC compliance).",
                    ));
                }
                x265_parts.push(format!("ref={}", v.ref_frames.clamp(1, 8)));
            }
            if v.lookahead >= 0 {
                x265_parts.push(format!("rc-lookahead={}", v.lookahead.clamp(0, 250)));
            }
            if !custom.is_empty() {
                x265_parts.push(custom.to_string());
            }
            if let Some(p) = pass_num {
                x265_parts.push(format!("pass={p}"));
                x265_parts.push(format!("stats={pass_logfile}.log"));
            }
            if let Some(merged) = merge_colon_params(&x265_parts, messages, "-x265-params") {
                args.extend(["-x265-params".to_string(), merged]);
            }
        }
        "libx264" => {
            let mut x264_parts: Vec<String> = Vec::new();
            match v.deblock_mode.as_str() {
                "off" => x264_parts.push("no-deblock=1".to_string()),
                "custom" => {
                    args.extend([
                        "-deblock".to_string(),
                        format!(
                            "{}:{}",
                            v.deblock_alpha.clamp(-6, 6),
                            v.deblock_beta.clamp(-6, 6)
                        ),
                    ]);
                }
                _ => {}
            }
            if matches!(v.aq_mode.as_str(), "0" | "1" | "2" | "3") {
                args.extend(["-aq-mode".to_string(), v.aq_mode.clone()]);
            }
            if !v.aq_strength.trim().is_empty() {
                if let Some(val) = parse_non_neg_float(&v.aq_strength) {
                    args.extend(["-aq-strength".to_string(), val]);
                } else {
                    messages.push(ValidationMessage::new(
                        MessageLevel::Warning,
                        format!(
                            "Invalid libx264 AQ Strength '{}'; expected a non-negative number (e.g. 1.0).",
                            v.aq_strength.trim()
                        ),
                    ));
                }
            }
            if !v.psy_rd.trim().is_empty() {
                if let Some(val) = parse_psy_rd_pair(&v.psy_rd) {
                    args.extend(["-psy-rd".to_string(), val]);
                } else {
                    messages.push(ValidationMessage::new(
                        MessageLevel::Warning,
                        format!(
                            "Invalid libx264 Psy-RD '{}'; expected '<rd>' or '<rd>:<trellis>' (e.g. 1.0:0.15).",
                            v.psy_rd.trim()
                        ),
                    ));
                }
            }
            if v.bframes >= 0 {
                args.extend(["-bf".to_string(), v.bframes.clamp(0, 16).to_string()]);
            }
            if v.ref_frames > 0 {
                args.extend(["-refs".to_string(), v.ref_frames.clamp(1, 16).to_string()]);
            }
            if v.lookahead >= 0 {
                args.extend([
                    "-rc-lookahead".to_string(),
                    v.lookahead.clamp(0, 250).to_string(),
                ]);
            }
            if !custom.is_empty() {
                x264_parts.push(custom.to_string());
            }
            if let Some(merged) = merge_colon_params(&x264_parts, messages, "-x264-params") {
                args.extend(["-x264-params".to_string(), merged]);
            }
        }
        "libsvtav1" => {
            let mut svt_parts: Vec<String> = Vec::new();
            if !v.tune.is_empty() {
                svt_parts.push(format!("tune={}", v.tune));
            }
            match v.deblock_mode.as_str() {
                "on" => svt_parts.push("enable-dlf=1".to_string()),
                "off" => svt_parts.push("enable-dlf=0".to_string()),
                _ => {}
            }
            match v.loop_cdef.as_str() {
                "on" => svt_parts.push("enable-cdef=1".to_string()),
                "off" => svt_parts.push("enable-cdef=0".to_string()),
                _ => {}
            }
            match v.loop_restoration.as_str() {
                "on" => svt_parts.push("enable-restoration=1".to_string()),
                "off" => svt_parts.push("enable-restoration=0".to_string()),
                _ => {}
            }
            if matches!(v.aq_mode.as_str(), "0" | "1" | "2") {
                svt_parts.push(format!("aq-mode={}", v.aq_mode));
            }
            if v.lookahead >= 0 {
                svt_parts.push(format!("lookahead={}", v.lookahead.clamp(0, 120)));
            }
            if v.film_grain >= 0 {
                svt_parts.push(format!("film-grain={}", v.film_grain.clamp(0, 50)));
            }
            if !custom.is_empty() {
                svt_parts.push(custom.to_string());
            }
            if let Some(merged) = merge_colon_params(&svt_parts, messages, "-svtav1-params") {
                args.extend(["-svtav1-params".to_string(), merged]);
            }
        }
        "libaom-av1" => {
            match v.loop_cdef.as_str() {
                "on" => args.extend(["-enable-cdef".to_string(), "1".to_string()]),
                "off" => args.extend(["-enable-cdef".to_string(), "0".to_string()]),
                _ => {}
            }
            match v.loop_restoration.as_str() {
                "on" => args.extend(["-enable-restoration".to_string(), "1".to_string()]),
                "off" => args.extend(["-enable-restoration".to_string(), "0".to_string()]),
                _ => {}
            }
            if matches!(v.aq_mode.as_str(), "0" | "1" | "2" | "3") {
                args.extend(["-aq-mode".to_string(), v.aq_mode.clone()]);
            }
            if v.lookahead >= 0 {
                args.extend([
                    "-lag-in-frames".to_string(),
                    v.lookahead.clamp(0, 48).to_string(),
                ]);
            }
            if !custom.is_empty() {
                if let Some(merged) =
                    merge_colon_params(&[custom.to_string()], messages, "-aom-params")
                {
                    args.extend(["-aom-params".to_string(), merged]);
                }
            }
        }
        "libvpx-vp9" => {
            if matches!(v.aq_mode.as_str(), "0" | "1" | "2" | "3" | "4") {
                args.extend(["-aq-mode".to_string(), v.aq_mode.clone()]);
            }
            if v.lookahead >= 0 {
                args.extend([
                    "-lag-in-frames".to_string(),
                    v.lookahead.clamp(0, 25).to_string(),
                ]);
            }
        }
        "h264_nvenc" | "hevc_nvenc" | "av1_nvenc" => {
            let spatial_on = matches!(v.aq_mode.as_str(), "spatial" | "both");
            match v.aq_mode.as_str() {
                "spatial" => args.extend(["-spatial-aq".to_string(), "1".to_string()]),
                "temporal" => args.extend(["-temporal-aq".to_string(), "1".to_string()]),
                "both" => args.extend([
                    "-spatial-aq".to_string(),
                    "1".to_string(),
                    "-temporal-aq".to_string(),
                    "1".to_string(),
                ]),
                _ => {}
            }
            if !v.aq_strength.trim().is_empty() {
                if let Ok(strength) = v.aq_strength.trim().parse::<i32>() {
                    if (1..=15).contains(&strength) {
                        args.extend(["-aq-strength".to_string(), strength.to_string()]);
                        if !spatial_on {
                            messages.push(ValidationMessage::new(
                                MessageLevel::Info,
                                "NVENC -aq-strength only takes effect when Spatial AQ is enabled.",
                            ));
                        }
                    } else {
                        messages.push(ValidationMessage::new(
                            MessageLevel::Warning,
                            "NVENC AQ Strength must be between 1 and 15.",
                        ));
                    }
                } else {
                    messages.push(ValidationMessage::new(
                        MessageLevel::Warning,
                        format!(
                            "Invalid NVENC AQ Strength '{}'; expected an integer between 1 and 15.",
                            v.aq_strength.trim()
                        ),
                    ));
                }
            }
            if v.bframes >= 0 {
                args.extend(["-bf".to_string(), v.bframes.clamp(0, 16).to_string()]);
            }
            if v.lookahead >= 0 {
                args.extend([
                    "-rc-lookahead".to_string(),
                    v.lookahead.clamp(0, 250).to_string(),
                ]);
            }
        }
        "h264_qsv" | "hevc_qsv" => {
            if v.deblock_mode == "off" {
                args.extend(["-dblk_idc".to_string(), "1".to_string()]);
            }
            if v.lookahead >= 0 {
                args.extend([
                    "-look_ahead_depth".to_string(),
                    v.lookahead.clamp(0, 100).to_string(),
                ]);
            }
            if !custom.is_empty() {
                if let Some(merged) =
                    merge_colon_params(&[custom.to_string()], messages, "-qsv_params")
                {
                    args.extend(["-qsv_params".to_string(), merged]);
                }
            }
        }
        "h264_amf" | "hevc_amf" => {
            match v.aq_mode.as_str() {
                "vbaq" => args.extend(["-vbaq".to_string(), "1".to_string()]),
                "off" => args.extend(["-vbaq".to_string(), "0".to_string()]),
                _ => {}
            }
            if v.codec == "h264_amf" && v.bframes >= 0 {
                args.extend(["-bf".to_string(), v.bframes.clamp(0, 3).to_string()]);
            }
        }
        _ => {}
    }
}

fn build_video_codec_args(
    config: &EncodingConfig,
    pass_num: Option<i32>,
    pass_logfile: &str,
) -> (Vec<String>, Vec<ValidationMessage>) {
    let v = &config.video;
    let mut args = vec!["-c:v".to_string(), v.codec.clone()];
    let mut messages = Vec::new();
    let spec = find_video_codec_spec(&v.codec);
    let rc = v.rate_control.as_str();

    match v.codec.as_str() {
        "libx264" | "libx265" => {
            if rc == "crf" {
                args.extend(["-crf".to_string(), v.crf.to_string()]);
            } else if rc == "lossless" {
                if v.codec == "libx264" {
                    args.extend(["-qp".to_string(), "0".to_string()]);
                }
                // libx265 lossless=1 is merged inside append_video_library_args below
            } else {
                args.extend(["-b:v".to_string(), format!("{}k", v.bitrate_kbps)]);
                if rc == "cbr" {
                    args.extend([
                        "-minrate".to_string(),
                        format!("{}k", v.bitrate_kbps),
                        "-maxrate".to_string(),
                        format!("{}k", v.bitrate_kbps),
                    ]);
                    let buf = if v.bufsize_kbps > 0 {
                        v.bufsize_kbps
                    } else {
                        v.bitrate_kbps * 2
                    };
                    args.extend(["-bufsize".to_string(), format!("{buf}k")]);
                }
            }
            if !v.preset.is_empty() {
                args.extend(["-preset".to_string(), v.preset.clone()]);
            }
            if !v.tune.is_empty() {
                args.extend(["-tune".to_string(), v.tune.clone()]);
            }
            if !v.profile.is_empty() {
                args.extend(["-profile:v".to_string(), v.profile.clone()]);
            }
            if !v.level.is_empty() {
                args.extend(["-level:v".to_string(), v.level.clone()]);
            }
            if v.codec == "libx265"
                && v.hevc_hvc1_tag
                && matches!(config.container.as_str(), "mp4" | "mov")
            {
                args.extend(["-tag:v".to_string(), "hvc1".to_string()]);
            }
            if v.codec == "libx264" {
                if let Some(p) = pass_num {
                    args.extend([
                        "-pass".to_string(),
                        p.to_string(),
                        "-passlogfile".to_string(),
                        pass_logfile.to_string(),
                    ]);
                }
            }
            append_video_library_args(v, rc, pass_num, pass_logfile, &mut args, &mut messages);
        }
        "libsvtav1" => {
            if rc == "crf" {
                args.extend(["-crf".to_string(), v.crf.to_string()]);
            } else {
                args.extend(["-b:v".to_string(), format!("{}k", v.bitrate_kbps)]);
            }
            if !v.preset.is_empty() {
                args.extend(["-preset".to_string(), v.preset.clone()]);
            }
            append_video_library_args(v, rc, pass_num, pass_logfile, &mut args, &mut messages);
        }
        "libaom-av1" => {
            if rc == "crf" {
                args.extend([
                    "-crf".to_string(),
                    v.crf.to_string(),
                    "-b:v".to_string(),
                    "0".to_string(),
                ]);
            } else {
                args.extend(["-b:v".to_string(), format!("{}k", v.bitrate_kbps)]);
            }
            if !v.preset.is_empty() {
                args.extend(["-cpu-used".to_string(), v.preset.clone()]);
            }
            args.extend(["-row-mt".to_string(), "1".to_string()]);
            append_video_library_args(v, rc, pass_num, pass_logfile, &mut args, &mut messages);
            if let Some(p) = pass_num {
                args.extend([
                    "-pass".to_string(),
                    p.to_string(),
                    "-passlogfile".to_string(),
                    pass_logfile.to_string(),
                ]);
            }
        }
        "libvpx-vp9" => {
            if rc == "crf" {
                args.extend([
                    "-crf".to_string(),
                    v.crf.to_string(),
                    "-b:v".to_string(),
                    "0".to_string(),
                ]);
            } else {
                args.extend(["-b:v".to_string(), format!("{}k", v.bitrate_kbps)]);
            }
            args.extend(["-deadline".to_string(), "good".to_string()]);
            if !v.preset.is_empty() {
                args.extend(["-cpu-used".to_string(), v.preset.clone()]);
            }
            args.extend(["-row-mt".to_string(), "1".to_string()]);
            if !v.profile.is_empty() {
                args.extend(["-profile:v".to_string(), v.profile.clone()]);
            }
            append_video_library_args(v, rc, pass_num, pass_logfile, &mut args, &mut messages);
            if let Some(p) = pass_num {
                args.extend([
                    "-pass".to_string(),
                    p.to_string(),
                    "-passlogfile".to_string(),
                    pass_logfile.to_string(),
                ]);
            }
        }
        "h264_nvenc" | "hevc_nvenc" | "av1_nvenc" => {
            match rc {
                "cq" => args.extend([
                    "-rc".to_string(),
                    "vbr".to_string(),
                    "-cq".to_string(),
                    v.crf.to_string(),
                    "-b:v".to_string(),
                    "0".to_string(),
                ]),
                "qp" => args.extend([
                    "-rc".to_string(),
                    "constqp".to_string(),
                    "-qp".to_string(),
                    v.crf.to_string(),
                ]),
                "lossless" => args.extend(["-tune".to_string(), "lossless".to_string()]),
                "cbr" => args.extend([
                    "-rc".to_string(),
                    "cbr".to_string(),
                    "-b:v".to_string(),
                    format!("{}k", v.bitrate_kbps),
                ]),
                _ => args.extend([
                    "-rc".to_string(),
                    "vbr".to_string(),
                    "-b:v".to_string(),
                    format!("{}k", v.bitrate_kbps),
                ]),
            }
            if !v.preset.is_empty() {
                args.extend(["-preset".to_string(), v.preset.clone()]);
            }
            if !v.tune.is_empty() && rc != "lossless" {
                args.extend(["-tune".to_string(), v.tune.clone()]);
            }
            if !v.profile.is_empty() {
                args.extend(["-profile:v".to_string(), v.profile.clone()]);
            }
            if !v.level.is_empty() && v.level != "auto" {
                args.extend(["-level:v".to_string(), v.level.clone()]);
            }
            if v.codec == "hevc_nvenc"
                && v.hevc_hvc1_tag
                && matches!(config.container.as_str(), "mp4" | "mov")
            {
                args.extend(["-tag:v".to_string(), "hvc1".to_string()]);
            }
            append_video_library_args(v, rc, pass_num, pass_logfile, &mut args, &mut messages);
        }
        "h264_qsv" | "hevc_qsv" => {
            if rc == "cq" {
                args.extend(["-global_quality".to_string(), v.crf.to_string()]);
            } else {
                args.extend(["-b:v".to_string(), format!("{}k", v.bitrate_kbps)]);
            }
            if !v.preset.is_empty() {
                args.extend(["-preset".to_string(), v.preset.clone()]);
            }
            if !v.profile.is_empty() {
                args.extend(["-profile:v".to_string(), v.profile.clone()]);
            }
            append_video_library_args(v, rc, pass_num, pass_logfile, &mut args, &mut messages);
        }
        "h264_amf" | "hevc_amf" => {
            match rc {
                "cq" => args.extend([
                    "-rc".to_string(),
                    "qvbr".to_string(),
                    "-qvbr_quality_level".to_string(),
                    v.crf.to_string(),
                ]),
                "qp" => args.extend([
                    "-rc".to_string(),
                    "cqp".to_string(),
                    "-qp_i".to_string(),
                    v.crf.to_string(),
                    "-qp_p".to_string(),
                    v.crf.to_string(),
                ]),
                "cbr" => args.extend([
                    "-rc".to_string(),
                    "cbr".to_string(),
                    "-b:v".to_string(),
                    format!("{}k", v.bitrate_kbps),
                ]),
                _ => args.extend([
                    "-rc".to_string(),
                    "vbr_peak".to_string(),
                    "-b:v".to_string(),
                    format!("{}k", v.bitrate_kbps),
                ]),
            }
            if !v.preset.is_empty() {
                args.extend(["-quality".to_string(), v.preset.clone()]);
            }
            if !v.profile.is_empty() {
                args.extend(["-profile:v".to_string(), v.profile.clone()]);
            }
            append_video_library_args(v, rc, pass_num, pass_logfile, &mut args, &mut messages);
        }
        "prores_ks" => {
            let prof = if v.profile.is_empty() {
                "2"
            } else {
                v.profile.as_str()
            };
            args.extend([
                "-profile:v".to_string(),
                prof.to_string(),
                "-vendor".to_string(),
                "apl0".to_string(),
            ]);
        }
        "ffv1" => {
            args.extend([
                "-level".to_string(),
                "3".to_string(),
                "-coder".to_string(),
                "1".to_string(),
                "-context".to_string(),
                "1".to_string(),
                "-g".to_string(),
                "1".to_string(),
                "-slices".to_string(),
                "4".to_string(),
            ]);
        }
        _ => {}
    }

    if matches!(rc, "crf" | "cq" | "vbr") {
        if v.maxrate_kbps > 0 {
            args.extend(["-maxrate".to_string(), format!("{}k", v.maxrate_kbps)]);
            let buf = if v.bufsize_kbps > 0 {
                v.bufsize_kbps
            } else {
                v.maxrate_kbps * 2
            };
            args.extend(["-bufsize".to_string(), format!("{buf}k")]);
        } else if v.bufsize_kbps > 0 {
            messages.push(ValidationMessage::new(
                MessageLevel::Info,
                "Set Bitrate Cap Maxrate > 0 kb/s to emit VBV -maxrate/-bufsize flags.",
            ));
        }
    }

    if !v.pix_fmt.is_empty() && v.codec != "gif" {
        args.extend(["-pix_fmt".to_string(), v.pix_fmt.clone()]);
    } else if v.codec == "prores_ks" && v.pix_fmt.is_empty() {
        args.extend(["-pix_fmt".to_string(), "yuv422p10le".to_string()]);
    }

    if !v.fps.trim().is_empty() && v.codec != "gif" {
        args.extend(["-r".to_string(), v.fps.trim().to_string()]);
    }

    if v.gop_size > 0 && v.codec != "ffv1" {
        args.extend(["-g".to_string(), v.gop_size.to_string()]);
    }

    if !spec.supports_2pass && v.two_pass {
        messages.push(ValidationMessage::new(
            MessageLevel::Warning,
            format!(
                "2-Pass is not supported for {}; generating single-pass command.",
                v.codec
            ),
        ));
    }

    (args, messages)
}

pub fn validate_and_build(
    config: &EncodingConfig,
    probe: Option<&ProbeResult>,
    ffmpeg_executable: &str,
    shell: ShellStyle,
    multiline_commands: bool,
    break_command: bool,
) -> BuildResult {
    let mut messages = Vec::new();
    let container_spec = find_container_spec(&config.container);
    let is_audio_only = container_spec.audio_only;
    let is_gif = config.container == "gif";

    let input_path = if config.input_path.trim().is_empty() {
        "input.mp4".to_string()
    } else {
        config.input_path.trim().to_string()
    };
    let output_path = if config.output_path.trim().is_empty() {
        format!("output{}", container_spec.ext)
    } else {
        config.output_path.trim().to_string()
    };

    if config.input_path.trim().is_empty() {
        messages.push(ValidationMessage::new(
            MessageLevel::Info,
            "Select or drop a media file to inspect streams and personalize paths.",
        ));
    } else if same_filesystem_path(&input_path, &output_path) {
        messages.push(ValidationMessage::new(
            MessageLevel::Error,
            "Output path cannot be the same as the input file (FFmpeg cannot edit files in-place).",
        ));
    }

    if let Some(ext) = Path::new(&output_path).extension().and_then(|e| e.to_str()) {
        let out_ext = format!(".{}", ext.to_ascii_lowercase());
        if out_ext != container_spec.ext {
            messages.push(ValidationMessage::new(
                MessageLevel::Warning,
                format!(
                    "Output extension '{out_ext}' differs from selected container '{}'.",
                    container_spec.ext
                ),
            ));
        }
    }

    let effective_video_mode = if is_audio_only {
        "none"
    } else {
        config.video.mode.as_str()
    };
    if is_audio_only && config.video.mode != "none" {
        messages.push(ValidationMessage::new(
            MessageLevel::Info,
            format!(
                "Container '.{}' is audio-only; video stream will be omitted (-vn).",
                config.container
            ),
        ));
    }

    if let Some(p) = probe {
        if p.video_streams().is_empty() && effective_video_mode != "none" {
            messages.push(ValidationMessage::new(
                MessageLevel::Warning,
                "Input file contains no video streams; switch Video Mode to Disable (-vn) or pick an audio format.",
            ));
        }
    }

    if is_gif && effective_video_mode != "encode" {
        messages.push(ValidationMessage::new(
            MessageLevel::Warning,
            "Animated GIF output requires Video Mode 'Re-encode Video'.",
        ));
    }

    if effective_video_mode == "encode" {
        let target_v_codec = if is_gif {
            "gif"
        } else {
            config.video.codec.as_str()
        };
        if !container_spec.video_codecs.is_empty()
            && !container_spec.video_codecs.contains(&target_v_codec)
        {
            messages.push(ValidationMessage::new(
                MessageLevel::Warning,
                format!(
                    "Video codec '{target_v_codec}' is generally incompatible with .{} container.",
                    config.container
                ),
            ));
        }
        if !is_valid_fps_expr(&config.video.fps) {
            messages.push(ValidationMessage::new(
                MessageLevel::Error,
                format!("Invalid frame rate '{}'. Use a positive number (e.g. 24, 29.97) or fraction (30000/1001).", config.video.fps),
            ));
        }
        let v_prof = config.video.profile.as_str();
        let v_pix = config.video.pix_fmt.as_str();
        if config.video.codec == "libx264"
            && v_prof == "baseline"
            && matches!(v_pix, "yuv422p" | "yuv444p" | "yuv420p10le")
        {
            messages.push(ValidationMessage::new(
                MessageLevel::Warning,
                format!(
                    "H.264 'baseline' profile only supports 8-bit 4:2:0 (yuv420p), not '{v_pix}'."
                ),
            ));
        } else if config.video.codec == "libx265" && v_prof == "main" && v_pix.contains("10le") {
            messages.push(ValidationMessage::new(
                MessageLevel::Warning,
                format!("HEVC 'main' profile is 8-bit; use 'main10' for '{v_pix}'."),
            ));
        } else if config.video.codec == "libx265" && v_prof == "main10" && v_pix == "yuv420p" {
            messages.push(ValidationMessage::new(
                MessageLevel::Warning,
                "HEVC 'main10' profile expects 10-bit pixel format (yuv420p10le), not 8-bit yuv420p.",
            ));
        } else if config.video.codec == "libvpx-vp9" && v_prof == "0" && v_pix == "yuv420p10le" {
            messages.push(ValidationMessage::new(
                MessageLevel::Warning,
                "VP9 profile '0' is 8-bit only; use profile '2' or Auto for 10-bit (yuv420p10le).",
            ));
        }
    }

    let effective_audio_mode = if is_gif {
        "none"
    } else {
        config.audio.mode.as_str()
    };
    if effective_audio_mode == "encode" {
        if !container_spec.audio_codecs.is_empty()
            && !container_spec
                .audio_codecs
                .contains(&config.audio.codec.as_str())
        {
            messages.push(ValidationMessage::new(
                MessageLevel::Warning,
                format!(
                    "Audio codec '{}' may not be supported in .{} container.",
                    config.audio.codec, config.container
                ),
            ));
        }
        let sr = config.audio.sample_rate.trim();
        if !sr.is_empty() {
            if config.audio.codec == "libopus"
                && !matches!(sr, "8000" | "12000" | "16000" | "24000" | "48000")
            {
                messages.push(ValidationMessage::new(
                    MessageLevel::Warning,
                    format!("Opus (libopus) does not support {sr} Hz; use 48000 Hz or Source."),
                ));
            } else if matches!(config.audio.codec.as_str(), "libmp3lame" | "ac3" | "eac3")
                && sr == "96000"
            {
                messages.push(ValidationMessage::new(
                    MessageLevel::Warning,
                    format!(
                        "{} only supports sample rates up to 48000 Hz.",
                        config.audio.codec
                    ),
                ));
            }
        }
    }

    // Trim timestamps
    let mut trim_args_pre = Vec::new();
    let mut trim_args_post = Vec::new();
    let tm = &config.trim_mux;
    if tm.trim_enabled {
        let s_raw = tm.start_time.trim();
        let e_raw = tm.end_time.trim();
        let s_sec = if s_raw.is_empty() {
            None
        } else {
            parse_timestamp_seconds(s_raw)
        };
        let e_sec = if e_raw.is_empty() {
            None
        } else {
            parse_timestamp_seconds(e_raw)
        };

        if !s_raw.is_empty() && s_sec.is_none() {
            messages.push(ValidationMessage::new(
                MessageLevel::Error,
                format!("Invalid Start Time format: '{s_raw}'. Use HH:MM:SS or seconds."),
            ));
        }
        if !e_raw.is_empty() && e_sec.is_none() {
            messages.push(ValidationMessage::new(
                MessageLevel::Error,
                format!("Invalid End Time format: '{e_raw}'. Use HH:MM:SS or seconds."),
            ));
        }
        match (s_sec, e_sec) {
            (Some(ss), Some(es)) if es <= ss => {
                messages.push(ValidationMessage::new(
                    MessageLevel::Error,
                    "End Time must be greater than Start Time.",
                ));
            }
            _ if tm.seek_mode == "fast" => {
                if let Some(ss) = s_sec {
                    trim_args_pre.extend(["-ss".to_string(), s_raw.to_string()]);
                    if let Some(es) = e_sec {
                        trim_args_post.extend(["-t".to_string(), format_seconds_duration(es - ss)]);
                    }
                } else if e_sec.is_some() {
                    trim_args_post.extend(["-to".to_string(), e_raw.to_string()]);
                }
            }
            _ => {
                if s_sec.is_some() {
                    trim_args_post.extend(["-ss".to_string(), s_raw.to_string()]);
                }
                if e_sec.is_some() {
                    trim_args_post.extend(["-to".to_string(), e_raw.to_string()]);
                }
            }
        }
        if effective_video_mode == "copy"
            && tm.seek_mode == "fast"
            && (!s_raw.is_empty() || !e_raw.is_empty())
        {
            messages.push(ValidationMessage::new(
                MessageLevel::Info,
                "Trimming with Video Stream Copy cuts on keyframes (nearest I-frame before start).",
            ));
        }
    }

    let (mut vf_items, vf_msgs) = build_video_filtergraph(config, is_gif, probe);
    messages.extend(vf_msgs);
    if effective_video_mode == "copy" && !vf_items.is_empty() {
        messages.push(ValidationMessage::new(
            MessageLevel::Warning,
            "Video filters are configured, but Video Mode is 'Stream Copy'. Filters will be ignored unless Video Mode is 'Re-encode'.",
        ));
        vf_items.clear();
    }

    let mut af_items = build_audio_filtergraph(config);
    if effective_audio_mode == "copy" && !af_items.is_empty() {
        messages.push(ValidationMessage::new(
            MessageLevel::Warning,
            "Audio filters (volume/loudnorm) are ignored when Audio Mode is 'Stream Copy'.",
        ));
        af_items.clear();
    }

    let sub_mode = config.filters.subtitle_mode.as_str();
    if !is_audio_only && !is_gif {
        if sub_mode == "mov_text" && !matches!(config.container.as_str(), "mp4" | "mov") {
            messages.push(ValidationMessage::new(
                MessageLevel::Warning,
                "Subtitle codec 'mov_text' is only for MP4/MOV; consider 'Copy' or 'None' for other containers.",
            ));
        } else if sub_mode == "copy" && config.container == "mp4" {
            if let Some(p) = probe {
                let non_tx3g: Vec<&str> = p
                    .subtitle_streams()
                    .into_iter()
                    .map(|s| s.codec_name.as_str())
                    .filter(|c| !matches!(*c, "mov_text" | "tx3g"))
                    .collect();
                if !non_tx3g.is_empty() {
                    let uniq: HashSet<&str> = non_tx3g.into_iter().collect();
                    let list: Vec<&str> = uniq.into_iter().collect();
                    messages.push(ValidationMessage::new(
                        MessageLevel::Warning,
                        format!(
                            "Source has {} subtitles which cannot be stream-copied into MP4. Use 'Convert to mov_text', 'Burn In', or 'Drop Subtitles'.",
                            list.join(", ")
                        ),
                    ));
                }
            }
        }
    }

    let adv = &config.advanced;
    let exe = if ffmpeg_executable.trim().is_empty() {
        "ffmpeg".to_string()
    } else {
        ffmpeg_executable.trim().to_string()
    };
    let mut global_args = vec![exe];
    if adv.hide_banner {
        global_args.push("-hide_banner".to_string());
    }
    if tm.overwrite == "overwrite" {
        global_args.push("-y".to_string());
    } else if tm.overwrite == "skip" {
        global_args.push("-n".to_string());
    }
    if !adv.loglevel.is_empty() && adv.loglevel != "info" {
        global_args.extend(["-loglevel".to_string(), adv.loglevel.clone()]);
    }

    let mut input_args = Vec::new();
    if !adv.hwaccel.is_empty() && adv.hwaccel != "none" && !is_audio_only {
        input_args.extend(["-hwaccel".to_string(), adv.hwaccel.clone()]);
    }
    input_args.extend(trim_args_pre);
    if !adv.extra_input_flags.trim().is_empty() {
        input_args.extend(split_extra_flags(&adv.extra_input_flags));
    }
    input_args.extend(["-i".to_string(), input_path]);

    let mut map_args = Vec::new();
    if tm.map_mode == "all" {
        map_args.extend(["-map".to_string(), "0".to_string()]);
        if let Some(p) = probe {
            if matches!(config.container.as_str(), "mp4" | "mov" | "webm") {
                let unsupported: HashSet<&str> = p
                    .streams
                    .iter()
                    .filter(|s| matches!(s.codec_type.as_str(), "data" | "attachment"))
                    .map(|s| s.codec_type.as_str())
                    .collect();
                if !unsupported.is_empty() {
                    let list: Vec<&str> = unsupported.into_iter().collect();
                    messages.push(ValidationMessage::new(
                        MessageLevel::Warning,
                        format!(
                            "Source has {} streams; '-map 0' may fail muxing into .{}.",
                            list.join(", "),
                            config.container
                        ),
                    ));
                }
            }
        }
    } else if tm.map_mode == "selected" {
        let has_v = probe.map(|p| !p.video_streams().is_empty()).unwrap_or(true);
        let has_a = probe.map(|p| !p.audio_streams().is_empty()).unwrap_or(true);
        let has_s = probe
            .map(|p| !p.subtitle_streams().is_empty())
            .unwrap_or(true);
        if effective_video_mode != "none" && has_v {
            map_args.extend([
                "-map".to_string(),
                format!("0:v:{}", tm.selected_video_stream.max(0)),
            ]);
        }
        if effective_audio_mode != "none" && has_a && tm.selected_audio_stream >= 0 {
            map_args.extend([
                "-map".to_string(),
                format!("0:a:{}", tm.selected_audio_stream),
            ]);
        }
        if !is_audio_only
            && !is_gif
            && has_s
            && matches!(sub_mode, "copy" | "mov_text")
            && tm.selected_subtitle_stream >= 0
        {
            map_args.extend([
                "-map".to_string(),
                format!("0:s:{}", tm.selected_subtitle_stream),
            ]);
        }
    }

    let v_spec = find_video_codec_spec(&config.video.codec);
    let use_two_pass = effective_video_mode == "encode"
        && !is_gif
        && config.video.two_pass
        && v_spec.supports_2pass
        && matches!(config.video.rate_control.as_str(), "vbr" | "cbr");
    if effective_video_mode == "encode"
        && config.video.two_pass
        && v_spec.supports_2pass
        && !matches!(config.video.rate_control.as_str(), "vbr" | "cbr")
    {
        messages.push(ValidationMessage::new(
            MessageLevel::Info,
            "2-Pass encoding applies to VBR/CBR target bitrate mode; CRF/Lossless uses single-pass.",
        ));
    }

    let mut assemble_output = |pass_num: Option<i32>| -> Vec<String> {
        let mut out = Vec::new();
        out.extend(trim_args_post.clone());
        if pass_num == Some(1) {
            if effective_video_mode != "none" {
                let idx = if tm.map_mode == "selected" {
                    tm.selected_video_stream.max(0)
                } else {
                    0
                };
                out.extend(["-map".to_string(), format!("0:v:{idx}")]);
            }
        } else {
            out.extend(map_args.clone());
        }

        if adv.threads > 0 {
            out.extend(["-threads".to_string(), adv.threads.to_string()]);
        }

        match effective_video_mode {
            "none" => out.push("-vn".to_string()),
            "copy" => out.extend(["-c:v".to_string(), "copy".to_string()]),
            _ => {
                if is_gif {
                    if let Some(first_vf) = vf_items.first() {
                        out.extend(["-vf".to_string(), first_vf.clone()]);
                    }
                    out.extend(["-loop".to_string(), "0".to_string()]);
                } else {
                    let (v_args, v_msgs) = build_video_codec_args(config, pass_num, "ffmpeg2pass");
                    if pass_num != Some(1) {
                        messages.extend(v_msgs);
                    }
                    out.extend(v_args);
                    if !vf_items.is_empty() {
                        out.extend(["-vf".to_string(), vf_items.join(",")]);
                    }
                }
            }
        }

        if pass_num == Some(1) {
            out.push("-an".to_string());
            out.push("-sn".to_string());
        } else {
            match effective_audio_mode {
                "none" => out.push("-an".to_string()),
                "copy" => out.extend(["-c:a".to_string(), "copy".to_string()]),
                _ => {
                    let a = &config.audio;
                    out.extend(["-c:a".to_string(), a.codec.clone()]);
                    if !matches!(a.codec.as_str(), "flac" | "pcm_s16le" | "alac") {
                        let a_spec = find_audio_codec_spec(&a.codec);
                        if a.rate_control == "vbr" && a_spec.supports_vbr {
                            out.extend(["-q:a".to_string(), a.vbr_quality.to_string()]);
                        } else {
                            out.extend(["-b:a".to_string(), format!("{}k", a.bitrate_kbps)]);
                        }
                    }
                    if !a.sample_rate.is_empty() {
                        out.extend(["-ar".to_string(), a.sample_rate.clone()]);
                    }
                    if !a.channels.is_empty() {
                        out.extend(["-ac".to_string(), a.channels.clone()]);
                    }
                    if !af_items.is_empty() {
                        out.extend(["-af".to_string(), af_items.join(",")]);
                    }
                }
            }

            if !is_audio_only && !is_gif {
                match sub_mode {
                    "none" | "burn" => out.push("-sn".to_string()),
                    "copy" => out.extend(["-c:s".to_string(), "copy".to_string()]),
                    "mov_text" => out.extend(["-c:s".to_string(), "mov_text".to_string()]),
                    _ => {}
                }
            } else if is_gif {
                out.push("-sn".to_string());
            }

            if tm.strip_metadata {
                out.extend(["-map_metadata".to_string(), "-1".to_string()]);
            }
            if !tm.copy_chapters && !is_audio_only && !is_gif {
                out.extend(["-map_chapters".to_string(), "-1".to_string()]);
            }
            if !tm.meta_title.trim().is_empty() {
                out.extend([
                    "-metadata".to_string(),
                    format!("title={}", tm.meta_title.trim()),
                ]);
            }
            if !tm.meta_artist.trim().is_empty() {
                out.extend([
                    "-metadata".to_string(),
                    format!("artist={}", tm.meta_artist.trim()),
                ]);
            }
            if !tm.meta_comment.trim().is_empty() {
                out.extend([
                    "-metadata".to_string(),
                    format!("comment={}", tm.meta_comment.trim()),
                ]);
            }
            if tm.faststart && container_spec.faststart {
                out.extend(["-movflags".to_string(), "+faststart".to_string()]);
            }
        }

        if !adv.extra_output_flags.trim().is_empty() {
            out.extend(split_extra_flags(&adv.extra_output_flags));
        }

        if pass_num == Some(1) {
            let null_sink = if shell == ShellStyle::Bash {
                "/dev/null"
            } else {
                "NUL"
            };
            out.extend(["-f".to_string(), "null".to_string(), null_sink.to_string()]);
        } else {
            out.push(output_path.clone());
        }
        out
    };

    let mut commands = Vec::new();
    let formatted_command = if use_two_pass {
        let mut p1_global = global_args.clone();
        if !p1_global.iter().any(|a| a == "-y") {
            p1_global.push("-y".to_string());
        }
        let mut cmd1 = p1_global;
        cmd1.extend(input_args.clone());
        cmd1.extend(assemble_output(Some(1)));

        let mut cmd2 = global_args;
        cmd2.extend(input_args);
        cmd2.extend(assemble_output(Some(2)));

        let s1 = format_command(&cmd1, shell, break_command);
        let s2 = format_command(&cmd2, shell, break_command);
        commands.push(cmd1);
        commands.push(cmd2);
        if shell == ShellStyle::PowerShell {
            if multiline_commands {
                format!("{s1}\nif ($?) {{\n{s2}\n}}")
            } else {
                format!("{s1}; if ($?) {{ {s2} }}")
            }
        } else if multiline_commands {
            format!("{s1} &&\n{s2}")
        } else {
            format!("{s1} && {s2}")
        }
    } else {
        let mut cmd = global_args;
        cmd.extend(input_args);
        cmd.extend(assemble_output(None));
        let s = format_command(&cmd, shell, break_command);
        commands.push(cmd);
        s
    };

    let mut seen = HashSet::new();
    let mut unique_msgs = Vec::new();
    for m in messages {
        if seen.insert(m.clone()) {
            unique_msgs.push(m);
        }
    }

    BuildResult {
        commands,
        formatted_command,
        messages: unique_msgs,
    }
}

fn normalized_path_key(path: &str) -> String {
    let abs = std::path::absolute(path).unwrap_or_else(|_| PathBuf::from(path));
    let s = abs.to_string_lossy();
    if cfg!(windows) {
        s.replace('/', "\\").to_ascii_lowercase()
    } else {
        s.into_owned()
    }
}

pub fn suggest_batch_output_path(
    input_path: &str,
    output_dir: &str,
    suffix: &str,
    ext_with_dot: &str,
) -> String {
    let inp = Path::new(input_path.trim());
    let stem = inp
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("output");
    let target_dir = if !output_dir.trim().is_empty() {
        PathBuf::from(output_dir.trim())
    } else if let Some(parent) = inp.parent().filter(|p| !p.as_os_str().is_empty()) {
        parent.to_path_buf()
    } else {
        PathBuf::new()
    };
    let clean_ext = if ext_with_dot.starts_with('.') {
        ext_with_dot.to_string()
    } else if ext_with_dot.is_empty() {
        String::new()
    } else {
        format!(".{ext_with_dot}")
    };
    target_dir
        .join(format!("{stem}{suffix}{clean_ext}"))
        .to_string_lossy()
        .into_owned()
}

pub struct BatchBuildOptions<'a> {
    pub inputs: &'a [String],
    pub probes: &'a HashMap<String, ProbeResult>,
    pub output_dir: &'a str,
    pub suffix: &'a str,
}

pub fn validate_and_build_batch(
    config: &EncodingConfig,
    batch: &BatchBuildOptions<'_>,
    ffmpeg_executable: &str,
    shell: ShellStyle,
    multiline_commands: bool,
    break_command: bool,
) -> BuildResult {
    if batch.inputs.is_empty() {
        return validate_and_build(
            config,
            None,
            ffmpeg_executable,
            shell,
            multiline_commands,
            break_command,
        );
    }
    if batch.inputs.len() == 1 {
        let mut single = config.clone();
        single.input_path = batch.inputs[0].clone();
        let probe = batch.probes.get(&single.input_path);
        return validate_and_build(
            &single,
            probe,
            ffmpeg_executable,
            shell,
            multiline_commands,
            break_command,
        );
    }

    let container_spec = find_container_spec(&config.container);
    let input_keys: HashSet<String> = batch
        .inputs
        .iter()
        .map(|p| normalized_path_key(p.trim()))
        .collect();
    let mut used_outputs: HashSet<String> = HashSet::new();
    let mut commands = Vec::new();
    let mut formatted_items = Vec::new();
    let mut seen_msgs: HashSet<ValidationMessage> = HashSet::new();
    let mut messages = Vec::new();
    let mut auto_disambiguated = false;

    for input_path in batch.inputs {
        let trimmed_in = input_path.trim();
        if trimmed_in.is_empty() {
            continue;
        }
        let mut candidate_out = suggest_batch_output_path(
            trimmed_in,
            batch.output_dir,
            batch.suffix,
            container_spec.ext,
        );
        let mut out_key = normalized_path_key(&candidate_out);
        if used_outputs.contains(&out_key)
            || (input_keys.contains(&out_key) && !same_filesystem_path(trimmed_in, &candidate_out))
        {
            auto_disambiguated = true;
            let mut n = 2usize;
            loop {
                let numbered_suffix = format!("_{n}{}", batch.suffix);
                let alt = suggest_batch_output_path(
                    trimmed_in,
                    batch.output_dir,
                    &numbered_suffix,
                    container_spec.ext,
                );
                let alt_key = normalized_path_key(&alt);
                if !used_outputs.contains(&alt_key) && !input_keys.contains(&alt_key) {
                    candidate_out = alt;
                    out_key = alt_key;
                    break;
                }
                n += 1;
            }
        }
        used_outputs.insert(out_key);

        let mut item_cfg = config.clone();
        item_cfg.input_path = trimmed_in.to_string();
        item_cfg.output_path = candidate_out;
        let probe = batch.probes.get(trimmed_in);
        let item_res = validate_and_build(
            &item_cfg,
            probe,
            ffmpeg_executable,
            shell,
            multiline_commands,
            break_command,
        );

        commands.extend(item_res.commands);
        formatted_items.push(item_res.formatted_command);

        let fname = Path::new(trimmed_in)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or(trimmed_in);
        for mut msg in item_res.messages {
            if msg.level == MessageLevel::Error && msg.message.contains("Output path") {
                msg.message = format!("[{fname}] {}", msg.message);
            }
            if seen_msgs.insert(msg.clone()) {
                messages.push(msg);
            }
        }
    }

    if auto_disambiguated {
        let info = ValidationMessage::new(
            MessageLevel::Info,
            "Duplicate output filenames in target folder were numbered automatically (_2, _3...).",
        );
        if seen_msgs.insert(info.clone()) {
            messages.push(info);
        }
    }

    if config.filters.subtitle_mode == "burn"
        && !config.filters.subtitle_burn_path.trim().is_empty()
        && !container_spec.audio_only
        && config.container != "gif"
    {
        let info = ValidationMessage::new(
            MessageLevel::Info,
            "Subtitle burn-in applies the chosen external subtitle file to every video in the batch.",
        );
        if seen_msgs.insert(info.clone()) {
            messages.push(info);
        }
    }

    let count_msg = ValidationMessage::new(
        MessageLevel::Info,
        format!(
            "Batch mode: {} files queued ({} {}).",
            formatted_items.len(),
            commands.len(),
            if commands.len() == 1 {
                "command"
            } else {
                "commands"
            }
        ),
    );
    messages.push(count_msg);

    let formatted_command = if multiline_commands {
        if break_command {
            formatted_items.join("\n\n")
        } else {
            formatted_items.join("\n")
        }
    } else if shell == ShellStyle::PowerShell {
        formatted_items.join("; ")
    } else if config.trim_mux.overwrite == "skip" {
        if shell == ShellStyle::Cmd {
            formatted_items.join(" & ")
        } else {
            formatted_items.join("; ")
        }
    } else {
        formatted_items.join(" && ")
    };

    BuildResult {
        commands,
        formatted_command,
        messages,
    }
}
