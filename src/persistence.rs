use crate::models::{
    AdvancedConfig, AppSettings, AudioConfig, EncodingConfig, FilterConfig, Profile, TrimMuxConfig,
    VideoConfig,
};
use std::path::{Path, PathBuf};

pub fn default_config_dir() -> PathBuf {
    if let Some(base) = dirs::config_dir() {
        return base.join("FFsake");
    }
    PathBuf::from(".ffsake")
}

pub fn get_builtin_profiles() -> Vec<Profile> {
    vec![
        Profile {
            name: "Balanced H.264 (MP4)".to_string(),
            description: "Universal H.264 + AAC MP4 with CRF 20 and web faststart.".to_string(),
            builtin: true,
            config: EncodingConfig {
                container: "mp4".to_string(),
                video: VideoConfig {
                    mode: "encode".to_string(),
                    codec: "libx264".to_string(),
                    rate_control: "crf".to_string(),
                    crf: 20,
                    preset: "medium".to_string(),
                    pix_fmt: "yuv420p".to_string(),
                    ..Default::default()
                },
                audio: AudioConfig {
                    mode: "encode".to_string(),
                    codec: "aac".to_string(),
                    rate_control: "cbr".to_string(),
                    bitrate_kbps: 192,
                    ..Default::default()
                },
                filters: FilterConfig {
                    subtitle_mode: "mov_text".to_string(),
                    ..Default::default()
                },
                trim_mux: TrimMuxConfig {
                    faststart: true,
                    ..Default::default()
                },
                ..Default::default()
            },
        },
        Profile {
            name: "High Efficiency HEVC (MP4)".to_string(),
            description: "Compact H.265 CRF 24 with hvc1 tag for Apple & modern devices."
                .to_string(),
            builtin: true,
            config: EncodingConfig {
                container: "mp4".to_string(),
                video: VideoConfig {
                    mode: "encode".to_string(),
                    codec: "libx265".to_string(),
                    rate_control: "crf".to_string(),
                    crf: 24,
                    preset: "medium".to_string(),
                    pix_fmt: "yuv420p".to_string(),
                    hevc_hvc1_tag: true,
                    ..Default::default()
                },
                audio: AudioConfig {
                    mode: "encode".to_string(),
                    codec: "aac".to_string(),
                    rate_control: "cbr".to_string(),
                    bitrate_kbps: 192,
                    ..Default::default()
                },
                filters: FilterConfig {
                    subtitle_mode: "mov_text".to_string(),
                    ..Default::default()
                },
                trim_mux: TrimMuxConfig {
                    faststart: true,
                    ..Default::default()
                },
                ..Default::default()
            },
        },
        Profile {
            name: "Modern AV1 (SVT-AV1 MKV)".to_string(),
            description: "High compression 10-bit AV1 with Opus audio in Matroska.".to_string(),
            builtin: true,
            config: EncodingConfig {
                container: "mkv".to_string(),
                video: VideoConfig {
                    mode: "encode".to_string(),
                    codec: "libsvtav1".to_string(),
                    rate_control: "crf".to_string(),
                    crf: 28,
                    preset: "6".to_string(),
                    pix_fmt: "yuv420p10le".to_string(),
                    ..Default::default()
                },
                audio: AudioConfig {
                    mode: "encode".to_string(),
                    codec: "libopus".to_string(),
                    rate_control: "cbr".to_string(),
                    bitrate_kbps: 128,
                    ..Default::default()
                },
                filters: FilterConfig {
                    subtitle_mode: "copy".to_string(),
                    ..Default::default()
                },
                trim_mux: TrimMuxConfig {
                    faststart: false,
                    ..Default::default()
                },
                ..Default::default()
            },
        },
        Profile {
            name: "Web Ready VP9 (WebM)".to_string(),
            description: "HTML5 WebM VP9 + Opus suitable for web embedding.".to_string(),
            builtin: true,
            config: EncodingConfig {
                container: "webm".to_string(),
                video: VideoConfig {
                    mode: "encode".to_string(),
                    codec: "libvpx-vp9".to_string(),
                    rate_control: "crf".to_string(),
                    crf: 30,
                    preset: "2".to_string(),
                    pix_fmt: "yuv420p".to_string(),
                    ..Default::default()
                },
                audio: AudioConfig {
                    mode: "encode".to_string(),
                    codec: "libopus".to_string(),
                    rate_control: "cbr".to_string(),
                    bitrate_kbps: 128,
                    ..Default::default()
                },
                filters: FilterConfig {
                    subtitle_mode: "none".to_string(),
                    ..Default::default()
                },
                trim_mux: TrimMuxConfig {
                    faststart: false,
                    ..Default::default()
                },
                ..Default::default()
            },
        },
        Profile {
            name: "NVIDIA NVENC Fast H.264".to_string(),
            description: "GPU-accelerated H.264 constant quality for fast transcoding.".to_string(),
            builtin: true,
            config: EncodingConfig {
                container: "mp4".to_string(),
                video: VideoConfig {
                    mode: "encode".to_string(),
                    codec: "h264_nvenc".to_string(),
                    rate_control: "cq".to_string(),
                    crf: 21,
                    preset: "p5".to_string(),
                    tune: "hq".to_string(),
                    pix_fmt: "yuv420p".to_string(),
                    ..Default::default()
                },
                audio: AudioConfig {
                    mode: "encode".to_string(),
                    codec: "aac".to_string(),
                    rate_control: "cbr".to_string(),
                    bitrate_kbps: 192,
                    ..Default::default()
                },
                filters: FilterConfig {
                    subtitle_mode: "mov_text".to_string(),
                    ..Default::default()
                },
                trim_mux: TrimMuxConfig {
                    faststart: true,
                    ..Default::default()
                },
                advanced: AdvancedConfig {
                    hwaccel: "cuda".to_string(),
                    ..Default::default()
                },
                ..Default::default()
            },
        },
        Profile {
            name: "Lossless Remux (Stream Copy)".to_string(),
            description: "Zero re-encoding: copies video and audio streams cleanly.".to_string(),
            builtin: true,
            config: EncodingConfig {
                container: "mp4".to_string(),
                video: VideoConfig {
                    mode: "copy".to_string(),
                    ..Default::default()
                },
                audio: AudioConfig {
                    mode: "copy".to_string(),
                    ..Default::default()
                },
                filters: FilterConfig {
                    subtitle_mode: "copy".to_string(),
                    ..Default::default()
                },
                trim_mux: TrimMuxConfig {
                    faststart: true,
                    ..Default::default()
                },
                ..Default::default()
            },
        },
        Profile {
            name: "ProRes 422 HQ (Editing MOV)".to_string(),
            description: "Mezzanine editing format with uncompressed 16-bit PCM audio.".to_string(),
            builtin: true,
            config: EncodingConfig {
                container: "mov".to_string(),
                video: VideoConfig {
                    mode: "encode".to_string(),
                    codec: "prores_ks".to_string(),
                    profile: "3".to_string(),
                    pix_fmt: "yuv422p10le".to_string(),
                    ..Default::default()
                },
                audio: AudioConfig {
                    mode: "encode".to_string(),
                    codec: "pcm_s16le".to_string(),
                    ..Default::default()
                },
                filters: FilterConfig {
                    subtitle_mode: "none".to_string(),
                    ..Default::default()
                },
                trim_mux: TrimMuxConfig {
                    faststart: false,
                    ..Default::default()
                },
                ..Default::default()
            },
        },
        Profile {
            name: "Extract Audio (MP3 320k)".to_string(),
            description: "Strip video and save high-bitrate 320 kb/s MP3 audio.".to_string(),
            builtin: true,
            config: EncodingConfig {
                container: "mp3".to_string(),
                video: VideoConfig {
                    mode: "none".to_string(),
                    ..Default::default()
                },
                audio: AudioConfig {
                    mode: "encode".to_string(),
                    codec: "libmp3lame".to_string(),
                    rate_control: "cbr".to_string(),
                    bitrate_kbps: 320,
                    ..Default::default()
                },
                filters: FilterConfig {
                    subtitle_mode: "none".to_string(),
                    ..Default::default()
                },
                trim_mux: TrimMuxConfig {
                    faststart: false,
                    ..Default::default()
                },
                ..Default::default()
            },
        },
        Profile {
            name: "Animated GIF (720p 15fps)".to_string(),
            description: "High-quality palette-generated looping GIF scaled to 720p.".to_string(),
            builtin: true,
            config: EncodingConfig {
                container: "gif".to_string(),
                video: VideoConfig {
                    mode: "encode".to_string(),
                    codec: "gif".to_string(),
                    fps: "15".to_string(),
                    pix_fmt: String::new(),
                    ..Default::default()
                },
                audio: AudioConfig {
                    mode: "none".to_string(),
                    ..Default::default()
                },
                filters: FilterConfig {
                    scale_preset: "720p".to_string(),
                    scale_algo: "lanczos".to_string(),
                    subtitle_mode: "none".to_string(),
                    ..Default::default()
                },
                trim_mux: TrimMuxConfig {
                    faststart: false,
                    ..Default::default()
                },
                ..Default::default()
            },
        },
    ]
}

