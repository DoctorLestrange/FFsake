use crate::models::{ProbeResult, StreamInfo};
use serde_json::Value;
use std::collections::HashMap;
use std::fmt;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Debug, Clone)]
pub enum FFprobeError {
    Cancelled,
    Message(String),
}

impl fmt::Display for FFprobeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FFprobeError::Cancelled => write!(f, "ffprobe cancelled."),
            FFprobeError::Message(m) => write!(f, "{m}"),
        }
    }
}

impl std::error::Error for FFprobeError {}

pub fn resolve_binary(configured_path: &str, fallback_name: &str) -> Option<PathBuf> {
    let candidate = if configured_path.trim().is_empty() {
        fallback_name
    } else {
        configured_path.trim()
    };

    if Path::new(candidate).is_absolute()
        || candidate.contains(std::path::MAIN_SEPARATOR)
        || candidate.contains('/')
    {
        let p = PathBuf::from(candidate);
        if p.is_file() {
            return Some(p);
        }
        if cfg!(windows) && p.extension().is_none() {
            let with_exe = p.with_extension("exe");
            if with_exe.is_file() {
                return Some(with_exe);
            }
        }
        return None;
    }

    if let Ok(found) = which::which(candidate) {
        return Some(found);
    }

    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let exe_name = if cfg!(windows) && !candidate.to_ascii_lowercase().ends_with(".exe") {
                format!("{candidate}.exe")
            } else {
                candidate.to_string()
            };
            let sibling = dir.join(exe_name);
            if sibling.is_file() {
                return Some(sibling);
            }
        }
    }
    None
}

fn json_i64(v: Option<&Value>) -> i64 {
    match v {
        Some(Value::Number(n)) => n
            .as_i64()
            .or_else(|| n.as_f64().map(|f| f as i64))
            .unwrap_or(0),
        Some(Value::String(s)) => s.trim().parse::<f64>().map(|f| f as i64).unwrap_or(0),
        _ => 0,
    }
}

fn json_f64(v: Option<&Value>) -> f64 {
    match v {
        Some(Value::Number(n)) => n.as_f64().unwrap_or(0.0),
        Some(Value::String(s)) => s.trim().parse::<f64>().unwrap_or(0.0),
        _ => 0.0,
    }
}

fn json_str(v: Option<&Value>) -> String {
    match v {
        Some(Value::String(s)) => s.clone(),
        _ => String::new(),
    }
}

pub fn parse_ffprobe_json(file_path: &str, raw_json: &str) -> Result<ProbeResult, FFprobeError> {
    let payload: Value = serde_json::from_str(raw_json)
        .map_err(|e| FFprobeError::Message(format!("ffprobe returned invalid JSON: {e}")))?;

    let fmt = payload.get("format");
    let raw_streams = payload
        .get("streams")
        .and_then(|s| s.as_array())
        .cloned()
        .unwrap_or_default();
    let chapters_count = payload
        .get("chapters")
        .and_then(|c| c.as_array())
        .map(|a| a.len())
        .unwrap_or(0);

    let mut streams = Vec::with_capacity(raw_streams.len());
    for raw in raw_streams {
        let mut tags = HashMap::new();
        if let Some(obj) = raw.get("tags").and_then(|t| t.as_object()) {
            for (k, v) in obj {
                if let Some(s) = v.as_str() {
                    tags.insert(k.to_ascii_lowercase(), s.to_string());
                }
            }
        }
        let disp = raw.get("disposition");
        streams.push(StreamInfo {
            index: json_i64(raw.get("index")) as i32,
            codec_type: {
                let s = json_str(raw.get("codec_type"));
                if s.is_empty() {
                    "unknown".to_string()
                } else {
                    s
                }
            },
            codec_name: json_str(raw.get("codec_name")),
            codec_long_name: json_str(raw.get("codec_long_name")),
            profile: json_str(raw.get("profile")),
            width: json_i64(raw.get("width")) as i32,
            height: json_i64(raw.get("height")) as i32,
            pix_fmt: json_str(raw.get("pix_fmt")),
            r_frame_rate: json_str(raw.get("r_frame_rate")),
            avg_frame_rate: json_str(raw.get("avg_frame_rate")),
            bit_rate: json_i64(raw.get("bit_rate")),
            sample_rate: json_i64(raw.get("sample_rate")) as i32,
            channels: json_i64(raw.get("channels")) as i32,
            channel_layout: json_str(raw.get("channel_layout")),
            language: tags.get("language").cloned().unwrap_or_default(),
            title: tags.get("title").cloned().unwrap_or_default(),
            disposition_default: json_i64(disp.and_then(|d| d.get("default"))) != 0,
            disposition_forced: json_i64(disp.and_then(|d| d.get("forced"))) != 0,
            duration: json_f64(raw.get("duration")),
        });
    }

    let mut size_bytes = json_i64(fmt.and_then(|f| f.get("size"))).max(0) as u64;
    if size_bytes == 0 && !file_path.is_empty() {
        if let Ok(meta) = std::fs::metadata(file_path) {
            size_bytes = meta.len();
        }
    }

    let mut format_tags = HashMap::new();
    if let Some(obj) = fmt.and_then(|f| f.get("tags")).and_then(|t| t.as_object()) {
        for (k, v) in obj {
            if let Some(s) = v.as_str() {
                format_tags.insert(k.clone(), s.to_string());
            }
        }
    }

    Ok(ProbeResult {
        file_path: file_path.to_string(),
        format_name: json_str(fmt.and_then(|f| f.get("format_name"))),
        format_long_name: json_str(fmt.and_then(|f| f.get("format_long_name"))),
        duration: json_f64(fmt.and_then(|f| f.get("duration"))),
        size_bytes,
        bit_rate: json_i64(fmt.and_then(|f| f.get("bit_rate"))),
        streams,
        chapters_count,
        format_tags,
    })
}

