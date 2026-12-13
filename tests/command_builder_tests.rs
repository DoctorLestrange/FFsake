use ffsake::command_builder::{
    compute_even_aspect_dimension, escape_filter_path, parse_timestamp_seconds, quote_arg,
    suggest_batch_output_path, validate_and_build, validate_and_build_batch, BatchBuildOptions,
    MessageLevel, ShellStyle,
};
use ffsake::models::{
    AdvancedConfig, AudioConfig, EncodingConfig, FilterConfig, ProbeResult, StreamInfo,
    TrimMuxConfig, VideoConfig,
};
use std::collections::HashMap;

#[test]
fn test_parse_timestamp_seconds() {
    assert_eq!(parse_timestamp_seconds("12.5"), Some(12.5));
    assert_eq!(parse_timestamp_seconds("01:30"), Some(90.0));
    assert_eq!(parse_timestamp_seconds("01:02:03.5"), Some(3723.5));
    assert_eq!(parse_timestamp_seconds("00:75"), None);
    assert_eq!(parse_timestamp_seconds("bad"), None);
}

#[test]
fn test_escape_filter_path_windows() {
    let escaped = escape_filter_path(r"C:\Users\Test's Folder\subs.srt");
    assert_eq!(escaped, r"'C\:/Users/Test\'s Folder/subs.srt'");
}

#[test]
fn test_shell_quoting_special_chars() {
    assert_eq!(
        quote_arg("simple.mp4", ShellStyle::PowerShell),
        "simple.mp4"
    );
    assert_eq!(
        quote_arg("my $video (1).mp4", ShellStyle::PowerShell),
        "'my $video (1).mp4'"
    );
    assert_eq!(quote_arg("it's.mp4", ShellStyle::PowerShell), "'it''s.mp4'");
    assert_eq!(
        quote_arg("my video.mp4", ShellStyle::Cmd),
        "\"my video.mp4\""
    );
    assert_eq!(
        quote_arg("my $video.mp4", ShellStyle::Bash),
        "'my $video.mp4'"
    );
}

#[test]
fn test_standard_h264_command_order() {
    let cfg = EncodingConfig {
        input_path: "clip.mov".into(),
        output_path: "clip_encoded.mp4".into(),
        container: "mp4".into(),
        video: VideoConfig {
            mode: "encode".into(),
            codec: "libx264".into(),
            rate_control: "crf".into(),
            crf: 19,
            preset: "slow".into(),
            pix_fmt: "yuv420p".into(),
            ..Default::default()
        },
        audio: AudioConfig {
            mode: "encode".into(),
            codec: "aac".into(),
            bitrate_kbps: 192,
            loudnorm: true,
            ..Default::default()
        },
        filters: FilterConfig {
            scale_preset: "1920x-2".into(),
            scale_algo: "lanczos".into(),
            subtitle_mode: "mov_text".into(),
            ..Default::default()
        },
        trim_mux: TrimMuxConfig {
            faststart: true,
            overwrite: "overwrite".into(),
            ..Default::default()
        },
        advanced: AdvancedConfig {
            hwaccel: "auto".into(),
            ..Default::default()
        },
    };
    let res = validate_and_build(&cfg, None, "ffmpeg", ShellStyle::PowerShell, false, false);
    assert!(!res.has_errors());
    let cmd = &res.commands[0];
    let hw = cmd.iter().position(|x| x == "-hwaccel").unwrap();
    let inp = cmd.iter().position(|x| x == "-i").unwrap();
    let cv = cmd.iter().position(|x| x == "-c:v").unwrap();
    assert!(hw < inp && inp < cv);
    assert!(cmd.windows(2).any(|w| w == ["-crf", "19"]));
    assert!(cmd
        .windows(2)
        .any(|w| w[0] == "-vf" && w[1].contains("scale=1920:-2:flags=lanczos")));
    assert!(cmd
        .windows(2)
        .any(|w| w[0] == "-af" && w[1].contains("loudnorm=")));
    assert!(cmd.windows(2).any(|w| w == ["-movflags", "+faststart"]));
    assert_eq!(cmd.last().unwrap(), "clip_encoded.mp4");
}

