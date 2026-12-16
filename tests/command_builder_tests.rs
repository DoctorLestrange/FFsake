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

fn build_video_cmd(
    video: VideoConfig,
    container: &str,
) -> (
    String,
    Vec<String>,
    Vec<ffsake::command_builder::ValidationMessage>,
) {
    let cfg = EncodingConfig {
        input_path: "clip.mp4".into(),
        output_path: format!("out.{container}"),
        container: container.into(),
        video,
        audio: AudioConfig {
            mode: "none".into(),
            ..Default::default()
        },
        ..Default::default()
    };
    let res = validate_and_build(&cfg, None, "ffmpeg", ShellStyle::Bash, false, false);
    let first_pass = res.commands.first().cloned().unwrap_or_default();
    (res.formatted_command, first_pass, res.messages)
}

#[test]
fn test_encoder_library_tuning_flags() {
    // 1a. libx265: lossless + SAO + comma-separated deblock + AQ + psy + bframes + ref + lookahead + custom
    let (_, args265_lossless, msgs265_l) = build_video_cmd(
        VideoConfig {
            codec: "libx265".into(),
            rate_control: "lossless".into(),
            sao_mode: "limited".into(),
            deblock_mode: "custom".into(),
            deblock_alpha: -1,
            deblock_beta: -2,
            aq_mode: "3".into(),
            aq_strength: "0.85".into(),
            psy_rd: "2.0".into(),
            psy_rdoq: "1.2".into(),
            bframes: 6,
            ref_frames: 5,
            lookahead: 40,
            codec_params: "strong-intra-smoothing=0:cutree=1".into(),
            ..Default::default()
        },
        "mkv",
    );
    assert!(!msgs265_l.iter().any(|m| m.level == MessageLevel::Error));
    assert_eq!(
        args265_lossless
            .iter()
            .filter(|a| *a == "-x265-params")
            .count(),
        1
    );
    let l_pos = args265_lossless
        .iter()
        .position(|a| a == "-x265-params")
        .unwrap();
    let l_val = &args265_lossless[l_pos + 1];
    for expected in [
        "lossless=1",
        "sao=1",
        "limit-sao=1",
        "deblock=-1,-2",
        "aq-mode=3",
        "aq-strength=0.85",
        "psy-rd=2.0",
        "psy-rdoq=1.2",
        "bframes=6",
        "ref=5",
        "rc-lookahead=40",
        "strong-intra-smoothing=0",
        "cutree=1",
    ] {
        assert!(l_val.contains(expected), "missing {expected} in {l_val}");
    }

    // 1b. libx265: 2-pass VBR merges pass/stats with library params into one -x265-params
    let x265_2p = VideoConfig {
        codec: "libx265".into(),
        rate_control: "vbr".into(),
        bitrate_kbps: 4000,
        sao_mode: "off".into(),
        deblock_mode: "off".into(),
        bframes: 4,
        two_pass: true,
        codec_params: "cutree=1".into(),
        ..Default::default()
    };
    let res265 = validate_and_build(
        &EncodingConfig {
            input_path: "clip.mp4".into(),
            output_path: "out.mkv".into(),
            container: "mkv".into(),
            video: x265_2p,
            audio: AudioConfig {
                mode: "none".into(),
                ..Default::default()
            },
            ..Default::default()
        },
        None,
        "ffmpeg",
        ShellStyle::Bash,
        true,
        false,
    );
    assert!(!res265.has_errors());
    assert_eq!(res265.commands.len(), 2);
    for (idx, args) in res265.commands.iter().enumerate() {
        let count_x265_params = args.iter().filter(|a| *a == "-x265-params").count();
        assert_eq!(
            count_x265_params, 1,
            "expected exactly 1 merged -x265-params flag"
        );
        let pos = args.iter().position(|a| a == "-x265-params").unwrap();
        let val = &args[pos + 1];
        assert!(val.contains("sao=0"));
        assert!(val.contains("no-deblock=1"));
        assert!(val.contains("bframes=4"));
        assert!(val.contains("cutree=1"));
        assert!(val.contains(&format!("pass={}", idx + 1)));
    }

    // Warn on out-of-range x265 aq-strength / psy-rd / psy-rdoq and clamp ref <= 8
    let (_, args265_range, warn_range) = build_video_cmd(
        VideoConfig {
            codec: "libx265".into(),
            aq_strength: "4.5".into(),
            psy_rd: "6.0".into(),
            psy_rdoq: "60.0".into(),
            ref_frames: 12,
            ..Default::default()
        },
        "mkv",
    );
    assert!(warn_range.iter().any(|m| m.message.contains("AQ Strength")));
    assert!(warn_range.iter().any(|m| m.message.contains("Psy-RD")));
    assert!(warn_range.iter().any(|m| m.message.contains("Psy-RDOQ")));
    assert!(warn_range
        .iter()
        .any(|m| m.message.contains("8 reference frames")));
    let r_pos = args265_range
        .iter()
        .position(|a| a == "-x265-params")
        .unwrap();
    assert_eq!(args265_range[r_pos + 1], "ref=8");

    // Warn when colon is mistakenly used for deblock offset inside custom x265 params
    let (_, _, warn_msgs) = build_video_cmd(
        VideoConfig {
            codec: "libx265".into(),
            codec_params: "deblock=-1:-1".into(),
            ..Default::default()
        },
        "mkv",
    );
    assert!(warn_msgs
        .iter()
        .any(|m| m.level == MessageLevel::Warning && m.message.contains("comma")));

    // 2. libx264: -deblock alpha:beta + -aq-mode + -aq-strength + -psy-rd + -bf/-refs/-rc-lookahead + -x264-params
    let (cmd264, args264, _) = build_video_cmd(
        VideoConfig {
            codec: "libx264".into(),
            deblock_mode: "custom".into(),
            deblock_alpha: -1,
            deblock_beta: 0,
            aq_mode: "3".into(),
            aq_strength: "0.8".into(),
            psy_rd: "1.0:0.15".into(),
            bframes: 4,
            ref_frames: 4,
            lookahead: 45,
            codec_params: "mbtree=1".into(),
            ..Default::default()
        },
        "mp4",
    );
    assert!(args264.windows(2).any(|w| w == ["-deblock", "-1:0"]));
    assert!(args264.windows(2).any(|w| w == ["-aq-mode", "3"]));
    assert!(args264.windows(2).any(|w| w == ["-aq-strength", "0.8"]));
    assert!(args264.windows(2).any(|w| w == ["-psy-rd", "1.0:0.15"]));
    assert!(args264.windows(2).any(|w| w == ["-bf", "4"]));
    assert!(args264.windows(2).any(|w| w == ["-refs", "4"]));
    assert!(args264.windows(2).any(|w| w == ["-rc-lookahead", "45"]));
    assert!(cmd264.contains("-x264-params mbtree=1"));

    // 3. libsvtav1: tune + DLF + CDEF + restoration + AQ + lookahead + film-grain + custom params merged
    let (_, args_svt, _) = build_video_cmd(
        VideoConfig {
            codec: "libsvtav1".into(),
            tune: "0".into(),
            deblock_mode: "off".into(),
            loop_cdef: "off".into(),
            loop_restoration: "on".into(),
            aq_mode: "2".into(),
            lookahead: 60,
            film_grain: 12,
            codec_params: "enable-overlays=1".into(),
            ..Default::default()
        },
        "mkv",
    );
    let svt_pos = args_svt.iter().position(|a| a == "-svtav1-params").unwrap();
    let svt_val = &args_svt[svt_pos + 1];
    assert!(svt_val.contains("tune=0"));
    assert!(svt_val.contains("enable-dlf=0"));
    assert!(svt_val.contains("enable-cdef=0"));
    assert!(svt_val.contains("enable-restoration=1"));
    assert!(svt_val.contains("aq-mode=2"));
    assert!(svt_val.contains("lookahead=60"));
    assert!(svt_val.contains("film-grain=12"));
    assert!(svt_val.contains("enable-overlays=1"));

    // 4. libaom-av1 (lag <= 48) & libvpx-vp9 (lag <= 25)
    let (_, args_aom, _) = build_video_cmd(
        VideoConfig {
            codec: "libaom-av1".into(),
            loop_cdef: "off".into(),
            loop_restoration: "on".into(),
            aq_mode: "1".into(),
            lookahead: 100,
            codec_params: "enable-qm=1".into(),
            ..Default::default()
        },
        "mkv",
    );
    assert!(args_aom.windows(2).any(|w| w == ["-enable-cdef", "0"]));
    assert!(args_aom
        .windows(2)
        .any(|w| w == ["-enable-restoration", "1"]));
    assert!(args_aom.windows(2).any(|w| w == ["-aq-mode", "1"]));
    assert!(args_aom.windows(2).any(|w| w == ["-lag-in-frames", "48"]));
    assert!(args_aom
        .windows(2)
        .any(|w| w == ["-aom-params", "enable-qm=1"]));

    let (_, args_vp9, _) = build_video_cmd(
        VideoConfig {
            codec: "libvpx-vp9".into(),
            aq_mode: "2".into(),
            lookahead: 100,
            ..Default::default()
        },
        "webm",
    );
    assert!(args_vp9.windows(2).any(|w| w == ["-aq-mode", "2"]));
    assert!(args_vp9.windows(2).any(|w| w == ["-lag-in-frames", "25"]));

    // 5. NVENC, QSV, AMF (checking h264_amf -bf vs hevc_amf omission)
    let (_, args_nv, _) = build_video_cmd(
        VideoConfig {
            codec: "hevc_nvenc".into(),
            rate_control: "cq".into(),
            aq_mode: "both".into(),
            aq_strength: "8".into(),
            bframes: 3,
            lookahead: 32,
            ..Default::default()
        },
        "mp4",
    );
    assert!(args_nv.windows(2).any(|w| w == ["-spatial-aq", "1"]));
    assert!(args_nv.windows(2).any(|w| w == ["-temporal-aq", "1"]));
    assert!(args_nv.windows(2).any(|w| w == ["-aq-strength", "8"]));
    assert!(args_nv.windows(2).any(|w| w == ["-bf", "3"]));
    assert!(args_nv.windows(2).any(|w| w == ["-rc-lookahead", "32"]));

    let (_, args_qsv, _) = build_video_cmd(
        VideoConfig {
            codec: "h264_qsv".into(),
            rate_control: "vbr".into(),
            deblock_mode: "off".into(),
            lookahead: 40,
            codec_params: "rdo=1".into(),
            ..Default::default()
        },
        "mp4",
    );
    assert!(args_qsv.windows(2).any(|w| w == ["-dblk_idc", "1"]));
    assert!(args_qsv
        .windows(2)
        .any(|w| w == ["-look_ahead_depth", "40"]));
    assert!(args_qsv.windows(2).any(|w| w == ["-qsv_params", "rdo=1"]));

    let (_, args_amf_h264, _) = build_video_cmd(
        VideoConfig {
            codec: "h264_amf".into(),
            rate_control: "vbr".into(),
            aq_mode: "vbaq".into(),
            bframes: 2,
            ..Default::default()
        },
        "mp4",
    );
    assert!(args_amf_h264.windows(2).any(|w| w == ["-vbaq", "1"]));
    assert!(args_amf_h264.windows(2).any(|w| w == ["-bf", "2"]));

    let (_, args_amf_hevc, _) = build_video_cmd(
        VideoConfig {
            codec: "hevc_amf".into(),
            rate_control: "vbr".into(),
            aq_mode: "vbaq".into(),
            bframes: 2,
            ..Default::default()
        },
        "mp4",
    );
    assert!(args_amf_hevc.windows(2).any(|w| w == ["-vbaq", "1"]));
    assert!(!args_amf_hevc.iter().any(|a| a == "-bf"));
}