pub fn probe_media_file(
    file_path: &str,
    ffprobe_executable: &str,
    timeout: Duration,
    cancel_flag: Option<&AtomicBool>,
) -> Result<ProbeResult, FFprobeError> {
    if file_path.trim().is_empty() || !Path::new(file_path).is_file() {
        return Err(FFprobeError::Message(format!(
            "Input file does not exist: {file_path}"
        )));
    }

    let resolved = resolve_binary(ffprobe_executable, "ffprobe").ok_or_else(|| {
        FFprobeError::Message(format!(
            "Could not locate ffprobe executable ('{ffprobe_executable}'). Ensure FFmpeg/FFprobe is on PATH or configure its path in Settings."
        ))
    })?;

    let mut cmd = Command::new(&resolved);
    cmd.args([
        "-v",
        "error",
        "-print_format",
        "json",
        "-show_format",
        "-show_streams",
        "-show_chapters",
        file_path,
    ])
    .stdout(Stdio::piped())
    .stderr(Stdio::piped());

    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);

    let mut child = cmd
        .spawn()
        .map_err(|e| FFprobeError::Message(format!("Failed to launch ffprobe: {e}")))?;

    let mut stdout_pipe = child.stdout.take();
    let mut stderr_pipe = child.stderr.take();

    // Drain pipes concurrently so large stream outputs never deadlock try_wait
    let out_handle = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(ref mut p) = stdout_pipe {
            let _ = p.read_to_end(&mut buf);
        }
        String::from_utf8_lossy(&buf).into_owned()
    });
    let err_handle = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(ref mut p) = stderr_pipe {
            let _ = p.read_to_end(&mut buf);
        }
        String::from_utf8_lossy(&buf).into_owned()
    });

    let start = Instant::now();
    let status = loop {
        if let Some(flag) = cancel_flag {
            if flag.load(Ordering::Relaxed) {
                let _ = child.kill();
                let _ = child.wait();
                return Err(FFprobeError::Cancelled);
            }
        }
        match child.try_wait() {
            Ok(Some(st)) => break st,
            Ok(None) => {
                if start.elapsed() >= timeout {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(FFprobeError::Message(format!(
                        "ffprobe timed out after {:.0}s.",
                        timeout.as_secs_f64()
                    )));
                }
                std::thread::sleep(Duration::from_millis(25));
            }
            Err(e) => {
                let _ = child.kill();
                return Err(FFprobeError::Message(format!("ffprobe wait error: {e}")));
            }
        }
    };

    let stdout_str = out_handle.join().unwrap_or_default();
    let stderr_str = err_handle.join().unwrap_or_default();

    if !status.success() {
        let msg = if !stderr_str.trim().is_empty() {
            stderr_str.trim().to_string()
        } else if !stdout_str.trim().is_empty() {
            stdout_str.trim().to_string()
        } else {
            "Unknown error".to_string()
        };
        return Err(FFprobeError::Message(format!(
            "ffprobe failed (exit {}): {msg}",
            status.code().unwrap_or(-1)
        )));
    }

    parse_ffprobe_json(file_path, &stdout_str)
}

pub fn check_binary_version(executable: &str, fallback: &str) -> (bool, String) {
    let Some(resolved) = resolve_binary(executable, fallback) else {
        let label = if executable.trim().is_empty() {
            fallback
        } else {
            executable.trim()
        };
        return (false, format!("Not found ({label})"));
    };

    let mut cmd = Command::new(&resolved);
    cmd.arg("-version")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);

    match cmd.output() {
        Ok(out) => {
            let stdout_s = String::from_utf8_lossy(&out.stdout);
            let stderr_s = String::from_utf8_lossy(&out.stderr);
            let combined = if !stdout_s.trim().is_empty() {
                stdout_s.trim()
            } else {
                stderr_s.trim()
            };
            let first_line = combined
                .lines()
                .next()
                .map(|l| l.trim().to_string())
                .filter(|l| !l.is_empty())
                .unwrap_or_else(|| resolved.display().to_string());
            (out.status.success(), first_line)
        }
        Err(e) => (false, e.to_string()),
    }
}