#[test]
fn test_codec_specific_flags() {
    let vp9_cfg = EncodingConfig {
        input_path: "in.mp4".into(),
        output_path: "out.webm".into(),
        container: "webm".into(),
        video: VideoConfig {
            mode: "encode".into(),
            codec: "libvpx-vp9".into(),
            rate_control: "crf".into(),
            crf: 31,
            preset: "2".into(),
            ..Default::default()
        },
        audio: AudioConfig {
            mode: "encode".into(),
            codec: "libopus".into(),
            bitrate_kbps: 128,
            ..Default::default()
        },
        filters: FilterConfig {
            subtitle_mode: "none".into(),
            ..Default::default()
        },
        trim_mux: TrimMuxConfig {
            faststart: false,
            ..Default::default()
        },
        ..Default::default()
    };
    let vp9_cmd = &validate_and_build(&vp9_cfg, None, "ffmpeg", ShellStyle::PowerShell, true, true)
        .commands[0];
    assert!(vp9_cmd.contains(&"-crf".to_string()));
    assert!(vp9_cmd.windows(2).any(|w| w == ["-b:v", "0"]));
    assert!(vp9_cmd.contains(&"-row-mt".to_string()));
    assert!(!vp9_cmd.contains(&"-movflags".to_string()));

    let nv_cfg = EncodingConfig {
        input_path: "in.mp4".into(),
        output_path: "out.mp4".into(),
        container: "mp4".into(),
        video: VideoConfig {
            mode: "encode".into(),
            codec: "h264_nvenc".into(),
            rate_control: "cq".into(),
            crf: 21,
            preset: "p5".into(),
            ..Default::default()
        },
        ..Default::default()
    };
    let nv_cmd = &validate_and_build(&nv_cfg, None, "ffmpeg", ShellStyle::PowerShell, true, true)
        .commands[0];
    assert!(!nv_cmd.contains(&"-crf".to_string()));
    assert!(nv_cmd.windows(2).any(|w| w == ["-cq", "21"]));
    assert!(nv_cmd.windows(2).any(|w| w == ["-rc", "vbr"]));
}

#[test]
fn test_two_pass_and_negative_multiline_pairing() {
    let cfg = EncodingConfig {
        input_path: "in.mp4".into(),
        output_path: "out.mp4".into(),
        container: "mp4".into(),
        video: VideoConfig {
            mode: "encode".into(),
            codec: "libx264".into(),
            rate_control: "vbr".into(),
            bitrate_kbps: 4000,
            two_pass: true,
            ..Default::default()
        },
        trim_mux: TrimMuxConfig {
            strip_metadata: true,
            copy_chapters: false,
            ..Default::default()
        },
        ..Default::default()
    };
    let res_ps = validate_and_build(&cfg, None, "ffmpeg", ShellStyle::PowerShell, true, true);
    assert_eq!(res_ps.commands.len(), 2);
    assert_eq!(res_ps.commands[0].last().unwrap(), "NUL");
    assert!(res_ps.formatted_command.contains("if ($?)"));
    assert!(res_ps.formatted_command.contains("`\n"));
    assert!(res_ps.formatted_command.contains("-map_metadata -1"));
    assert!(res_ps.formatted_command.contains("-map_chapters -1"));

    let res_ps_single_line =
        validate_and_build(&cfg, None, "ffmpeg", ShellStyle::PowerShell, false, false);
    assert!(res_ps_single_line.formatted_command.contains("; if ($?)"));
    assert!(!res_ps_single_line.formatted_command.contains('\n'));

    let res_bash = validate_and_build(&cfg, None, "ffmpeg", ShellStyle::Bash, false, false);
    assert_eq!(res_bash.commands[0].last().unwrap(), "/dev/null");
    assert!(res_bash.formatted_command.contains("&&"));
    assert!(!res_bash.formatted_command.contains('\n'));
}