pub struct PersistenceManager {
    pub config_dir: PathBuf,
    pub settings_file: PathBuf,
    pub profiles_file: PathBuf,
}

impl PersistenceManager {
    pub fn new(config_dir: Option<PathBuf>) -> Self {
        let dir = config_dir.unwrap_or_else(default_config_dir);
        let settings_file = dir.join("settings.json");
        let profiles_file = dir.join("profiles.json");
        Self {
            config_dir: dir,
            settings_file,
            profiles_file,
        }
    }

    fn write_atomic(target: &Path, content: &str) -> std::io::Result<()> {
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let tmp = target.with_extension("json.tmp");
        std::fs::write(&tmp, content)?;
        std::fs::rename(&tmp, target)?;
        Ok(())
    }

    pub fn load_settings(&self) -> AppSettings {
        let Ok(raw) = std::fs::read_to_string(&self.settings_file) else {
            return AppSettings::default();
        };
        serde_json::from_str::<AppSettings>(&raw)
            .map(AppSettings::normalized)
            .unwrap_or_default()
    }

    pub fn save_settings(&self, settings: &AppSettings) -> std::io::Result<()> {
        let json = serde_json::to_string_pretty(settings).map_err(std::io::Error::other)?;
        Self::write_atomic(&self.settings_file, &json)
    }

