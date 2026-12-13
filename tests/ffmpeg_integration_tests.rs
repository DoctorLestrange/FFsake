use ffsake::command_builder::{validate_and_build, ShellStyle};
use ffsake::ffprobe::{probe_media_file, resolve_binary};
use ffsake::models::{AudioConfig, EncodingConfig, FilterConfig, TrimMuxConfig, VideoConfig};
use std::path::Path;
use std::process::Command;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

fn temp_dir(tag: &str) -> std::path::PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("ffsake_ffmpeg_{tag}_{nanos}"));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn run_cmds(cmds: &[Vec<String>], cwd: &Path) {
    for cmd in cmds {
        let out = Command::new(&cmd[0])
            .args(&cmd[1..])
            .current_dir(cwd)
            .output()
            .expect("failed to run ffmpeg");
        assert!(
            out.status.success(),
            "ffmpeg failed:\nCMD: {:?}\nSTDERR: {}",
            cmd,
            String::from_utf8_lossy(&out.stderr)
        );
    }
}

#[test]
fn test_real_ffprobe_and_ffmpeg_execution() {
    if resolve_binary("ffmpeg", "ffmpeg").is_none()
        || resolve_binary("ffprobe", "ffprobe").is_none()
    {
        eprintln!("Skipping FFmpeg integration test: ffmpeg/ffprobe not found on PATH");
        return;
    }

    let dir = temp_dir("it");
    let src = dir.join("sample.mp4");
    let status = Command::new("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "testsrc=duration=1.2:size=320x240:rate=24",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:duration=1.2",
            "-c:v",
            "libx264",
            "-pix_fmt",
            "yuv420p",
            "-c:a",
            "aac",
            "-shortest",
        ])
        .arg(&src)
        .status()
        .unwrap();
    assert!(status.success());

    let probe = probe_media_file(
        src.to_str().unwrap(),
        "ffprobe",
        Duration::from_secs(15),
        None,
    )
    .unwrap();
    let pv = probe.primary_video().unwrap();
    assert_eq!((pv.width, pv.height), (320, 240));
    assert!(probe.primary_audio().is_some());

    // 1. H.264 CRF + Scale + Loudnorm
    let out1 = dir.join("out_h264.mp4");
    let cfg1 = EncodingConfig {
        input_path: src.to_string_lossy().into_owned(),
        output_path: out1.to_string_lossy().into_owned(),
        container: "mp4".into(),
        video: VideoConfig {
            mode: "encode".into(),
            codec: "libx264".into(),
            rate_control: "crf".into(),
            crf: 23,
            preset: "ultrafast".into(),
            ..Default::default()
        },
        audio: AudioConfig {
            mode: "encode".into(),
            codec: "aac".into(),
            bitrate_kbps: 128,
            loudnorm: true,
            ..Default::default()
        },
        filters: FilterConfig {
            scale_preset: "custom".into(),
            scale_driver: "width".into(),
            scale_width: "160".into(),
            subtitle_mode: "none".into(),
            ..Default::default()
        },
        trim_mux: TrimMuxConfig {
            faststart: true,
            overwrite: "overwrite".into(),
            ..Default::default()
        },
        ..Default::default()
    };
    run_cmds(
        &validate_and_build(
            &cfg1,
            Some(&probe),
            "ffmpeg",
            ShellStyle::PowerShell,
            true,
            false,
        )
        .commands,
        &dir,
    );
    let p1 = probe_media_file(
        out1.to_str().unwrap(),
        "ffprobe",
        Duration::from_secs(15),
        None,
    )
    .unwrap();
    assert_eq!(
        (
            p1.primary_video().unwrap().width,
            p1.primary_video().unwrap().height
        ),
        (160, 120)
    );

    // 2. Downscale Only (320x240 with 720p target stays 320x240)
    let out2 = dir.join("out_down_only.mp4");
    let cfg2 = EncodingConfig {
        input_path: src.to_string_lossy().into_owned(),
        output_path: out2.to_string_lossy().into_owned(),
        container: "mp4".into(),
        video: VideoConfig {
            mode: "encode".into(),
            codec: "libx264".into(),
            crf: 23,
            preset: "ultrafast".into(),
            ..Default::default()
        },
        audio: AudioConfig {
            mode: "none".into(),
            ..Default::default()
        },
        filters: FilterConfig {
            scale_preset: "720p".into(),
            scale_policy: "downscale_only".into(),
            subtitle_mode: "none".into(),
            ..Default::default()
        },
        trim_mux: TrimMuxConfig {
            overwrite: "overwrite".into(),
            ..Default::default()
        },
        ..Default::default()
    };
    run_cmds(
        &validate_and_build(
            &cfg2,
            Some(&probe),
            "ffmpeg",
            ShellStyle::PowerShell,
            true,
            false,
        )
        .commands,
        &dir,
    );
    let p2 = probe_media_file(
        out2.to_str().unwrap(),
        "ffprobe",
        Duration::from_secs(15),
        None,
    )
    .unwrap();
    assert_eq!(
        (
            p2.primary_video().unwrap().width,
            p2.primary_video().unwrap().height
        ),
        (320, 240)
    );

    // 3. Two-pass HEVC
    let out3 = dir.join("out_hevc_2p.mp4");
    let cfg3 = EncodingConfig {
        input_path: src.to_string_lossy().into_owned(),
        output_path: out3.to_string_lossy().into_owned(),
        container: "mp4".into(),
        video: VideoConfig {
            mode: "encode".into(),
            codec: "libx265".into(),
            rate_control: "vbr".into(),
            bitrate_kbps: 350,
            preset: "ultrafast".into(),
            two_pass: true,
            hevc_hvc1_tag: true,
            ..Default::default()
        },
        audio: AudioConfig {
            mode: "encode".into(),
            codec: "aac".into(),
            bitrate_kbps: 96,
            ..Default::default()
        },
        filters: FilterConfig {
            subtitle_mode: "none".into(),
            ..Default::default()
        },
        trim_mux: TrimMuxConfig {
            overwrite: "overwrite".into(),
            ..Default::default()
        },
        ..Default::default()
    };
    let res3 = validate_and_build(
        &cfg3,
        Some(&probe),
        "ffmpeg",
        ShellStyle::PowerShell,
        true,
        false,
    );
    assert_eq!(res3.commands.len(), 2);
    run_cmds(&res3.commands, &dir);
    assert!(out3.is_file() && out3.metadata().unwrap().len() > 0);

    // 4. Animated GIF
    let out4 = dir.join("out.gif");
    let cfg4 = EncodingConfig {
        input_path: src.to_string_lossy().into_owned(),
        output_path: out4.to_string_lossy().into_owned(),
        container: "gif".into(),
        video: VideoConfig {
            mode: "encode".into(),
            codec: "gif".into(),
            fps: "10".into(),
            pix_fmt: String::new(),
            ..Default::default()
        },
        audio: AudioConfig {
            mode: "none".into(),
            ..Default::default()
        },
        filters: FilterConfig {
            scale_preset: "custom".into(),
            scale_driver: "width".into(),
            scale_width: "160".into(),
            subtitle_mode: "none".into(),
            ..Default::default()
        },
        trim_mux: TrimMuxConfig {
            overwrite: "overwrite".into(),
            ..Default::default()
        },
        ..Default::default()
    };
    run_cmds(
        &validate_and_build(
            &cfg4,
            Some(&probe),
            "ffmpeg",
            ShellStyle::PowerShell,
            true,
            false,
        )
        .commands,
        &dir,
    );
    assert!(out4.is_file() && out4.metadata().unwrap().len() > 0);

    let _ = std::fs::remove_dir_all(dir);
}
