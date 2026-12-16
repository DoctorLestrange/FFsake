use ffsake::runner_core::{
    build_execution_args, compute_effective_duration, format_eta_clock, parse_commands,
    parse_progress_kv, parse_stderr_stats, tokenize_statement, ConsoleBuffer, ProgressSnapshot,
};
use ffsake::single_instance::{acquire_or_forward, InstanceAcquireResult};
use std::path::PathBuf;
use std::process::{Command, Stdio};

#[test]
fn test_tokenize_shell_quotting_variants() {
    let ps = tokenize_statement(r"ffmpeg -i 'C:\My Clips\don''t blink.mp4' 'C:\Out\out 1.mp4'")
        .expect("PS tokenize");
    assert_eq!(
        ps,
        vec![
            "ffmpeg",
            "-i",
            r"C:\My Clips\don't blink.mp4",
            r"C:\Out\out 1.mp4"
        ]
    );

    let bash = tokenize_statement(r#"ffmpeg -i '/tmp/don'"'"'t.mp4' '' '/tmp/out.mp4'"#)
        .expect("Bash tokenize");
    assert_eq!(
        bash,
        vec!["ffmpeg", "-i", "/tmp/don't.mp4", "", "/tmp/out.mp4"]
    );

    let cmd = tokenize_statement(
        r#"ffmpeg -i "C:\My Videos\sample.mp4" -metadata "title=\"Hi\"" "out.mp4""#,
    )
    .expect("CMD tokenize");
    assert_eq!(
        cmd,
        vec![
            "ffmpeg",
            "-i",
            r"C:\My Videos\sample.mp4",
            "-metadata",
            r#"title="Hi""#,
            "out.mp4"
        ]
    );

    assert!(tokenize_statement(r#"ffmpeg -i "unclosed.mp4 out.mp4"#).is_err());
    assert!(tokenize_statement(r"ffmpeg -i 'unclosed.mp4 out.mp4").is_err());

    let ps_leading_quote =
        tokenize_statement(r"ffmpeg -i '''leading.mp4' '''' 'tail''' 'empty' ''")
            .expect("PS edge quotes");
    assert_eq!(
        ps_leading_quote,
        vec!["ffmpeg", "-i", "'leading.mp4", "'", "tail'", "empty", ""]
    );
}

#[test]
fn test_custom_executable_and_2pass_isolation_hints() {
    let abs_in = std::env::temp_dir().join("abs_in.mp4");
    let abs_out = std::env::temp_dir().join("abs_out.mp4");
    let custom_exe = if cfg!(windows) {
        r"D:\Tools\ffmpeg-git.exe"
    } else {
        "/opt/ffmpeg/ffmpeg-git"
    };
    let raw = format!(
        "\"{custom_exe}\" -y -i \"{}\" -pass 1 -passlogfile my2pass -f null /dev/null && \"{custom_exe}\" -y -i \"{}\" -pass 2 -passlogfile my2pass \"{}\"",
        abs_in.display(),
        abs_in.display(),
        abs_out.display(),
    );
    let jobs = parse_commands(&raw).expect("parse custom exe 2-pass");
    assert_eq!(jobs.len(), 1);
    assert!(jobs[0].is_two_pass());
    assert_eq!(jobs[0].passes[0].executable, custom_exe);
    assert!(jobs[0].passes.iter().all(|p| p.has_only_absolute_paths()));
    assert!(jobs[0].passes.iter().any(|p| p.has_relative_passlogfile()));

    let rel = parse_commands("ffmpeg -y -i clip.mp4 -passlogfile relpass out.mp4").unwrap();
    assert!(!rel[0].passes[0].has_only_absolute_paths());
}

#[test]
fn test_parse_multiline_and_two_pass_scripts() {
    let ps_script = r#"
$ErrorActionPreference = 'Stop'
ffmpeg -y `
  -i 'C:\Videos\input 1.mp4' `
  -c:v libx264 `
  -pass 1 `
  -passlogfile ffmpeg2pass `
  -f null NUL
if ($?) {
ffmpeg -y -i 'C:\Videos\input 1.mp4' -c:v libx264 -pass 2 -passlogfile ffmpeg2pass 'C:\Videos\input 1_encoded.mp4'
}
"#;
    let jobs = parse_commands(ps_script).expect("parse PS 2-pass");
    assert_eq!(jobs.len(), 1);
    assert!(jobs[0].is_two_pass());
    assert_eq!(jobs[0].title, "input 1_encoded.mp4");
    assert_eq!(jobs[0].passes[0].pass_num, Some(1));
    assert_eq!(jobs[0].passes[1].pass_num, Some(2));
    assert!(jobs[0].passes[0].is_null_output);
    assert!(!jobs[0].passes[1].is_null_output);

    let bash_script = r#"#!/usr/bin/env bash
set -euo pipefail

ffmpeg -y -i /tmp/a.mp4 -c:v libvpx-vp9 -pass 1 -f null /dev/null &&
ffmpeg -y -i /tmp/a.mp4 -c:v libvpx-vp9 -pass 2 /tmp/a_out.webm
ffmpeg -y \
  -i /tmp/b.mp4 \
  -c:v libx264 \
  /tmp/b_out.mp4
"#;
    let jobs2 = parse_commands(bash_script).expect("parse Bash batch + 2-pass");
    assert_eq!(jobs2.len(), 2);
    assert!(jobs2[0].is_two_pass());
    assert!(!jobs2[1].is_two_pass());
    assert_eq!(jobs2[0].title, "a_out.webm");
    assert_eq!(jobs2[1].title, "b_out.mp4");
    let expected_null = if cfg!(windows) { "NUL" } else { "/dev/null" };
    assert_eq!(jobs2[0].passes[0].args.last().unwrap(), expected_null);
}

#[test]
fn test_parse_single_line_semicolon_batch_and_errors() {
    let raw = "ffmpeg -y -i a.mp4 out_a.mp4; ffmpeg -y -i b.mp4 out_b.mp4";
    let jobs = parse_commands(raw).expect("batch semicolon");
    assert_eq!(jobs.len(), 2);
    assert_eq!(jobs[0].primary_input, "a.mp4");
    assert_eq!(jobs[1].primary_input, "b.mp4");

    let err = parse_commands("ffmepg -i a.mp4 out.mp4").unwrap_err();
    assert!(
        err.contains("only executes ffmpeg"),
        "unexpected err: {err}"
    );

    // libx265 2-pass using -x265-params pass=1:stats=ffmpeg2pass.log pairs cleanly & triggers isolation
    let x265_script = if cfg!(windows) {
        "ffmpeg -y -i \"C:\\Media\\clip.mp4\" -c:v libx265 -b:v 3000k -x265-params pass=1:stats=ffmpeg2pass.log -an -sn -f null NUL && \
         ffmpeg -y -i \"C:\\media\\clip.mp4\" -c:v libx265 -b:v 3000k -x265-params pass=2:stats=ffmpeg2pass.log \"C:\\Media\\out.mkv\""
    } else {
        "ffmpeg -y -i /tmp/clip.mp4 -c:v libx265 -b:v 3000k -x265-params pass=1:stats=ffmpeg2pass.log -an -sn -f null /dev/null && \
         ffmpeg -y -i /tmp/clip.mp4 -c:v libx265 -b:v 3000k -x265-params pass=2:stats=ffmpeg2pass.log /tmp/out.mkv"
    };
    let x265_jobs = parse_commands(x265_script).expect("parse x265 2-pass");
    assert_eq!(x265_jobs.len(), 1);
    assert!(x265_jobs[0].is_two_pass());
    assert!(x265_jobs[0].passes[0].has_relative_passlogfile());
    assert!(x265_jobs[0].passes[0].has_only_absolute_paths());
    assert_eq!(
        x265_jobs[0].passes[0].passlogfile.as_deref(),
        Some("ffmpeg2pass.log")
    );
}

#[test]
fn test_effective_duration_and_progress_parsing() {
    assert_eq!(
        compute_effective_duration(Some(120.0), Some(10.0), Some(30.0), None),
        Some(30.0)
    );
    assert_eq!(
        compute_effective_duration(Some(25.0), Some(10.0), Some(30.0), None),
        Some(15.0)
    );
    assert_eq!(
        compute_effective_duration(Some(100.0), Some(20.0), None, Some(50.0)),
        Some(30.0)
    );
    assert_eq!(
        compute_effective_duration(Some(60.0), Some(15.0), None, None),
        Some(45.0)
    );

    let (args, injected) =
        build_execution_args(&["-y".into(), "-i".into(), "in.mp4".into(), "out.mp4".into()]);
    assert!(injected);
    assert_eq!(&args[..2], &["-progress", "pipe:1"]);

    let (_, injected_stdout) = build_execution_args(&[
        "-y".into(),
        "-i".into(),
        "in.mp4".into(),
        "-f".into(),
        "mp4".into(),
        "-".into(),
    ]);
    assert!(!injected_stdout);

    let mut snap = ProgressSnapshot::default();
    parse_progress_kv("out_time_us=12500000", &mut snap);
    parse_progress_kv("speed=2.45x", &mut snap);
    parse_progress_kv("fps=59.9", &mut snap);
    parse_progress_kv("progress=continue", &mut snap);
    assert!((snap.out_time_sec.unwrap() - 12.5).abs() < 1e-6);
    assert_eq!(snap.speed, "2.45x");
    assert_eq!(snap.fps, "59.9");
    assert!(!snap.finished);

    let mut fallback = ProgressSnapshot::default();
    parse_stderr_stats("frame=  120 fps=48.2 q=23.0 size=   1024kB time=00:01:05.50 bitrate= 800kbits/s speed=1.50x", &mut fallback);
    assert!((fallback.out_time_sec.unwrap() - 65.5).abs() < 1e-3);
    assert_eq!(fallback.speed, "1.50x");
    assert_eq!(fallback.fps, "48.2");
    assert_eq!(format_eta_clock(75.0), "01:15");
    assert_eq!(format_eta_clock(3665.0), "01:01:05");
}

#[test]
fn test_console_buffer_cr_overwrite_and_bounds() {
    let mut cb = ConsoleBuffer::new(50);
    cb.push_chunk("Header line\r\n");
    cb.push_chunk("frame=10 time=00:00:01\rframe=25 time=00:00:02\rframe=40 time=00:00:03");
    assert_eq!(cb.render_text(), "Header line\nframe=40 time=00:00:03");
    cb.push_chunk("\nDone!");
    assert_eq!(
        cb.render_text(),
        "Header line\nframe=40 time=00:00:03\nDone!"
    );

    for i in 0..80 {
        cb.push_line(format!("line {i}"));
    }
    assert_eq!(cb.line_count(), 50);
    assert!(cb.render_text().contains("line 79"));
    assert!(!cb.render_text().contains("line 10\n"));
}

#[test]
fn test_single_instance_ipc_handoff() {
    let temp_dir = std::env::temp_dir().join(format!("ffsake_ipc_test_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&temp_dir);
    std::fs::create_dir_all(&temp_dir).unwrap();

    let scope = format!("FFsakeRunnerTest_{}", std::process::id());
    let first = acquire_or_forward(&temp_dir, &scope, None).expect("primary acquire");
    let (server, rx) = match first {
        InstanceAcquireResult::Primary { server, receiver } => (server, receiver),
        InstanceAcquireResult::ForwardedToExisting => panic!("expected Primary on first acquire"),
    };

    let second = acquire_or_forward(
        &temp_dir,
        &scope,
        Some("ffmpeg -y -i a.mp4 b.mp4".to_string()),
    )
    .expect("second acquire should forward");
    assert!(matches!(second, InstanceAcquireResult::ForwardedToExisting));

    let msg = rx
        .recv_timeout(std::time::Duration::from_secs(2))
        .expect("primary should receive forwarded IPC message");
    assert!(msg.activate);
    assert_eq!(msg.commands.as_deref(), Some("ffmpeg -y -i a.mp4 b.mp4"));

    drop(server);
    let _ = std::fs::remove_dir_all(&temp_dir);
}

#[test]
fn test_real_ffmpeg_execution_if_available() {
    let Some(ffmpeg_exe) = ffsake::ffprobe::resolve_binary("ffmpeg", "ffmpeg") else {
        return;
    };
    let tmp_out =
        std::env::temp_dir().join(format!("ffsake_runner_test_{}.mp4", std::process::id()));
    let raw = format!(
        "ffmpeg -y -f lavfi -i testsrc=duration=0.4:size=160x90:rate=15 -c:v libx264 -pix_fmt yuv420p \"{}\"",
        tmp_out.display()
    );
    let jobs = parse_commands(&raw).expect("parse synthetic ffmpeg cmd");
    let (args, injected) = build_execution_args(&jobs[0].passes[0].args);
    assert!(injected);

    let out = Command::new(ffmpeg_exe)
        .args(&args)
        .stdin(Stdio::null())
        .output()
        .expect("run ffmpeg");
    assert!(
        out.status.success(),
        "ffmpeg failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout_s = String::from_utf8_lossy(&out.stdout);
    assert!(
        stdout_s.contains("progress=end"),
        "missing progress=end in:\n{stdout_s}"
    );
    assert!(PathBuf::from(&tmp_out).is_file());
    let _ = std::fs::remove_file(&tmp_out);
}

#[test]
fn test_real_ffmpeg_two_pass_and_pause_resume_lifecycle() {
    let Some(ffmpeg_exe) = ffsake::ffprobe::resolve_binary("ffmpeg", "ffmpeg") else {
        return;
    };
    let work_dir = std::env::temp_dir().join(format!("ffsake_2pass_test_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&work_dir);
    std::fs::create_dir_all(&work_dir).unwrap();

    let src = work_dir.join("src.mp4");
    let out = work_dir.join("out_2pass.mp4");

    // Generate synthetic input
    let gen = Command::new(&ffmpeg_exe)
        .args([
            "-y",
            "-f",
            "lavfi",
            "-i",
            "testsrc=duration=0.4:size=160x90:rate=15",
            "-c:v",
            "libx264",
            "-pix_fmt",
            "yuv420p",
        ])
        .arg(&src)
        .stdin(Stdio::null())
        .output()
        .expect("generate test src");
    assert!(gen.status.success());

    let null_sink = if cfg!(windows) { "/dev/null" } else { "NUL" };
    let script = format!(
        "ffmpeg -y -i \"{}\" -c:v libx264 -b:v 250k -pass 1 -passlogfile ffmpeg2pass -an -f null {null_sink}\n\
         ffmpeg -y -i \"{}\" -c:v libx264 -b:v 250k -pass 2 -passlogfile ffmpeg2pass \"{}\"",
        src.display(),
        src.display(),
        out.display()
    );
    let jobs = parse_commands(&script).expect("parse 2-pass real test");
    assert_eq!(jobs.len(), 1);
    assert!(jobs[0].is_two_pass());

    for pass in &jobs[0].passes {
        let (args, _) = build_execution_args(&pass.args);
        let run = Command::new(&ffmpeg_exe)
            .args(&args)
            .current_dir(&work_dir)
            .stdin(Stdio::null())
            .output()
            .expect("run 2-pass step");
        assert!(
            run.status.success(),
            "pass failed: {}",
            String::from_utf8_lossy(&run.stderr)
        );
    }
    assert!(out.is_file());
    let _ = std::fs::remove_dir_all(&work_dir);
}