#[test]
fn test_same_path_fps_opus_gif_and_scaling_validations() {
    let same = EncodingConfig {
        input_path: "sample.mp4".into(),
        output_path: "sample.mp4".into(),
        ..Default::default()
    };
    assert!(
        validate_and_build(&same, None, "ffmpeg", ShellStyle::PowerShell, true, false).has_errors()
    );

    let bad_fps = EncodingConfig {
        input_path: "a.mp4".into(),
        output_path: "b.mp4".into(),
        video: VideoConfig {
            fps: "bad".into(),
            ..Default::default()
        },
        ..Default::default()
    };
    assert!(validate_and_build(
        &bad_fps,
        None,
        "ffmpeg",
        ShellStyle::PowerShell,
        true,
        false
    )
    .has_errors());

    let opus_44k = EncodingConfig {
        input_path: "a.wav".into(),
        output_path: "b.ogg".into(),
        container: "ogg".into(),
        audio: AudioConfig {
            mode: "encode".into(),
            codec: "libopus".into(),
            sample_rate: "44100".into(),
            ..Default::default()
        },
        ..Default::default()
    };
    assert!(validate_and_build(
        &opus_44k,
        None,
        "ffmpeg",
        ShellStyle::PowerShell,
        true,
        false
    )
    .messages
    .iter()
    .any(|m| m.level == MessageLevel::Warning && m.message.contains("libopus")));

    assert_eq!(
        compute_even_aspect_dimension(1080, 1920, 800, "height"),
        2592
    );
    assert_eq!(compute_even_aspect_dimension(960, 1920, 800, "width"), 400);

    let portrait = ProbeResult {
        file_path: "vert.mp4".into(),
        streams: vec![StreamInfo {
            index: 0,
            codec_type: "video".into(),
            width: 1080,
            height: 1920,
            ..Default::default()
        }],
        ..Default::default()
    };
    let port_scale = EncodingConfig {
        input_path: "vert.mp4".into(),
        output_path: "out.mp4".into(),
        filters: FilterConfig {
            scale_preset: "720p".into(),
            scale_policy: "downscale_only".into(),
            scale_algo: "lanczos".into(),
            ..Default::default()
        },
        ..Default::default()
    };
    let res = validate_and_build(
        &port_scale,
        Some(&portrait),
        "ffmpeg",
        ShellStyle::PowerShell,
        true,
        false,
    );
    assert!(res.commands[0]
        .windows(2)
        .any(|w| w[0] == "-vf" && w[1] == r"scale=trunc(min(720\,iw)/2)*2:-2:flags=lanczos"));
}

