use crate::command_builder::parse_timestamp_seconds;
use crate::ffprobe::probe_media_file;
use std::collections::VecDeque;
use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OverwriteHint {
    Yes,
    No,
    Unspecified,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PassInvocation {
    pub executable: String,
    pub args: Vec<String>,
    pub input_paths: Vec<String>,
    pub output_path: String,
    pub pass_num: Option<u8>,
    pub trim_start_sec: Option<f64>,
    pub trim_duration_sec: Option<f64>,
    pub trim_to_sec: Option<f64>,
    pub overwrite: OverwriteHint,
    pub is_null_output: bool,
    pub passlogfile: Option<String>,
}

impl PassInvocation {
    /// Returns true if all `-i` inputs and final output target use absolute filesystem paths,
    /// allowing 2-pass temporary logfiles to safely execute inside a writable temp directory.
    pub fn has_only_absolute_paths(&self) -> bool {
        let inputs_abs = self.input_paths.iter().all(|p| Path::new(p).is_absolute());
        let out_abs = self.is_null_output
            || self.output_path.is_empty()
            || Path::new(&self.output_path).is_absolute();
        inputs_abs && out_abs
    }

    pub fn has_relative_passlogfile(&self) -> bool {
        if let Some(p) = self.passlogfile.as_deref() {
            let trimmed = p.trim();
            !trimmed.is_empty() && !Path::new(trimmed).is_absolute()
        } else {
            self.pass_num.is_some()
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JobStatus {
    Pending,
    Running,
    Paused,
    Completed,
    Skipped,
    Failed,
    Cancelled,
}

impl JobStatus {
    pub fn label(self) -> &'static str {
        match self {
            Self::Pending => "Pending",
            Self::Running => "Encoding",
            Self::Paused => "Paused",
            Self::Completed => "Done",
            Self::Skipped => "Skipped",
            Self::Failed => "Failed",
            Self::Cancelled => "Cancelled",
        }
    }

    pub fn code(self) -> i32 {
        match self {
            Self::Pending => 0,
            Self::Running => 1,
            Self::Paused => 2,
            Self::Completed => 3,
            Self::Skipped => 4,
            Self::Failed => 5,
            Self::Cancelled => 6,
        }
    }
}

#[derive(Debug, Clone)]
pub struct EncodeJob {
    pub id: u64,
    pub index: usize,
    pub title: String,
    pub primary_input: String,
    pub output_path: String,
    pub passes: Vec<PassInvocation>,
    pub expected_duration_sec: Option<f64>,
    pub status: JobStatus,
    pub progress: f32,
    pub note: String,
}

impl EncodeJob {
    pub fn is_two_pass(&self) -> bool {
        self.passes.len() > 1
    }
}

#[derive(Debug, Clone, Default)]
pub struct ProgressSnapshot {
    pub out_time_sec: Option<f64>,
    pub speed: String,
    pub fps: String,
    pub bitrate: String,
    pub total_size_bytes: Option<u64>,
    pub finished: bool,
}

/// Bounded terminal-aware console buffer handling `\r` overwrites and `\n`/`\r\n` commits.
#[derive(Debug, Clone)]
pub struct ConsoleBuffer {
    max_lines: usize,
    lines: VecDeque<String>,
    current_line: String,
    overwrite_on_next: bool,
}

impl ConsoleBuffer {
    pub fn new(max_lines: usize) -> Self {
        Self {
            max_lines: max_lines.max(50),
            lines: VecDeque::with_capacity(max_lines.min(1024)),
            current_line: String::new(),
            overwrite_on_next: false,
        }
    }

    pub fn clear(&mut self) {
        self.lines.clear();
        self.current_line.clear();
        self.overwrite_on_next = false;
    }

    pub fn push_line(&mut self, line: impl Into<String>) {
        if !self.current_line.is_empty() {
            self.commit_current_line();
        }
        self.overwrite_on_next = false;
        self.push_history(line.into());
    }

    pub fn push_chunk(&mut self, chunk: &str) {
        for ch in chunk.chars() {
            match ch {
                '\n' => {
                    self.commit_current_line();
                    self.overwrite_on_next = false;
                }
                '\r' => {
                    self.overwrite_on_next = true;
                }
                _ => {
                    if self.overwrite_on_next {
                        self.current_line.clear();
                        self.overwrite_on_next = false;
                    }
                    self.current_line.push(ch);
                }
            }
        }
    }

    fn commit_current_line(&mut self) {
        let line = std::mem::take(&mut self.current_line);
        self.push_history(line);
    }

    fn push_history(&mut self, line: String) {
        if self.lines.len() >= self.max_lines {
            self.lines.pop_front();
        }
        self.lines.push_back(line);
    }

    pub fn line_count(&self) -> usize {
        self.lines.len() + if self.current_line.is_empty() { 0 } else { 1 }
    }

    pub fn render_text(&self) -> String {
        let total_len: usize =
            self.lines.iter().map(|s| s.len() + 1).sum::<usize>() + self.current_line.len();
        let mut out = String::with_capacity(total_len);
        for (idx, line) in self.lines.iter().enumerate() {
            if idx > 0 {
                out.push('\n');
            }
            out.push_str(line);
        }
        if !self.current_line.is_empty() {
            if !self.lines.is_empty() {
                out.push('\n');
            }
            out.push_str(&self.current_line);
        }
        out
    }
}

fn collapse_continuations(raw: &str) -> String {
    let normalized = raw.replace("\r\n", "\n").replace('\r', "\n");
    let lines: Vec<&str> = normalized.split('\n').collect();
    let mut out = String::with_capacity(normalized.len());
    let mut join_next = false;

    for raw_line in lines {
        let line = if join_next {
            raw_line.trim_start()
        } else {
            raw_line
        };
        let trimmed_end = line.trim_end();
        let is_comment =
            trimmed_end.trim_start().starts_with('#') || trimmed_end.trim_start().starts_with("::");

        let has_cont = !is_comment
            && (trimmed_end.ends_with('`')
                || trimmed_end.ends_with('^')
                || trimmed_end.ends_with(" \\")
                || trimmed_end == "\\");
        let stripped = if has_cont {
            Some(trimmed_end[..trimmed_end.len() - 1].trim_end())
        } else {
            None
        };

        if let Some(prefix) = stripped {
            if !prefix.is_empty() {
                out.push_str(prefix);
                out.push(' ');
            }
            join_next = true;
        } else {
            out.push_str(line);
            out.push('\n');
            join_next = false;
        }
    }
    out
}

fn split_statements(collapsed: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut buf = String::new();
    let mut in_single = false;
    let mut in_double = false;
    let chars: Vec<char> = collapsed.chars().collect();
    let mut i = 0usize;

    while i < chars.len() {
        let ch = chars[i];
        if in_single {
            buf.push(ch);
            if ch == '\'' {
                in_single = false;
            }
            i += 1;
            continue;
        }
        if in_double {
            if ch == '\\' && i + 1 < chars.len() && chars[i + 1] == '"' {
                buf.push(ch);
                buf.push('"');
                i += 2;
                continue;
            }
            if ch == '`' && i + 1 < chars.len() && chars[i + 1] == '"' {
                buf.push(ch);
                buf.push('"');
                i += 2;
                continue;
            }
            buf.push(ch);
            if ch == '"' {
                in_double = false;
            }
            i += 1;
            continue;
        }

        match ch {
            '\'' => {
                in_single = true;
                buf.push(ch);
                i += 1;
            }
            '"' => {
                in_double = true;
                buf.push(ch);
                i += 1;
            }
            '\n' | ';' => {
                let s = buf.trim().to_string();
                if !s.is_empty() {
                    out.push(s);
                }
                buf.clear();
                i += 1;
            }
            '&' if i + 1 < chars.len() && chars[i + 1] == '&' => {
                let s = buf.trim().to_string();
                if !s.is_empty() {
                    out.push(s);
                }
                buf.clear();
                i += 2;
            }
            '|' if i + 1 < chars.len() && chars[i + 1] == '|' => {
                let s = buf.trim().to_string();
                if !s.is_empty() {
                    out.push(s);
                }
                buf.clear();
                i += 2;
            }
            '&' => {
                let prev_ws = i == 0 || chars[i - 1].is_whitespace();
                let next_ws = i + 1 >= chars.len() || chars[i + 1].is_whitespace();
                if buf.trim().is_empty() && next_ws {
                    // PowerShell call operator `& "path/to/ffmpeg"`
                    i += 1;
                } else if prev_ws && next_ws && !buf.trim().is_empty() {
                    let s = buf.trim().to_string();
                    out.push(s);
                    buf.clear();
                    i += 1;
                } else {
                    buf.push(ch);
                    i += 1;
                }
            }
            _ => {
                buf.push(ch);
                i += 1;
            }
        }
    }

    let tail = buf.trim().to_string();
    if !tail.is_empty() {
        out.push(tail);
    }
    out
}

fn strip_statement_wrappers(stmt: &str) -> Option<String> {
    let mut s = stmt.trim();
    loop {
        let before = s;
        s = s.trim();

        if s.is_empty()
            || s.starts_with('#')
            || s.starts_with("::")
            || s.eq_ignore_ascii_case("@echo off")
            || s.eq_ignore_ascii_case("fi")
            || s.eq_ignore_ascii_case("done")
            || s.eq_ignore_ascii_case("else")
        {
            return None;
        }
        let lower = s.to_ascii_lowercase();
        if lower.starts_with("rem ")
            || lower == "rem"
            || lower.starts_with("set -")
            || lower.starts_with("$erroractionpreference")
            || lower.starts_with("exit ")
        {
            return None;
        }

        // Strip PowerShell `if ($?) { ... }` prefix cleanly
        if lower.starts_with("if") {
            let open_brace = s.find('{')?;
            let cond = s[2..open_brace].trim();
            if cond.starts_with('(') && cond.ends_with(')') {
                s = s[open_brace + 1..].trim();
            }
        }

        if let Some(rest) = s.strip_prefix('{') {
            s = rest.trim();
        }
        if let Some(rest) = s.strip_suffix('}') {
            // Only strip trailing `}` if it isn't closing an unquoted literal? FFmpeg flags rarely end in `}` outside quotes.
            let open_count = rest.chars().filter(|&c| c == '{').count();
            let close_count = rest.chars().filter(|&c| c == '}').count();
            if close_count <= open_count {
                s = rest.trim();
            }
        }
        if s.starts_with('&') && s[1..].starts_with(char::is_whitespace) {
            s = s[1..].trim();
        }

        if s == before {
            break;
        }
    }

    if s.is_empty() {
        None
    } else {
        Some(s.to_string())
    }
}

/// Tokenizes one command line handling PowerShell (`'don''t'`), Bash (`'don'"'"'t'`),
/// and CMD (`"say \"hi\""`) quoting cleanly while keeping Windows backslashes literal.
pub fn tokenize_statement(stmt: &str) -> Result<Vec<String>, String> {
    let chars: Vec<char> = stmt.chars().collect();
    let mut tokens = Vec::new();
    let mut i = 0usize;

    while i < chars.len() {
        while i < chars.len() && chars[i].is_whitespace() {
            i += 1;
        }
        if i >= chars.len() {
            break;
        }

        let mut token = String::new();
        while i < chars.len() && !chars[i].is_whitespace() {
            match chars[i] {
                '\'' => {
                    let quote_start = i;
                    i += 1;
                    let mut content_len = 0usize;
                    let mut closed = false;
                    while i < chars.len() {
                        if chars[i] == '\'' {
                            // PowerShell `''` inside a non-empty single-quoted string (e.g. 'don''t', '''a') -> literal `'`
                            if i + 1 < chars.len() && chars[i + 1] == '\'' {
                                let after_second = chars.get(i + 2).copied();
                                let followed_by_dq = after_second == Some('"');
                                let standalone_empty = content_len == 0
                                    && i == quote_start + 1
                                    && after_second.is_none_or(|c| c.is_whitespace());
                                if !followed_by_dq && !standalone_empty {
                                    token.push('\'');
                                    content_len += 1;
                                    i += 2;
                                    continue;
                                }
                            }
                            i += 1;
                            closed = true;
                            break;
                        }
                        token.push(chars[i]);
                        content_len += 1;
                        i += 1;
                    }
                    if !closed {
                        return Err(format!("Unclosed single quote in command: {stmt}"));
                    }
                }
                '"' => {
                    i += 1;
                    let mut closed = false;
                    while i < chars.len() {
                        if (chars[i] == '\\' || chars[i] == '`')
                            && i + 1 < chars.len()
                            && chars[i + 1] == '"'
                        {
                            token.push('"');
                            i += 2;
                            continue;
                        }
                        if chars[i] == '"' {
                            i += 1;
                            closed = true;
                            break;
                        }
                        token.push(chars[i]);
                        i += 1;
                    }
                    if !closed {
                        return Err(format!("Unclosed double quote in command: {stmt}"));
                    }
                }
                ch => {
                    token.push(ch);
                    i += 1;
                }
            }
        }
        tokens.push(token);
    }

    Ok(tokens)
}

fn is_ffmpeg_executable_token(tok: &str) -> bool {
    let trimmed = tok.trim();
    if trimmed.is_empty() {
        return false;
    }
    let normalized = trimmed.replace('\\', "/");
    let file_name = normalized.rsplit('/').next().unwrap_or(&normalized);
    let lower = file_name.to_ascii_lowercase();
    let stem = lower.strip_suffix(".exe").unwrap_or(&lower);
    stem == "ffmpeg" || stem.starts_with("ffmpeg-") || stem.starts_with("ffmpeg_")
}

fn normalize_null_sink_in_args(args: &mut [String]) {
    let host_null = if cfg!(windows) { "NUL" } else { "/dev/null" };
    let mut i = 0usize;
    while i < args.len() {
        if args[i] == "-f" && i + 2 < args.len() && args[i + 1].eq_ignore_ascii_case("null") {
            let sink = &args[i + 2];
            if sink.eq_ignore_ascii_case("NUL") || sink == "/dev/null" {
                args[i + 2] = host_null.to_string();
            }
        }
        i += 1;
    }
}

fn extract_pass_num(args: &[String]) -> Option<u8> {
    let mut i = 0usize;
    while i + 1 < args.len() {
        let flag = args[i].as_str();
        let val = args[i + 1].as_str();
        if flag == "-pass" || flag == "-pass:v" {
            if let Ok(p) = val.trim().parse::<u8>() {
                return Some(p);
            }
        } else if matches!(flag, "-x265-params" | "-x264-params" | "-svtav1-params") {
            for part in val.split(':') {
                if let Some(p_str) = part.strip_prefix("pass=") {
                    if let Ok(p) = p_str.trim().parse::<u8>() {
                        return Some(p);
                    }
                }
            }
        }
        i += 1;
    }
    None
}

fn parse_invocation(raw_tokens: Vec<String>) -> Result<PassInvocation, String> {
    if raw_tokens.is_empty() {
        return Err("Empty command.".to_string());
    }
    if !is_ffmpeg_executable_token(&raw_tokens[0]) {
        return Err(format!(
            "Unsupported command '{}': FFsake Runner only executes ffmpeg commands.",
            raw_tokens[0]
        ));
    }

    let mut iter = raw_tokens.into_iter();
    let executable = iter.next().unwrap_or_else(|| "ffmpeg".to_string());
    let mut args: Vec<String> = iter.collect();
    if args.is_empty() {
        return Err("FFmpeg command has no arguments.".to_string());
    }
    normalize_null_sink_in_args(&mut args);

    let pass_num = extract_pass_num(&args);
    let mut input_paths = Vec::new();
    let mut trim_start_sec: Option<f64> = None;
    let mut trim_duration_sec: Option<f64> = None;
    let mut trim_to_sec: Option<f64> = None;
    let mut overwrite = OverwriteHint::Unspecified;
    let mut passlogfile: Option<String> = None;

    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "-y" => overwrite = OverwriteHint::Yes,
            "-n" => overwrite = OverwriteHint::No,
            "-i" if i + 1 < args.len() => {
                input_paths.push(args[i + 1].clone());
                i += 1;
            }
            "-ss" if i + 1 < args.len() && trim_start_sec.is_none() => {
                trim_start_sec = parse_timestamp_seconds(&args[i + 1]);
                i += 1;
            }
            "-t" if i + 1 < args.len() && trim_duration_sec.is_none() => {
                trim_duration_sec = parse_timestamp_seconds(&args[i + 1]);
                i += 1;
            }
            "-to" if i + 1 < args.len() && trim_to_sec.is_none() => {
                trim_to_sec = parse_timestamp_seconds(&args[i + 1]);
                i += 1;
            }
            "-passlogfile" if i + 1 < args.len() => {
                passlogfile = Some(args[i + 1].clone());
                i += 1;
            }
            "-x265-params" | "-x264-params" if i + 1 < args.len() && passlogfile.is_none() => {
                for part in args[i + 1].split(':') {
                    if let Some(stats) = part.trim().strip_prefix("stats=") {
                        let s = stats.trim();
                        if !s.is_empty() {
                            passlogfile = Some(s.to_string());
                            break;
                        }
                    }
                }
                i += 1;
            }
            _ => {}
        }
        i += 1;
    }

    let raw_last = args.last().cloned().unwrap_or_default();
    let output_path = if raw_last.starts_with('-') && raw_last != "-" {
        String::new()
    } else {
        raw_last
    };
    let is_null_output = output_path.eq_ignore_ascii_case("NUL") || output_path == "/dev/null";

    Ok(PassInvocation {
        executable,
        args,
        input_paths,
        output_path,
        pass_num,
        trim_start_sec,
        trim_duration_sec,
        trim_to_sec,
        overwrite,
        is_null_output,
        passlogfile,
    })
}

pub fn parse_commands(raw: &str) -> Result<Vec<EncodeJob>, String> {
    let collapsed = collapse_continuations(raw);
    let statements = split_statements(&collapsed);
    let mut invocations = Vec::new();

    for stmt in statements {
        let Some(cleaned) = strip_statement_wrappers(&stmt) else {
            continue;
        };
        let tokens = tokenize_statement(&cleaned)?;
        if tokens.is_empty() {
            continue;
        }
        invocations.push(parse_invocation(tokens)?);
    }

    if invocations.is_empty() {
        return Err(
            "No FFmpeg commands found. Paste an FFmpeg command or generate one in FFsake."
                .to_string(),
        );
    }

    let mut jobs = Vec::new();
    let mut i = 0usize;
    while i < invocations.len() {
        let first = invocations[i].clone();
        let mut passes = vec![first.clone()];

        if first.pass_num == Some(1) && i + 1 < invocations.len() {
            let second = &invocations[i + 1];
            let norm = |p: &String| -> String {
                let s = p.replace('\\', "/");
                if cfg!(windows) {
                    s.to_ascii_lowercase()
                } else {
                    s
                }
            };
            let same_input = match (first.input_paths.first(), second.input_paths.first()) {
                (Some(a), Some(b)) => norm(a) == norm(b),
                (None, None) => true,
                _ => false,
            };
            if second.pass_num == Some(2) && same_input {
                passes.push(second.clone());
                i += 1;
            }
        }

        let final_pass = passes.last().unwrap_or(&first);
        let primary_input = final_pass.input_paths.first().cloned().unwrap_or_default();
        let output_path = final_pass.output_path.clone();
        let display_src = if !output_path.is_empty() && !final_pass.is_null_output {
            &output_path
        } else if !primary_input.is_empty() {
            &primary_input
        } else {
            "FFmpeg Job"
        };
        let title = display_src
            .rsplit(['/', '\\'])
            .next()
            .filter(|n| !n.is_empty())
            .unwrap_or(display_src)
            .to_string();

        let next_idx = jobs.len();
        jobs.push(EncodeJob {
            id: 0,
            index: next_idx,
            title,
            primary_input,
            output_path,
            passes,
            expected_duration_sec: None,
            status: JobStatus::Pending,
            progress: 0.0,
            note: String::new(),
        });
        i += 1;
    }

    Ok(jobs)
}

/// Computes effective encode duration accounting for `-ss`, `-t`, `-to`, and input duration.
pub fn compute_effective_duration(
    probed_duration: Option<f64>,
    trim_start: Option<f64>,
    trim_duration: Option<f64>,
    trim_to: Option<f64>,
) -> Option<f64> {
    if let Some(t) = trim_duration.filter(|&d| d > 0.0) {
        if let Some(src) = probed_duration {
            let start = trim_start.unwrap_or(0.0).max(0.0);
            let avail = (src - start).max(0.0);
            if avail > 0.0 {
                return Some(t.min(avail));
            }
        }
        return Some(t);
    }

    if let Some(to_sec) = trim_to.filter(|&d| d > 0.0) {
        let start = trim_start.unwrap_or(0.0).max(0.0);
        if to_sec > start {
            let span = to_sec - start;
            if let Some(src) = probed_duration {
                let avail = (src - start).max(0.0);
                if avail > 0.0 {
                    return Some(span.min(avail));
                }
            }
            return Some(span);
        }
    }

    probed_duration.map(|src| {
        let start = trim_start.unwrap_or(0.0).max(0.0);
        let rem = src - start;
        if rem > 0.0 {
            rem
        } else {
            src
        }
    })
}

pub fn probe_job_duration(
    job: &EncodeJob,
    ffprobe_exe: &str,
    cancel_flag: Option<&AtomicBool>,
) -> Option<f64> {
    let pass = job.passes.last()?;
    let mut probed_dur: Option<f64> = None;
    for inp in &pass.input_paths {
        if cancel_flag.is_some_and(|f| f.load(std::sync::atomic::Ordering::Relaxed)) {
            return None;
        }
        let trimmed = inp.trim();
        if trimmed.is_empty() || !Path::new(trimmed).is_file() {
            continue;
        }
        if let Ok(p) = probe_media_file(trimmed, ffprobe_exe, Duration::from_secs(6), cancel_flag) {
            if p.duration > 0.0 {
                probed_dur = Some(probed_dur.map_or(p.duration, |prev| prev.max(p.duration)));
            }
        }
    }

    compute_effective_duration(
        probed_dur,
        pass.trim_start_sec,
        pass.trim_duration_sec,
        pass.trim_to_sec,
    )
}

/// Inserts `-progress pipe:1` before user arguments unless the command already sets
/// `-progress` or writes encoded output to stdout (`-` or `pipe:`).
pub fn build_execution_args(original_args: &[String]) -> (Vec<String>, bool) {
    let has_progress = original_args.iter().any(|a| a == "-progress");
    let outputs_stdout = original_args
        .last()
        .map(|a| a == "-" || a.starts_with("pipe:"))
        .unwrap_or(false);

    if has_progress || outputs_stdout {
        return (original_args.to_vec(), has_progress && !outputs_stdout);
    }

    let mut out = Vec::with_capacity(original_args.len() + 2);
    out.push("-progress".to_string());
    out.push("pipe:1".to_string());
    out.extend(original_args.iter().cloned());
    (out, true)
}

/// Parses one line of FFmpeg `-progress pipe:1` key=value output.
pub fn parse_progress_kv(line: &str, state: &mut ProgressSnapshot) {
    let Some((raw_k, raw_v)) = line.split_once('=') else {
        return;
    };
    let key = raw_k.trim();
    let val = raw_v.trim();
    if val.is_empty() || val.eq_ignore_ascii_case("N/A") {
        return;
    }

    match key {
        "out_time_us" => {
            if let Ok(us) = val.parse::<i64>() {
                if us >= 0 {
                    state.out_time_sec = Some(us as f64 / 1_000_000.0);
                }
            }
        }
        "out_time_ms" => {
            // FFmpeg notoriously writes microseconds into out_time_ms; only fall back if out_time_us wasn't set.
            if state.out_time_sec.is_none() {
                if let Ok(us) = val.parse::<i64>() {
                    if us >= 0 {
                        state.out_time_sec = Some(us as f64 / 1_000_000.0);
                    }
                }
            }
        }
        "out_time" => {
            if let Some(sec) = parse_timestamp_seconds(val) {
                state.out_time_sec = Some(sec);
            }
        }
        "speed" => {
            state.speed = val.to_string();
        }
        "fps" => {
            state.fps = val.to_string();
        }
        "bitrate" => {
            state.bitrate = val.to_string();
        }
        "total_size" => {
            if let Ok(bytes) = val.parse::<u64>() {
                state.total_size_bytes = Some(bytes);
            }
        }
        "progress" if val == "end" => {
            state.finished = true;
        }
        _ => {}
    }
}

/// Fallback parser extracting `time=...` and `speed=...` from FFmpeg stderr status lines.
pub fn parse_stderr_stats(line: &str, state: &mut ProgressSnapshot) {
    for token in line.split_whitespace() {
        if let Some(t_val) = token.strip_prefix("time=") {
            if let Some(sec) = parse_timestamp_seconds(t_val) {
                state.out_time_sec = Some(sec);
            }
        } else if let Some(s_val) = token.strip_prefix("speed=") {
            if !s_val.eq_ignore_ascii_case("N/A") {
                state.speed = s_val.to_string();
            }
        } else if let Some(f_val) = token.strip_prefix("fps=") {
            if !f_val.eq_ignore_ascii_case("N/A") {
                state.fps = f_val.to_string();
            }
        }
    }
}

pub fn format_eta_clock(seconds: f64) -> String {
    if !seconds.is_finite() || seconds < 0.0 {
        return "--:--".to_string();
    }
    let total = seconds.round() as u64;
    let hrs = total / 3600;
    let mins = (total % 3600) / 60;
    let secs = total % 60;
    if hrs > 0 {
        format!("{hrs:02}:{mins:02}:{secs:02}")
    } else {
        format!("{mins:02}:{secs:02}")
    }
}