#[test]
fn test_crop_validation_and_negative_composite_pairing() {
    let cfg_bad_crop = EncodingConfig {
        input_path: "in.mp4".into(),
        output_path: "out.mp4".into(),
        container: "mp4".into(),
        filters: FilterConfig {
            crop_enabled: true,
            crop_w: "0".into(),
            crop_h: "1080".into(),
            ..Default::default()
        },
        ..Default::default()
    };
    let bad = validate_and_build(
        &cfg_bad_crop,
        None,
        "ffmpeg",
        ShellStyle::Bash,
        false,
        false,
    );
    assert!(bad
        .messages
        .iter()
        .any(|m| m.level == MessageLevel::Warning && m.message.contains("positive numbers")));
    assert!(!bad.formatted_command.contains("crop=0:1080"));

    // Valid FFmpeg expression crop (`iw/2`) passes cleanly & `-deblock -1:0` stays paired on one line
    let cfg_ok = EncodingConfig {
        input_path: "in.mp4".into(),
        output_path: "out.mp4".into(),
        container: "mp4".into(),
        video: VideoConfig {
            codec: "libx264".into(),
            deblock_mode: "custom".into(),
            deblock_alpha: -1,
            deblock_beta: 0,
            ..Default::default()
        },
        filters: FilterConfig {
            crop_enabled: true,
            crop_w: "iw/2".into(),
            crop_h: "ih".into(),
            ..Default::default()
        },
        ..Default::default()
    };
    let ok = validate_and_build(&cfg_ok, None, "ffmpeg", ShellStyle::Bash, false, true);
    assert!(ok.formatted_command.contains("crop=iw/2:ih"));
    assert!(ok.formatted_command.contains("  -deblock -1:0 "));
}