#[test]
fn test_batch_command_construction_and_shells() {
    let p_clips = std::path::Path::new("clips");
    let p_other = std::path::Path::new("other");
    let p_exports = std::path::Path::new("exports");

    let f1 = p_clips.join("landscape.mp4").to_string_lossy().into_owned();
    let f2 = p_clips.join("portrait.mov").to_string_lossy().into_owned();
    let f3 = p_other.join("landscape.mp4").to_string_lossy().into_owned();
    let exports_dir = p_exports.to_string_lossy().into_owned();

    let mut probes = HashMap::new();
    probes.insert(
        f1.clone(),
        ProbeResult {
            file_path: f1.clone(),
            streams: vec![StreamInfo {
                index: 0,
                codec_type: "video".into(),
                width: 3840,
                height: 2160,
                ..Default::default()
            }],
            ..Default::default()
        },
    );
    probes.insert(
        f2.clone(),
        ProbeResult {
            file_path: f2.clone(),
            streams: vec![StreamInfo {
                index: 0,
                codec_type: "video".into(),
                width: 1080,
                height: 1920,
                ..Default::default()
            }],
            ..Default::default()
        },
    );

    let cfg = EncodingConfig {
        container: "mp4".into(),
        filters: FilterConfig {
            scale_preset: "720p".into(),
            scale_policy: "downscale_only".into(),
            scale_algo: "lanczos".into(),
            subtitle_mode: "mov_text".into(),
            ..Default::default()
        },
        ..Default::default()
    };

    let inputs = vec![f1.clone(), f2, f3.clone()];
    // 1. Multi-line OFF, Break Command OFF => separated by ';' on one line
    let ps = validate_and_build_batch(
        &cfg,
        &BatchBuildOptions {
            inputs: &inputs,
            probes: &probes,
            output_dir: &exports_dir,
            suffix: "_encoded",
        },
        "ffmpeg",
        ShellStyle::PowerShell,
        false,
        false,
    );
    assert!(!ps.has_errors());
    assert_eq!(ps.commands.len(), 3);
    assert!(ps.formatted_command.contains("; "));
    assert!(!ps.formatted_command.contains('\n'));
    // Landscape scales by height (-2:H), portrait scales by width (W:-2)
    assert!(ps.commands[0]
        .windows(2)
        .any(|w| w[0] == "-vf" && w[1] == r"scale=-2:trunc(min(720\,ih)/2)*2:flags=lanczos"));
    assert!(ps.commands[1]
        .windows(2)
        .any(|w| w[0] == "-vf" && w[1] == r"scale=trunc(min(720\,iw)/2)*2:-2:flags=lanczos"));
    // Duplicate filename across directories in shared folder gets auto-disambiguated
    assert_eq!(
        ps.commands[0].last().unwrap(),
        &suggest_batch_output_path(&f1, &exports_dir, "_encoded", ".mp4")
    );
    assert_eq!(
        ps.commands[2].last().unwrap(),
        &suggest_batch_output_path(&f3, &exports_dir, "_2_encoded", ".mp4")
    );

    // 2. Multi-line ON, Break Command OFF => one complete command per line
    let ps_multi_only = validate_and_build_batch(
        &cfg,
        &BatchBuildOptions {
            inputs: &inputs,
            probes: &probes,
            output_dir: "",
            suffix: "_encoded",
        },
        "ffmpeg",
        ShellStyle::PowerShell,
        true,
        false,
    );
    assert_eq!(ps_multi_only.formatted_command.lines().count(), 3);
    assert!(!ps_multi_only.formatted_command.contains("`\n"));

    // 3. Multi-line ON, Break Command ON => flags broken across lines AND commands separated
    let bash_multi_broken = validate_and_build_batch(
        &cfg,
        &BatchBuildOptions {
            inputs: &inputs,
            probes: &probes,
            output_dir: "",
            suffix: "_encoded",
        },
        "ffmpeg",
        ShellStyle::Bash,
        true,
        true,
    );
    assert!(bash_multi_broken.formatted_command.contains(" \\\n"));
    assert!(bash_multi_broken.formatted_command.contains("\n\n"));

    // 4. Empty suffix + same folder + same extension triggers same-path error with filename
    let conflict = validate_and_build_batch(
        &cfg,
        &BatchBuildOptions {
            inputs: &inputs,
            probes: &probes,
            output_dir: "",
            suffix: "",
        },
        "ffmpeg",
        ShellStyle::Cmd,
        false,
        false,
    );
    assert!(conflict.has_errors());
    assert!(conflict
        .messages
        .iter()
        .any(|m| m.level == MessageLevel::Error && m.message.contains("[landscape.mp4]")));

    // 5. Global error (bad start time) deduplicates cleanly without repeating per filename
    let mut bad_trim_cfg = cfg.clone();
    bad_trim_cfg.trim_mux.trim_enabled = true;
    bad_trim_cfg.trim_mux.start_time = "invalid".into();
    let bad_trim = validate_and_build_batch(
        &bad_trim_cfg,
        &BatchBuildOptions {
            inputs: &inputs,
            probes: &probes,
            output_dir: &exports_dir,
            suffix: "_encoded",
        },
        "ffmpeg",
        ShellStyle::PowerShell,
        true,
        false,
    );
    assert!(bad_trim.has_errors());
    assert_eq!(
        bad_trim
            .messages
            .iter()
            .filter(|m| m.level == MessageLevel::Error)
            .count(),
        1
    );
}