    pub fn runner_settings_file(&self) -> PathBuf {
        self.config_dir.join("runner_settings.json")
    }

    pub fn load_runner_settings(&self) -> crate::models::RunnerSettings {
        let path = self.runner_settings_file();
        if let Ok(raw) = std::fs::read_to_string(&path) {
            if let Ok(parsed) = serde_json::from_str::<crate::models::RunnerSettings>(&raw) {
                return parsed.normalized();
            }
        }
        let main = self.load_settings();
        crate::models::RunnerSettings {
            theme: main.theme,
            ffmpeg_path: main.ffmpeg_path,
            ffprobe_path: main.ffprobe_path,
            ..Default::default()
        }
        .normalized()
    }

    pub fn save_runner_settings(
        &self,
        settings: &crate::models::RunnerSettings,
    ) -> std::io::Result<()> {
        let json = serde_json::to_string_pretty(settings).map_err(std::io::Error::other)?;
        Self::write_atomic(&self.runner_settings_file(), &json)
    }

    pub fn load_custom_profiles(&self) -> Vec<Profile> {
        let Ok(raw) = std::fs::read_to_string(&self.profiles_file) else {
            return Vec::new();
        };
        let Ok(mut list) = serde_json::from_str::<Vec<Profile>>(&raw) else {
            return Vec::new();
        };
        for p in &mut list {
            p.builtin = false;
        }
        list
    }

    pub fn save_custom_profiles(&self, profiles: &[Profile]) -> std::io::Result<()> {
        let custom_only: Vec<&Profile> = profiles.iter().filter(|p| !p.builtin).collect();
        let json = serde_json::to_string_pretty(&custom_only).map_err(std::io::Error::other)?;
        Self::write_atomic(&self.profiles_file, &json)
    }

    pub fn load_all_profiles(&self) -> Vec<Profile> {
        let mut all = get_builtin_profiles();
        all.extend(self.load_custom_profiles());
        all
    }

    pub fn upsert_custom_profile(
        &self,
        name: &str,
        description: &str,
        config: &EncodingConfig,
    ) -> std::io::Result<Vec<Profile>> {
        let clean = name.trim().to_string();
        let mut customs = self.load_custom_profiles();
        let new_prof = Profile {
            name: clean.clone(),
            description: description.trim().to_string(),
            config: config.without_paths(),
            builtin: false,
        };
        if let Some(existing) = customs
            .iter_mut()
            .find(|p| p.name.eq_ignore_ascii_case(&clean))
        {
            *existing = new_prof;
        } else {
            customs.push(new_prof);
        }
        self.save_custom_profiles(&customs)?;
        let mut all = get_builtin_profiles();
        all.extend(customs);
        Ok(all)
    }

    pub fn delete_custom_profile(&self, name: &str) -> std::io::Result<Vec<Profile>> {
        let clean = name.trim();
        let customs: Vec<Profile> = self
            .load_custom_profiles()
            .into_iter()
            .filter(|p| !p.name.eq_ignore_ascii_case(clean))
            .collect();
        self.save_custom_profiles(&customs)?;
        let mut all = get_builtin_profiles();
        all.extend(customs);
        Ok(all)
    }

    pub fn restore_default_settings(&self) -> std::io::Result<AppSettings> {
        let defaults = AppSettings::default();
        self.save_settings(&defaults)?;
        Ok(defaults)
    }

    pub fn restore_all_defaults(&self) -> std::io::Result<(AppSettings, Vec<Profile>)> {
        let defaults = AppSettings::default();
        self.save_settings(&defaults)?;
        self.save_custom_profiles(&[])?;
        Ok((defaults, get_builtin_profiles()))
    }
}
