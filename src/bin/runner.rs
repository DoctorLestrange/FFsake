#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(target_os = "macos")]
use ffsake::cpu_affinity::MacCpuGovernor;
use ffsake::cpu_affinity::{
    apply_live_cpu_constraint, detect_cpu_topology, format_core_list_compact, format_cpu_summary,
    normalize_custom_cores, query_process_affinity_cpus, resolve_target_cores,
    spawn_ffmpeg_constrained, CpuConstraint, CpuTopology,
};
use ffsake::ffprobe::{check_binary_version, resolve_binary};
use ffsake::models::RunnerSettings;
use ffsake::persistence::PersistenceManager;
use ffsake::runner_core::{
    build_execution_args, format_eta_clock, parse_commands, parse_progress_kv, parse_stderr_stats,
    probe_job_duration, ConsoleBuffer, EncodeJob, JobStatus, OverwriteHint, ProgressSnapshot,
};
use ffsake::single_instance::{acquire_or_forward, InstanceAcquireResult, IpcHandoffMessage};
use slint::{CloseRequestResponse, Model, ModelRc, Timer, TimerMode, VecModel};
use std::cell::RefCell;
use std::collections::VecDeque;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use slint::winit_030::{winit::event::WindowEvent, EventResult, WinitWindowAccessor};

include!(concat!(env!("OUT_DIR"), "/runner.rs"));

#[cfg(windows)]
mod os_proc {
    use std::ffi::c_void;

    const PROCESS_TERMINATE: u32 = 0x0001;
    const PROCESS_SUSPEND_RESUME: u32 = 0x0800;

    #[link(name = "kernel32")]
    extern "system" {
        fn OpenProcess(
            dw_desired_access: u32,
            b_inherit_handle: i32,
            dw_process_id: u32,
        ) -> *mut c_void;
        fn TerminateProcess(h_process: *mut c_void, u_exit_code: u32) -> i32;
        fn CloseHandle(h_object: *mut c_void) -> i32;
    }

    #[link(name = "ntdll")]
    extern "system" {
        fn NtSuspendProcess(process_handle: *mut c_void) -> i32;
        fn NtResumeProcess(process_handle: *mut c_void) -> i32;
    }

    pub fn suspend_pid(pid: u32) -> Result<(), String> {
        let handle = unsafe { OpenProcess(PROCESS_SUSPEND_RESUME, 0, pid) };
        if handle.is_null() {
            return Err(format!("Failed to open process {pid} for suspension."));
        }
        let status = unsafe { NtSuspendProcess(handle) };
        unsafe { CloseHandle(handle) };
        if status == 0 {
            Ok(())
        } else {
            Err(format!(
                "NtSuspendProcess returned NTSTATUS 0x{status:08X}."
            ))
        }
    }

    pub fn resume_pid(pid: u32) -> Result<(), String> {
        let handle = unsafe { OpenProcess(PROCESS_SUSPEND_RESUME, 0, pid) };
        if handle.is_null() {
            return Err(format!("Failed to open process {pid} for resume."));
        }
        let status = unsafe { NtResumeProcess(handle) };
        unsafe { CloseHandle(handle) };
        if status == 0 {
            Ok(())
        } else {
            Err(format!("NtResumeProcess returned NTSTATUS 0x{status:08X}."))
        }
    }

    pub fn terminate_pid(pid: u32) {
        let _ = resume_pid(pid);
        let handle = unsafe { OpenProcess(PROCESS_TERMINATE, 0, pid) };
        if !handle.is_null() {
            unsafe {
                TerminateProcess(handle, 1);
                CloseHandle(handle);
            }
        }
    }
}

#[cfg(unix)]
mod os_proc {
    pub fn suspend_pid(pid: u32) -> Result<(), String> {
        let rc = unsafe { libc::kill(pid as libc::pid_t, libc::SIGSTOP) };
        if rc == 0 {
            Ok(())
        } else {
            Err(format!("Failed to send SIGSTOP to PID {pid}."))
        }
    }

    pub fn resume_pid(pid: u32) -> Result<(), String> {
        let rc = unsafe { libc::kill(pid as libc::pid_t, libc::SIGCONT) };
        if rc == 0 {
            Ok(())
        } else {
            Err(format!("Failed to send SIGCONT to PID {pid}."))
        }
    }

    pub fn terminate_pid(pid: u32) {
        let _ = unsafe { libc::kill(pid as libc::pid_t, libc::SIGCONT) };
        let _ = unsafe { libc::kill(pid as libc::pid_t, libc::SIGKILL) };
    }
}

#[derive(Debug)]
struct EngineShared {
    jobs: Vec<EncodeJob>,
    is_running: bool,
    is_paused: bool,
    current_job_idx: Option<usize>,
    current_pass_idx: usize,
    current_snapshot: ProgressSnapshot,
    active_pid: Option<u32>,
    started_at: Option<Instant>,
    pause_started_at: Option<Instant>,
    paused_accumulated: Duration,
    console: ConsoleBuffer,
    console_revision: u64,
    jobs_revision: u64,
    last_output_path: Option<String>,
    banner: Option<(i32, String)>, // 0=info, 1=warn, 2=err
    overall_badge: (i32, String),  // 0=idle, 1=running, 2=paused, 3=done, 4=err
    run_id: u64,
    next_job_id: u64,
    queue_customized: bool,
    run_baseline_progress: f32,
    #[cfg(target_os = "macos")]
    mac_governor: Option<MacCpuGovernor>,
}

fn normalized_output_key(path: &str) -> Option<String> {
    let trimmed = path.trim();
    if trimmed.is_empty()
        || trimmed.eq_ignore_ascii_case("NUL")
        || trimmed == "/dev/null"
        || trimmed == "-"
    {
        return None;
    }
    let abs = std::path::absolute(trimmed).unwrap_or_else(|_| PathBuf::from(trimmed));
    let s = abs.to_string_lossy();
    if cfg!(windows) {
        Some(s.replace('/', "\\").to_ascii_lowercase())
    } else {
        Some(s.into_owned())
    }
}

impl EngineShared {
    fn new() -> Self {
        Self {
            jobs: Vec::new(),
            is_running: false,
            is_paused: false,
            current_job_idx: None,
            current_pass_idx: 0,
            current_snapshot: ProgressSnapshot::default(),
            active_pid: None,
            started_at: None,
            pause_started_at: None,
            paused_accumulated: Duration::ZERO,
            console: ConsoleBuffer::new(4500),
            console_revision: 0,
            jobs_revision: 0,
            last_output_path: None,
            banner: None,
            overall_badge: (0, "Idle".to_string()),
            run_id: 0,
            next_job_id: 1,
            queue_customized: false,
            run_baseline_progress: 0.0,
            #[cfg(target_os = "macos")]
            mac_governor: None,
        }
    }

    fn alloc_job_id(&mut self) -> u64 {
        let id = self.next_job_id;
        // Keep IDs positive and safely within signed 32-bit range for Slint row callbacks.
        self.next_job_id = if id >= (i32::MAX as u64) - 1 {
            1
        } else {
            id + 1
        };
        id
    }

    fn is_job_editable(&self, pos: usize) -> bool {
        let Some(j) = self.jobs.get(pos) else {
            return false;
        };
        if j.status != JobStatus::Pending {
            return false;
        }
        !self.is_running || self.current_job_idx.is_none_or(|cur| pos > cur)
    }

    fn reindex_and_refresh_badge(&mut self) {
        for (i, j) in self.jobs.iter_mut().enumerate() {
            j.index = i;
        }
        let total = self.jobs.len();
        if self.is_running {
            if let Some(cidx) = self.current_job_idx {
                if self.is_paused {
                    self.overall_badge = (2, format!("Paused · {}/{total}", cidx + 1));
                } else {
                    self.overall_badge = (1, format!("Running · {}/{total}", cidx + 1));
                }
            }
        } else if total == 0 {
            self.overall_badge = (0, "Idle".to_string());
        } else if self.jobs.iter().any(|j| j.status == JobStatus::Pending)
            && self.overall_badge.0 != 1
        {
            self.overall_badge = (0, "Ready".to_string());
        }
        self.jobs_revision += 1;
    }

    fn replace_jobs(&mut self, mut jobs: Vec<EncodeJob>) {
        for j in &mut jobs {
            j.id = self.alloc_job_id();
        }
        self.jobs = jobs;
        self.queue_customized = false;
        self.reindex_and_refresh_badge();
    }

    fn append_jobs(&mut self, mut incoming: Vec<EncodeJob>) -> Vec<(u64, EncodeJob)> {
        let mut added = Vec::with_capacity(incoming.len());
        for mut j in incoming.drain(..) {
            j.id = self.alloc_job_id();
            j.status = JobStatus::Pending;
            j.progress = 0.0;
            j.note.clear();
            let id = j.id;
            added.push((id, j.clone()));
            self.jobs.push(j);
        }
        if !added.is_empty() {
            self.queue_customized = true;
            let titles: Vec<&str> = added.iter().map(|(_, j)| j.title.as_str()).collect();
            let summary = if titles.len() <= 3 {
                titles.join(", ")
            } else {
                format!(
                    "{}, ... (+{} more)",
                    titles[..2].join(", "),
                    titles.len() - 2
                )
            };
            self.console
                .push_line(format!("[Queue] Added {} job(s): {summary}", added.len()));
            self.console_revision += 1;
            self.reindex_and_refresh_badge();
        }
        added
    }

    fn move_pending_job(&mut self, job_id: u64, delta: i32) -> Result<bool, &'static str> {
        let Some(pos) = self.jobs.iter().position(|j| j.id == job_id) else {
            return Err("Job is no longer in the queue.");
        };
        if !self.is_job_editable(pos) {
            return Err("Cannot reorder a job that has already started.");
        }
        let target_opt = if delta < 0 {
            pos.checked_sub(1)
        } else if delta > 0 {
            let next = pos + 1;
            (next < self.jobs.len()).then_some(next)
        } else {
            None
        };
        let Some(target) = target_opt else {
            return Ok(false);
        };
        if !self.is_job_editable(target) {
            return Err("Cannot move a pending job past an active or completed job.");
        }
        self.jobs.swap(pos, target);
        self.queue_customized = true;
        self.reindex_and_refresh_badge();
        Ok(true)
    }

    fn remove_pending_job(&mut self, job_id: u64) -> Result<String, &'static str> {
        let Some(pos) = self.jobs.iter().position(|j| j.id == job_id) else {
            return Err("Job is no longer in the queue.");
        };
        if !self.is_job_editable(pos) {
            return Err("Cannot remove a job that has already started.");
        }
        let removed = self.jobs.remove(pos);
        self.queue_customized = true;
        self.console
            .push_line(format!("[Queue] Removed pending job: {}", removed.title));
        self.console_revision += 1;
        self.reindex_and_refresh_badge();
        Ok(removed.title)
    }

    fn find_duplicate_output(&self, incoming: &[EncodeJob]) -> Option<String> {
        let mut seen: std::collections::HashSet<String> = self
            .jobs
            .iter()
            .filter(|j| {
                matches!(
                    j.status,
                    JobStatus::Pending | JobStatus::Running | JobStatus::Paused
                )
            })
            .filter_map(|j| normalized_output_key(&j.output_path))
            .collect();
        for j in incoming {
            if let Some(key) = normalized_output_key(&j.output_path) {
                if !seen.insert(key) {
                    return Some(j.title.clone());
                }
            }
        }
        None
    }

    fn effective_elapsed(&self) -> Duration {
        let Some(start) = self.started_at else {
            return Duration::ZERO;
        };
        let active_pause = self
            .pause_started_at
            .map(|p| p.elapsed())
            .unwrap_or(Duration::ZERO);
        start
            .elapsed()
            .saturating_sub(self.paused_accumulated)
            .saturating_sub(active_pause)
    }

    fn total_progress_fraction(&self) -> f32 {
        let count = self.jobs.len();
        if count == 0 {
            return 0.0;
        }
        let all_known = self
            .jobs
            .iter()
            .all(|j| j.expected_duration_sec.is_some_and(|d| d > 0.0));
        if all_known {
            let mut total_w = 0.0f64;
            let mut done_w = 0.0f64;
            for j in &self.jobs {
                let w = j.expected_duration_sec.unwrap_or(1.0).max(0.1);
                total_w += w;
                let frac = match j.status {
                    JobStatus::Completed | JobStatus::Skipped | JobStatus::Failed => 1.0,
                    JobStatus::Running | JobStatus::Paused => j.progress.clamp(0.0, 1.0) as f64,
                    JobStatus::Pending | JobStatus::Cancelled => j.progress.clamp(0.0, 1.0) as f64,
                };
                done_w += w * frac;
            }
            if total_w > 0.0 {
                return (done_w / total_w).clamp(0.0, 1.0) as f32;
            }
        }
        let sum: f32 = self
            .jobs
            .iter()
            .map(|j| match j.status {
                JobStatus::Completed | JobStatus::Skipped | JobStatus::Failed => 1.0,
                _ => j.progress.clamp(0.0, 1.0),
            })
            .sum();
        (sum / count as f32).clamp(0.0, 1.0)
    }
}

struct RunnerController {
    persistence: PersistenceManager,
    settings: RunnerSettings,
    engine: Arc<Mutex<EngineShared>>,
    cancel_flag: Arc<AtomicBool>,
    skip_flag: Arc<AtomicBool>,
    pending_ipc_commands: Option<String>,
    last_rendered_console_rev: u64,
    last_rendered_jobs_rev: u64,
    allow_close_now: bool,

    cpu_topo: CpuTopology,
    cpu_constraint: Arc<Mutex<CpuConstraint>>,
    user_paused: Arc<AtomicBool>,
    draft_custom_cores: Vec<usize>,
    draft_cpu_limit_mode: String,
    draft_cpu_thread_count: i32,
    draft_cpu_prefer_physical: bool,
    cpu_has_pending_changes: bool,

    // Window tracking
    pending_initial_maximize: bool,
    initial_max_deadline: Option<Instant>,
    monitor_bounds_checked: bool,
    window_maximized: bool,
    last_normal_width: i32,
    last_normal_height: i32,
    last_normal_x: Option<i32>,
    last_normal_y: Option<i32>,

    autosave_timer: Timer,
    poll_timer: Timer,
    copy_timer: Timer,
    ipc_timer: Timer,
}

impl RunnerController {
    fn new(persistence: PersistenceManager) -> Self {
        let mut settings = persistence.load_runner_settings();
        let cpu_topo = detect_cpu_topology();
        let max_cores = cpu_topo.allowed_cpus.len().max(1) as i32;
        settings.cpu_thread_count = settings.cpu_thread_count.clamp(1, max_cores);
        if !cpu_topo.supports_custom_mask && settings.cpu_limit_mode == "custom" {
            settings.cpu_limit_mode = "count".to_string();
        }
        let initial_constraint = CpuConstraint::from_settings(
            &settings.cpu_limit_mode,
            settings.cpu_thread_count,
            settings.cpu_prefer_physical,
            &settings.cpu_custom_cores,
            &cpu_topo,
        );
        let mut draft_custom_cores =
            normalize_custom_cores(&settings.cpu_custom_cores, &cpu_topo.allowed_cpus);
        if draft_custom_cores.is_empty() {
            draft_custom_cores = cpu_topo.allowed_cpus.clone();
        }
        let draft_cpu_limit_mode = settings.cpu_limit_mode.clone();
        let draft_cpu_thread_count = settings.cpu_thread_count;
        let draft_cpu_prefer_physical = settings.cpu_prefer_physical;
        Self {
            persistence,
            last_normal_width: settings.window_width,
            last_normal_height: settings.window_height,
            last_normal_x: settings.window_x,
            last_normal_y: settings.window_y,
            window_maximized: settings.window_maximized,
            pending_initial_maximize: settings.window_maximized,
            initial_max_deadline: None,
            monitor_bounds_checked: false,
            settings,
            engine: Arc::new(Mutex::new(EngineShared::new())),
            cancel_flag: Arc::new(AtomicBool::new(false)),
            skip_flag: Arc::new(AtomicBool::new(false)),
            pending_ipc_commands: None,
            last_rendered_console_rev: u64::MAX,
            last_rendered_jobs_rev: u64::MAX,
            allow_close_now: false,
            cpu_topo,
            cpu_constraint: Arc::new(Mutex::new(initial_constraint)),
            user_paused: Arc::new(AtomicBool::new(false)),
            draft_custom_cores,
            draft_cpu_limit_mode,
            draft_cpu_thread_count,
            draft_cpu_prefer_physical,
            cpu_has_pending_changes: false,
            autosave_timer: Timer::default(),
            poll_timer: Timer::default(),
            copy_timer: Timer::default(),
            ipc_timer: Timer::default(),
        }
    }

    fn current_cpu_constraint(&self) -> CpuConstraint {
        CpuConstraint::from_settings(
            &self.settings.cpu_limit_mode,
            self.settings.cpu_thread_count,
            self.settings.cpu_prefer_physical,
            &self.settings.cpu_custom_cores,
            &self.cpu_topo,
        )
    }

    fn reset_cpu_draft_to_committed(&mut self) {
        self.draft_cpu_limit_mode = self.settings.cpu_limit_mode.clone();
        self.draft_cpu_thread_count = self.settings.cpu_thread_count;
        self.draft_cpu_prefer_physical = self.settings.cpu_prefer_physical;
        let mut custom =
            normalize_custom_cores(&self.settings.cpu_custom_cores, &self.cpu_topo.allowed_cpus);
        if custom.is_empty() {
            custom = self.cpu_topo.allowed_cpus.clone();
        }
        self.draft_custom_cores = custom;
        self.cpu_has_pending_changes = false;
    }

    fn recompute_cpu_pending(&mut self) {
        if self.draft_cpu_limit_mode == "custom" {
            self.cpu_has_pending_changes = self.settings.cpu_limit_mode != "custom";
        } else if self.draft_cpu_limit_mode == "count" {
            self.cpu_has_pending_changes = self.settings.cpu_limit_mode != "count"
                || self.draft_cpu_thread_count != self.settings.cpu_thread_count
                || self.draft_cpu_prefer_physical != self.settings.cpu_prefer_physical;
        } else {
            self.cpu_has_pending_changes = self.settings.cpu_limit_mode != "all";
        }
    }

    fn sync_cpu_ui(&self, ui: &RunnerWindow) {
        let constraint = self.current_cpu_constraint();
        *self.cpu_constraint.lock().unwrap() = constraint.clone();

        let st = ui.global::<RunnerState>();
        let mode_labels: Vec<slint::SharedString> = if self.cpu_topo.supports_custom_mask {
            vec![
                "Auto (All Cores)".into(),
                "Limit Threads".into(),
                "Specific Cores...".into(),
            ]
        } else {
            vec!["Auto (All Cores)".into(), "Limit Threads".into()]
        };
        st.set_cpu_mode_labels(ModelRc::new(VecModel::from(mode_labels)));

        let shown_mode = if self.cpu_has_pending_changes {
            self.draft_cpu_limit_mode.as_str()
        } else {
            self.settings.cpu_limit_mode.as_str()
        };
        let mode_idx = match shown_mode {
            "count" => 1,
            "custom" if self.cpu_topo.supports_custom_mask => 2,
            _ => 0,
        };
        st.set_cpu_mode_idx(mode_idx);
        let max_cores = self.cpu_topo.allowed_cpus.len().max(1) as i32;
        st.set_cpu_max_cores(max_cores);
        let shown_count = if self.cpu_has_pending_changes {
            self.draft_cpu_thread_count
        } else {
            self.settings.cpu_thread_count
        };
        let shown_phys = if self.cpu_has_pending_changes {
            self.draft_cpu_prefer_physical
        } else {
            self.settings.cpu_prefer_physical
        };
        st.set_cpu_thread_count(shown_count.clamp(1, max_cores));
        st.set_cpu_prefer_physical(shown_phys);
        st.set_cpu_supports_custom_mask(self.cpu_topo.supports_custom_mask);
        st.set_cpu_is_macos_quota(self.cpu_topo.is_macos_quota_only);
        st.set_cpu_pending_changes(self.cpu_has_pending_changes);

        let active_summary = format_cpu_summary(&self.cpu_topo, &constraint);
        let summary_text = if self.cpu_has_pending_changes {
            format!("Active: {active_summary} (pending)")
        } else {
            active_summary
        };
        st.set_cpu_summary_text(summary_text.into());
    }

    fn apply_cpu_change_to_active_process(&self) {
        let constraint = self.current_cpu_constraint();
        *self.cpu_constraint.lock().unwrap() = constraint.clone();

        let (is_running, active_pid) = {
            let eng = self.engine.lock().unwrap();
            (eng.is_running, eng.active_pid)
        };
        if !is_running {
            return;
        }
        if let Some(pid) = active_pid {
            #[cfg(target_os = "macos")]
            {
                let limit = mac_governor_limit(&self.cpu_topo, &constraint);
                let eng = self.engine.lock().unwrap();
                if let Some(ref gov) = eng.mac_governor {
                    gov.update_target(limit);
                }
            }
            let res = apply_live_cpu_constraint(pid, &self.cpu_topo, &constraint);
            let mut eng = self.engine.lock().unwrap();
            match res {
                Ok(summary) => {
                    eng.console
                        .push_line(format!("[CPU] Updated live policy: {summary}"));
                }
                Err(e) => {
                    eng.console
                        .push_line(format!("[CPU] Live affinity update failed: {e}"));
                }
            }
            eng.console_revision += 1;
        } else {
            let summary = format_cpu_summary(&self.cpu_topo, &constraint);
            let mut eng = self.engine.lock().unwrap();
            eng.console
                .push_line(format!("[CPU] Next pass will use: {summary}"));
            eng.console_revision += 1;
        }
    }

    fn populate_cpu_modal_model(&self, ui: &RunnerWindow) {
        let mut rows: Vec<ModelRc<CpuCoreChip>> = Vec::new();
        for chunk in self.cpu_topo.allowed_cpus.chunks(8) {
            let mut row: Vec<CpuCoreChip> = chunk
                .iter()
                .map(|&cpu| CpuCoreChip {
                    id: cpu as i32,
                    label: format!("CPU {cpu}").into(),
                    selected: self.draft_custom_cores.contains(&cpu),
                })
                .collect();
            while row.len() < 8 {
                row.push(CpuCoreChip {
                    id: -1,
                    label: "".into(),
                    selected: false,
                });
            }
            rows.push(ModelRc::new(VecModel::from(row)));
        }
        let st = ui.global::<RunnerState>();
        st.set_cpu_core_rows(ModelRc::new(VecModel::from(rows)));
        let sel = self.draft_custom_cores.len();
        let total = self.cpu_topo.allowed_cpus.len();
        st.set_cpu_modal_summary(format!("{sel} / {total} core(s) selected").into());
    }

    fn save_settings_synced(&mut self) {
        self.settings.window_maximized = self.window_maximized;
        self.settings.window_width = self.last_normal_width.max(760);
        self.settings.window_height = self.last_normal_height.max(540);
        self.settings.window_x = self.last_normal_x;
        self.settings.window_y = self.last_normal_y;
        let _ = self.persistence.save_runner_settings(&self.settings);
    }

    fn schedule_autosave(&self, ui_weak: slint::Weak<RunnerWindow>, ctrl_rc: Rc<RefCell<Self>>) {
        let weak = Rc::downgrade(&ctrl_rc);
        self.autosave_timer.start(
            TimerMode::SingleShot,
            Duration::from_millis(350),
            move || {
                if ui_weak.upgrade().is_none() {
                    return;
                }
                if let Some(rc) = weak.upgrade() {
                    rc.borrow_mut().save_settings_synced();
                }
            },
        );
    }

    fn apply_theme_and_binaries(&self, ui: &RunnerWindow) {
        let is_dark = self.settings.theme == "dark";
        ui.global::<Theme>().set_dark(is_dark);
        let st = ui.global::<RunnerState>();
        st.set_theme_button_text(if is_dark {
            "Light".into()
        } else {
            "Dark".into()
        });
        st.set_auto_scroll(self.settings.auto_scroll);

        let ffmpeg_res = resolve_binary(&self.settings.ffmpeg_path, "ffmpeg");
        let (ffmpeg_ok, _) = check_binary_version(&self.settings.ffmpeg_path, "ffmpeg");
        if ffmpeg_res.is_some() && ffmpeg_ok {
            st.set_ffmpeg_ok(true);
            st.set_ffmpeg_status_text("ffmpeg ready".into());
        } else {
            st.set_ffmpeg_ok(false);
            st.set_ffmpeg_status_text("ffmpeg missing".into());
        }
    }

    fn parse_command_box_into_queue(&self, ui: &RunnerWindow, show_error_banner: bool) {
        let st = ui.global::<RunnerState>();
        let raw = st.get_commands_text().to_string();
        let mut eng = self.engine.lock().unwrap();
        if eng.is_running {
            return;
        }
        if raw.trim().is_empty() {
            eng.jobs.clear();
            eng.queue_customized = false;
            eng.jobs_revision += 1;
            eng.overall_badge = (0, "Idle".to_string());
            if show_error_banner {
                eng.banner = None;
            }
            drop(eng);
            self.sync_ui_from_engine(ui);
            return;
        }
        match parse_commands(&raw) {
            Ok(jobs) => {
                eng.replace_jobs(jobs);
                eng.overall_badge = (0, "Ready".to_string());
                if show_error_banner {
                    eng.banner = None;
                }
            }
            Err(e) => {
                eng.jobs.clear();
                eng.queue_customized = false;
                eng.jobs_revision += 1;
                eng.overall_badge = (4, "Parse Error".to_string());
                if show_error_banner {
                    eng.banner = Some((2, e));
                }
            }
        }
        drop(eng);
        self.sync_ui_from_engine(ui);
    }

    fn sync_ui_from_engine(&self, _ui: &RunnerWindow) {
        // Implemented via free function syncing & updating revision tracking safely.
    }
}

fn sync_runner_ui(ui: &RunnerWindow, ctrl_rc: &Rc<RefCell<RunnerController>>) -> bool {
    let st = ui.global::<RunnerState>();
    let (
        jobs_rows_opt,
        queue_summary,
        is_running,
        is_paused,
        can_start,
        can_open_output,
        cur_prog,
        cur_indet,
        cur_label,
        cur_metrics,
        tot_prog,
        tot_label,
        tot_metrics,
        badge_kind,
        badge_text,
        banner,
        console_rev,
        jobs_rev,
        console_text_opt,
    ) = {
        let mut ctrl = ctrl_rc.borrow_mut();
        let last_console_rev = ctrl.last_rendered_console_rev;
        let last_jobs_rev = ctrl.last_rendered_jobs_rev;
        let ffmpeg_ok = st.get_ffmpeg_ok();
        let has_cmd_text = !st.get_commands_text().trim().is_empty();

        let (
            jobs_rows_opt,
            queue_summary,
            is_running,
            is_paused,
            can_start,
            can_open_output,
            cur_prog,
            cur_indet,
            cur_label,
            cur_metrics,
            tot_prog,
            tot_label,
            tot_metrics,
            badge_kind,
            badge_text,
            banner,
            console_rev,
            jobs_rev,
            console_text_opt,
        ) = {
            let eng = ctrl.engine.lock().unwrap();
            let count = eng.jobs.len();
            let done_cnt = eng
                .jobs
                .iter()
                .filter(|j| matches!(j.status, JobStatus::Completed | JobStatus::Skipped))
                .count();
            let fail_cnt = eng
                .jobs
                .iter()
                .filter(|j| j.status == JobStatus::Failed)
                .count();
            let pending_cnt = eng
                .jobs
                .iter()
                .filter(|j| j.status == JobStatus::Pending)
                .count();

            let jobs_rows_opt = if eng.jobs_revision != last_jobs_rev {
                let mut rows = Vec::with_capacity(count);
                for (pos, j) in eng.jobs.iter().enumerate() {
                    let is_cur = eng.current_job_idx == Some(pos);
                    let editable = eng.is_job_editable(pos);
                    let can_up = editable && pos > 0 && eng.is_job_editable(pos - 1);
                    let can_down = editable && pos + 1 < count && eng.is_job_editable(pos + 1);
                    let pass_tag = if j.is_two_pass() {
                        if is_cur && eng.is_running {
                            format!("2-pass ({}/{})", eng.current_pass_idx + 1, j.passes.len())
                        } else {
                            "2-pass".to_string()
                        }
                    } else {
                        "1-pass".to_string()
                    };
                    let dur_part = j
                        .expected_duration_sec
                        .map(format_eta_clock)
                        .unwrap_or_else(|| "unknown dur".to_string());
                    let subtitle = if !j.note.is_empty() {
                        format!("{pass_tag} · {}", j.note)
                    } else {
                        format!("{pass_tag} · {dur_part}")
                    };
                    let pct = if matches!(j.status, JobStatus::Completed) {
                        "100%".to_string()
                    } else if j.expected_duration_sec.is_some() || j.progress > 0.0 {
                        format!("{:.0}%", (j.progress * 100.0).clamp(0.0, 100.0))
                    } else if j.status == JobStatus::Running {
                        "...".to_string()
                    } else {
                        "--".to_string()
                    };
                    rows.push(RunnerJobRow {
                        job_id: j.id as i32,
                        index_text: format!("#{}", pos + 1).into(),
                        title: j.title.clone().into(),
                        subtitle: subtitle.into(),
                        status_text: j.status.label().into(),
                        status_code: j.status.code(),
                        progress_text: pct.into(),
                        is_current: is_cur,
                        can_move_up: can_up,
                        can_move_down: can_down,
                        can_remove: editable,
                    });
                }
                Some(rows)
            } else {
                None
            };

            let total_known_dur: f64 = eng
                .jobs
                .iter()
                .filter_map(|j| j.expected_duration_sec)
                .sum();
            let q_sum = if count == 0 {
                "0 jobs".to_string()
            } else {
                let jobs_lbl = if count == 1 { "job" } else { "jobs" };
                let pending_part = if pending_cnt > 0 && pending_cnt < count {
                    format!(" · {pending_cnt} pending")
                } else {
                    String::new()
                };
                if total_known_dur > 0.0 {
                    format!(
                        "{count} {jobs_lbl}{pending_part} · {}",
                        format_eta_clock(total_known_dur)
                    )
                } else {
                    format!("{count} {jobs_lbl}{pending_part}")
                }
            };

            let (cur_prog, cur_indet, cur_label, cur_metrics) =
                if let Some(cidx) = eng.current_job_idx {
                    if let Some(job) = eng.jobs.get(cidx) {
                        let pass_lbl = if job.is_two_pass() {
                            format!(
                                "{} (Pass {}/{})",
                                job.title,
                                eng.current_pass_idx + 1,
                                job.passes.len()
                            )
                        } else {
                            job.title.clone()
                        };
                        let speed_s = if eng.current_snapshot.speed.is_empty() {
                            String::new()
                        } else {
                            format!(" · {}", eng.current_snapshot.speed)
                        };
                        let fps_s = if eng.current_snapshot.fps.is_empty() {
                            String::new()
                        } else {
                            format!(" · {} fps", eng.current_snapshot.fps)
                        };
                        let time_s = eng
                            .current_snapshot
                            .out_time_sec
                            .map(format_eta_clock)
                            .unwrap_or_else(|| "00:00".to_string());
                        if job.expected_duration_sec.is_some() {
                            let pct = (job.progress * 100.0).clamp(0.0, 100.0);
                            (
                                job.progress.clamp(0.0, 1.0),
                                false,
                                pass_lbl,
                                format!("{pct:.1}% · {time_s}{speed_s}{fps_s}"),
                            )
                        } else {
                            (
                                0.0,
                                eng.is_running && !eng.is_paused,
                                pass_lbl,
                                format!("{time_s} encoded{speed_s}{fps_s}"),
                            )
                        }
                    } else {
                        (0.0, false, "No active job".to_string(), "0%".to_string())
                    }
                } else if count > 0
                    && eng
                        .jobs
                        .iter()
                        .all(|j| matches!(j.status, JobStatus::Completed | JobStatus::Skipped))
                {
                    (
                        1.0,
                        false,
                        "All files finished".to_string(),
                        "100%".to_string(),
                    )
                } else {
                    (0.0, false, "No active job".to_string(), "0%".to_string())
                };

            let tot_prog = eng.total_progress_fraction();
            let elapsed = eng.effective_elapsed();
            let progress_done_this_run =
                (tot_prog as f64 - eng.run_baseline_progress as f64).max(0.0);
            let progress_rem = (1.0 - tot_prog as f64).max(0.0);
            let eta_part =
                if eng.is_running && progress_done_this_run > 0.02 && progress_rem > 0.001 {
                    let rate = progress_done_this_run / elapsed.as_secs_f64().max(0.001);
                    let rem = (progress_rem / rate).max(0.0);
                    format!(" · ETA {}", format_eta_clock(rem))
                } else {
                    String::new()
                };
            let tot_label = if count == 0 {
                "Batch Progress".to_string()
            } else {
                format!(
                    "Total Progress ({done_cnt}/{count} done{})",
                    if fail_cnt > 0 {
                        format!(", {fail_cnt} failed")
                    } else {
                        String::new()
                    }
                )
            };
            let tot_metrics = format!(
                "{:.1}% · Elapsed {}{}",
                (tot_prog * 100.0).clamp(0.0, 100.0),
                format_eta_clock(elapsed.as_secs_f64()),
                eta_part
            );

            let console_text_opt = if eng.console_revision != last_console_rev {
                Some(eng.console.render_text())
            } else {
                None
            };

            let can_open_out = eng
                .last_output_path
                .as_deref()
                .map(|p| {
                    let path = Path::new(p);
                    path.exists()
                        || path
                            .parent()
                            .filter(|d| !d.as_os_str().is_empty())
                            .unwrap_or_else(|| Path::new("."))
                            .exists()
                })
                .unwrap_or(false);

            (
                jobs_rows_opt,
                q_sum,
                eng.is_running,
                eng.is_paused,
                !eng.is_running
                    && ffmpeg_ok
                    && (count > 0 || (!eng.queue_customized && has_cmd_text)),
                can_open_out,
                cur_prog,
                cur_indet,
                cur_label,
                cur_metrics,
                tot_prog,
                tot_label,
                tot_metrics,
                eng.overall_badge.0,
                eng.overall_badge.1.clone(),
                eng.banner.clone(),
                eng.console_revision,
                eng.jobs_revision,
                console_text_opt,
            )
        };

        ctrl.last_rendered_console_rev = console_rev;
        ctrl.last_rendered_jobs_rev = jobs_rev;
        (
            jobs_rows_opt,
            queue_summary,
            is_running,
            is_paused,
            can_start,
            can_open_output,
            cur_prog,
            cur_indet,
            cur_label,
            cur_metrics,
            tot_prog,
            tot_label,
            tot_metrics,
            badge_kind,
            badge_text,
            banner,
            console_rev,
            jobs_rev,
            console_text_opt,
        )
    };

    let _ = (console_rev, jobs_rev);
    if let Some(jobs_rows) = jobs_rows_opt {
        let existing_rc = st.get_queue_jobs();
        if let Some(vec_model) = existing_rc
            .as_any()
            .downcast_ref::<VecModel<RunnerJobRow>>()
        {
            if vec_model.row_count() == jobs_rows.len() {
                for (i, row) in jobs_rows.into_iter().enumerate() {
                    if vec_model.row_data(i).as_ref() != Some(&row) {
                        vec_model.set_row_data(i, row);
                    }
                }
            } else {
                st.set_queue_jobs(ModelRc::new(VecModel::from(jobs_rows)));
            }
        } else {
            st.set_queue_jobs(ModelRc::new(VecModel::from(jobs_rows)));
        }
    }
    st.set_queue_summary(queue_summary.into());
    st.set_is_running(is_running);
    st.set_is_paused(is_paused);
    st.set_can_start(can_start);
    st.set_can_open_output(can_open_output);

    st.set_current_progress(cur_prog);
    st.set_current_indeterminate(cur_indet);
    st.set_current_label(cur_label.into());
    st.set_current_metrics(cur_metrics.into());

    st.set_total_progress(tot_prog);
    st.set_total_label(tot_label.into());
    st.set_total_metrics(tot_metrics.into());

    st.set_status_badge_kind(badge_kind);
    st.set_status_badge_text(badge_text.into());

    if let Some((lvl, txt)) = banner {
        st.set_banner_level(lvl);
        st.set_banner_text(txt.into());
        st.set_banner_visible(true);
    } else {
        st.set_banner_visible(false);
    }

    if let Some(text) = console_text_opt {
        st.set_console_text(text.into());
        if st.get_auto_scroll() {
            ui.invoke_scroll_console_to_bottom();
        }
    }
    is_running
}

fn bring_window_to_front(window: &slint::Window) {
    let _ = window.show();
    window.with_winit_window(|w| {
        w.set_minimized(false);
        w.focus_window();
    });
}

fn ensure_window_on_screen(window: &slint::Window, wx: i32, wy: i32) {
    window.with_winit_window(|w| {
        if w.is_maximized() {
            return;
        }
        let size = w.outer_size();
        let phys_w = size.width.max(400) as i32;
        let phys_h = size.height.max(300) as i32;
        let right = wx + phys_w;
        let bottom = wy + phys_h;

        let on_any = w.available_monitors().any(|m| {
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

fn resolve_pass_executable(cmd_exe: &str, settings_ffmpeg: &str) -> PathBuf {
    let trimmed = cmd_exe.trim();
    let norm = trimmed.replace('\\', "/");
    let fname = norm.rsplit('/').next().unwrap_or(&norm);
    let stem = fname
        .strip_suffix(".exe")
        .or_else(|| fname.strip_suffix(".EXE"))
        .unwrap_or(fname);
    let is_generic_ffmpeg =
        !trimmed.contains('/') && !trimmed.contains('\\') && stem.eq_ignore_ascii_case("ffmpeg");
    if !is_generic_ffmpeg && !trimmed.is_empty() {
        return resolve_binary(trimmed, trimmed).unwrap_or_else(|| PathBuf::from(trimmed));
    }
    resolve_binary(settings_ffmpeg, "ffmpeg").unwrap_or_else(|| PathBuf::from(settings_ffmpeg))
}

#[cfg(target_os = "macos")]
fn mac_governor_limit(topo: &CpuTopology, constraint: &CpuConstraint) -> Option<usize> {
    match constraint {
        CpuConstraint::Unlimited => None,
        CpuConstraint::LimitCount { count, .. } => {
            let c = (*count).clamp(1, topo.total_logical.max(1));
            if c >= topo.total_logical {
                None
            } else {
                Some(c)
            }
        }
        CpuConstraint::CustomCores(cores) => {
            if cores.is_empty() || cores.len() >= topo.allowed_cpus.len() {
                None
            } else {
                Some(cores.len())
            }
        }
    }
}

#[cfg(target_os = "macos")]
fn stop_mac_governor(engine: &Arc<Mutex<EngineShared>>) {
    let gov_opt = {
        let mut eng = engine.lock().unwrap();
        eng.mac_governor.take()
    };
    if let Some(gov) = gov_opt {
        gov.stop();
    }
}

fn decode_utf8_streaming(pending: &mut Vec<u8>, incoming: &[u8]) -> String {
    pending.extend_from_slice(incoming);
    match std::str::from_utf8(pending) {
        Ok(valid) => {
            let s = valid.to_string();
            pending.clear();
            s
        }
        Err(e) => {
            let valid_up_to = e.valid_up_to();
            let mut out = String::from_utf8_lossy(&pending[..valid_up_to]).into_owned();
            if let Some(err_len) = e.error_len() {
                out.push('\u{FFFD}');
                pending.drain(..valid_up_to + err_len);
                if !pending.is_empty() {
                    let rest = std::mem::take(pending);
                    out.push_str(&decode_utf8_streaming(pending, &rest));
                }
            } else {
                pending.drain(..valid_up_to);
            }
            out
        }
    }
}

fn truncate_utf8_tail(buf: &mut String, max_len: usize, keep_tail: usize) {
    if buf.len() > max_len {
        let mut drop_len = buf.len().saturating_sub(keep_tail);
        while drop_len < buf.len() && !buf.is_char_boundary(drop_len) {
            drop_len += 1;
        }
        buf.drain(..drop_len);
    }
}

fn validate_add_modal_text(raw: &str, eng: &EngineShared) -> (bool, String, String, String) {
    if raw.trim().is_empty() {
        return (
            false,
            "Paste FFmpeg command(s) above.".to_string(),
            String::new(),
            String::new(),
        );
    }
    match parse_commands(raw) {
        Ok(jobs) => {
            let count = jobs.len();
            let two_pass = jobs.iter().filter(|j| j.is_two_pass()).count();
            let status = if two_pass > 0 {
                format!(
                    "Valid · {count} {} ({two_pass} 2-pass)",
                    if count == 1 { "job" } else { "jobs" }
                )
            } else {
                format!(
                    "Valid · {count} {} ready",
                    if count == 1 { "job" } else { "jobs" }
                )
            };
            let warn = eng
                .find_duplicate_output(&jobs)
                .map(|t| format!("Note: Output '{t}' already appears in the active/pending queue."))
                .unwrap_or_default();
            (true, status, String::new(), warn)
        }
        Err(e) => (false, "Invalid command".to_string(), e, String::new()),
    }
}

fn update_add_modal_validation(ui: &RunnerWindow, ctrl_rc: &Rc<RefCell<RunnerController>>) {
    let st = ui.global::<RunnerState>();
    let raw = st.get_add_modal_text().to_string();
    let engine = ctrl_rc.borrow().engine.clone();
    let (valid, status, err, warn) = {
        let eng = engine.lock().unwrap();
        validate_add_modal_text(&raw, &eng)
    };
    st.set_add_modal_valid(valid);
    st.set_add_modal_status(status.into());
    st.set_add_modal_error(err.into());
    st.set_add_modal_warning(warn.into());
}

fn spawn_duration_probe_for_jobs(
    engine: Arc<Mutex<EngineShared>>,
    jobs: Vec<(u64, EncodeJob)>,
    ffprobe_exe: String,
    active_run_cancel: Option<(u64, Arc<AtomicBool>)>,
    ui_weak: slint::Weak<RunnerWindow>,
) {
    if jobs.is_empty() {
        return;
    }
    std::thread::spawn(move || {
        for (job_id, job) in jobs {
            let cancel_ref = active_run_cancel.as_ref().and_then(|(rid, flag)| {
                let eng = engine.lock().unwrap();
                (eng.is_running && eng.run_id == *rid).then_some(flag)
            });
            if cancel_ref.is_some_and(|f| f.load(Ordering::SeqCst)) {
                break;
            }
            if let Some(dur) = probe_job_duration(&job, &ffprobe_exe, cancel_ref.map(Arc::as_ref)) {
                let mut eng = engine.lock().unwrap();
                if let Some(target) = eng
                    .jobs
                    .iter_mut()
                    .find(|j| j.id == job_id && j.expected_duration_sec.is_none())
                {
                    target.expected_duration_sec = Some(dur);
                    eng.jobs_revision += 1;
                    drop(eng);
                    let ui_w = ui_weak.clone();
                    let _ = ui_w.upgrade_in_event_loop(|ui| {
                        ui.global::<RunnerState>().invoke_request_ui_sync();
                    });
                }
            }
        }
    });
}

fn append_commands_to_queue(
    ui: &RunnerWindow,
    ctrl_rc: &Rc<RefCell<RunnerController>>,
    raw: &str,
) -> Result<usize, String> {
    let parsed = parse_commands(raw)?;
    let count = parsed.len();
    let (engine, ffprobe_exe, cancel_flag) = {
        let c = ctrl_rc.borrow();
        (
            c.engine.clone(),
            c.settings.ffprobe_path.clone(),
            c.cancel_flag.clone(),
        )
    };
    let (added, active_run_cancel) = {
        let mut eng = engine.lock().unwrap();
        let added = eng.append_jobs(parsed);
        let msg = if eng.is_running {
            format!(
                "Added {count} {} to the active queue.",
                if count == 1 { "job" } else { "jobs" }
            )
        } else {
            format!(
                "Added {count} {} to the queue.",
                if count == 1 { "job" } else { "jobs" }
            )
        };
        eng.banner = Some((0, msg));
        let active_cancel = eng.is_running.then_some((eng.run_id, cancel_flag));
        (added, active_cancel)
    };
    spawn_duration_probe_for_jobs(engine, added, ffprobe_exe, active_run_cancel, ui.as_weak());
    sync_runner_ui(ui, ctrl_rc);
    Ok(count)
}

fn start_worker_thread(
    ui_weak: slint::Weak<RunnerWindow>,
    ctrl_rc: &Rc<RefCell<RunnerController>>,
) {
    let (
        engine,
        cancel_flag,
        skip_flag,
        ffmpeg_exe,
        ffprobe_exe,
        run_id,
        cpu_topo,
        cpu_constraint,
        user_paused,
    ) = {
        let ctrl = ctrl_rc.borrow();
        ctrl.cancel_flag.store(false, Ordering::SeqCst);
        ctrl.skip_flag.store(false, Ordering::SeqCst);
        ctrl.user_paused.store(false, Ordering::SeqCst);

        let ffmpeg_exe = ctrl.settings.ffmpeg_path.clone();
        let ffprobe_exe = ctrl.settings.ffprobe_path.clone();
        let policy_summary = {
            let guard = ctrl.cpu_constraint.lock().unwrap();
            format_cpu_summary(&ctrl.cpu_topo, &guard)
        };

        let run_id = {
            let mut eng = ctrl.engine.lock().unwrap();
            eng.run_id += 1;
            let rid = eng.run_id;
            eng.is_running = true;
            eng.is_paused = false;
            eng.started_at = Some(Instant::now());
            eng.pause_started_at = None;
            eng.paused_accumulated = Duration::ZERO;
            eng.current_job_idx = None;
            eng.current_pass_idx = 0;
            eng.current_snapshot = ProgressSnapshot::default();
            eng.banner = None;
            eng.overall_badge = (1, "Preparing...".to_string());
            let has_pending = eng.jobs.iter().any(|j| j.status == JobStatus::Pending);
            let has_finished = eng.jobs.iter().any(|j| j.status != JobStatus::Pending);
            let resuming_partial = eng.queue_customized && has_pending && has_finished;
            if !resuming_partial {
                for j in &mut eng.jobs {
                    j.status = JobStatus::Pending;
                    j.progress = 0.0;
                    j.note.clear();
                }
            }
            eng.run_baseline_progress = eng.total_progress_fraction();
            eng.jobs_revision += 1;
            let pending_len = eng
                .jobs
                .iter()
                .filter(|j| j.status == JobStatus::Pending)
                .count();
            if resuming_partial {
                eng.console.push_line(format!(
                    "=== FFsake Runner resumed queue ({pending_len} pending job(s)) ==="
                ));
            } else {
                eng.console.push_line(format!(
                    "=== FFsake Runner started {pending_len} job(s) ==="
                ));
            }
            eng.console
                .push_line(format!("[CPU] Policy: {policy_summary}"));
            eng.console_revision += 1;
            rid
        };
        (
            ctrl.engine.clone(),
            ctrl.cancel_flag.clone(),
            ctrl.skip_flag.clone(),
            ffmpeg_exe,
            ffprobe_exe,
            run_id,
            ctrl.cpu_topo.clone(),
            ctrl.cpu_constraint.clone(),
            ctrl.user_paused.clone(),
        )
    };

    // Start 100ms live poll timer for smooth UI updates while worker is active.
    // Only stop the timer when the rendered snapshot itself observed `!is_running`,
    // preventing a TOCTOU race where the worker finishes between sync and check.
    {
        let ui_w = ui_weak.clone();
        let ctrl_w = Rc::downgrade(ctrl_rc);
        ctrl_rc.borrow().poll_timer.start(
            TimerMode::Repeated,
            Duration::from_millis(100),
            move || {
                if let (Some(u), Some(cr)) = (ui_w.upgrade(), ctrl_w.upgrade()) {
                    let rendered_running = sync_runner_ui(&u, &cr);
                    if !rendered_running {
                        cr.borrow().poll_timer.stop();
                    }
                }
            },
        );
    }

    std::thread::spawn(move || {
        let wake_ui = || {
            let ui_w = ui_weak.clone();
            let _ = ui_w.upgrade_in_event_loop(|ui| {
                ui.global::<RunnerState>().invoke_request_ui_sync();
            });
        };

        let initial_jobs_to_probe: Vec<(u64, EncodeJob)> = {
            let eng = engine.lock().unwrap();
            eng.jobs
                .iter()
                .filter(|j| j.status == JobStatus::Pending && j.expected_duration_sec.is_none())
                .map(|j| (j.id, j.clone()))
                .collect()
        };

        // Probe pending input durations upfront (matching by stable job ID so live reorder/remove stays safe).
        for (probe_id, job) in &initial_jobs_to_probe {
            if cancel_flag.load(Ordering::SeqCst) {
                break;
            }
            if let Some(dur) = probe_job_duration(job, &ffprobe_exe, Some(&cancel_flag)) {
                let mut eng = engine.lock().unwrap();
                if eng.run_id == run_id {
                    if let Some(target) = eng.jobs.iter_mut().find(|j| j.id == *probe_id) {
                        target.expected_duration_sec = Some(dur);
                        eng.jobs_revision += 1;
                    }
                }
            }
        }

        // Dynamic queue loop: picks the first Pending job under the lock on each iteration so
        // jobs appended, reordered, or removed while encoding are handled seamlessly.
        let mut finalized_atomically = false;
        loop {
            if cancel_flag.load(Ordering::SeqCst) {
                break;
            }
            skip_flag.store(false, Ordering::SeqCst);

            let next_job = {
                let mut eng = engine.lock().unwrap();
                let Some(idx) = eng.jobs.iter().position(|j| j.status == JobStatus::Pending) else {
                    // Atomically finalize while holding the lock so a concurrent `+ Add...`
                    // cannot land between "queue empty" and `is_running = false`.
                    eng.is_running = false;
                    eng.is_paused = false;
                    eng.active_pid = None;
                    eng.current_job_idx = None;
                    eng.jobs_revision += 1;
                    if let Some(ps) = eng.pause_started_at.take() {
                        eng.paused_accumulated += ps.elapsed();
                    }
                    let done_cnt = eng
                        .jobs
                        .iter()
                        .filter(|j| j.status == JobStatus::Completed)
                        .count();
                    let skip_cnt = eng
                        .jobs
                        .iter()
                        .filter(|j| j.status == JobStatus::Skipped)
                        .count();
                    let fail_cnt = eng
                        .jobs
                        .iter()
                        .filter(|j| j.status == JobStatus::Failed)
                        .count();
                    if fail_cnt > 0 {
                        eng.overall_badge = (4, format!("Finished ({fail_cnt} failed)"));
                        eng.banner = Some((
                            2,
                            format!(
                                "Completed with {fail_cnt} failure(s): {done_cnt} done, {skip_cnt} skipped."
                            ),
                        ));
                        eng.console.push_line(format!(
                            "=== Finished: {done_cnt} done, {skip_cnt} skipped, {fail_cnt} failed ==="
                        ));
                    } else {
                        eng.overall_badge = (3, "Done".to_string());
                        eng.banner = Some((
                            0,
                            format!(
                                "Queue finished cleanly ({done_cnt} done{}).",
                                if skip_cnt > 0 {
                                    format!(", {skip_cnt} skipped")
                                } else {
                                    String::new()
                                }
                            ),
                        ));
                        eng.console.push_line(format!(
                            "=== Finished cleanly ({done_cnt} done, {skip_cnt} skipped) ==="
                        ));
                    }
                    eng.console_revision += 1;
                    finalized_atomically = true;
                    break;
                };

                let total_jobs = eng.jobs.len();
                eng.current_job_idx = Some(idx);
                eng.current_pass_idx = 0;
                eng.current_snapshot = ProgressSnapshot::default();
                eng.overall_badge = (1, format!("Running · {}/{total_jobs}", idx + 1));
                let job_id = eng.jobs[idx].id;
                if let Some(j) = eng.jobs.get_mut(idx) {
                    j.status = JobStatus::Running;
                    j.progress = 0.0;
                    if !j.output_path.is_empty()
                        && !j.passes.last().is_some_and(|p| p.is_null_output)
                    {
                        eng.last_output_path = Some(j.output_path.clone());
                    }
                }
                eng.jobs_revision += 1;
                let snap = eng.jobs[idx].clone();
                eng.console.push_line(format!(
                    "\n--- [Job {}/{total_jobs}] {} ---",
                    idx + 1,
                    snap.title
                ));
                eng.console_revision += 1;
                (idx, job_id, total_jobs, snap)
            };
            let (idx, job_id, total_jobs, job_snapshot) = next_job;
            wake_ui();

            let pass_count = job_snapshot.passes.len();
            let final_pass = job_snapshot.passes.last();

            // Respect `-n` (do not overwrite) before spending time running Pass 1 of a 2-pass job
            if final_pass.is_some_and(|p| {
                p.overwrite == OverwriteHint::No
                    && !p.is_null_output
                    && !p.output_path.is_empty()
                    && Path::new(&p.output_path).exists()
            }) {
                let mut eng = engine.lock().unwrap();
                let mut skipped_msg = None;
                if let Some(j) = eng.jobs.get_mut(idx).filter(|j| j.id == job_id) {
                    j.status = JobStatus::Skipped;
                    j.progress = 1.0;
                    j.note = "Output exists (-n)".to_string();
                    skipped_msg = Some(format!(
                        "--- Skipped (-n, output already exists): {} ---",
                        j.output_path
                    ));
                }
                eng.jobs_revision += 1;
                if let Some(msg) = skipped_msg {
                    eng.console.push_line(msg);
                    eng.console_revision += 1;
                }
                drop(eng);
                wake_ui();
                continue;
            }

            // Isolate 2-pass relative `-passlogfile` writes into a dedicated temp dir when all I/O paths are absolute
            let job_temp_workdir: Option<PathBuf> = if job_snapshot
                .passes
                .iter()
                .all(|p| p.has_only_absolute_paths())
                && job_snapshot
                    .passes
                    .iter()
                    .any(|p| p.has_relative_passlogfile())
            {
                let stamp = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_nanos();
                let dir = std::env::temp_dir()
                    .join(format!("ffsake_2pass_{}_{idx}_{stamp}", std::process::id()));
                if std::fs::create_dir_all(&dir).is_ok() {
                    Some(dir)
                } else {
                    None
                }
            } else {
                None
            };

            let mut job_failed_msg: Option<String> = None;

            for (p_idx, pass) in job_snapshot.passes.iter().enumerate() {
                if cancel_flag.load(Ordering::SeqCst) || skip_flag.load(Ordering::SeqCst) {
                    break;
                }

                let (exec_args, injected_progress) = build_execution_args(&pass.args);
                {
                    let mut eng = engine.lock().unwrap();
                    eng.current_pass_idx = p_idx;
                    eng.current_snapshot = ProgressSnapshot::default();
                    if pass_count > 1 {
                        eng.jobs_revision += 1;
                        eng.console.push_line(format!(
                            "[Pass {}/{}] Starting...",
                            p_idx + 1,
                            pass_count
                        ));
                        eng.console_revision += 1;
                    }
                }

                let exe_path = resolve_pass_executable(&pass.executable, &ffmpeg_exe);
                let pass_constraint = cpu_constraint.lock().unwrap().clone();
                let mut child = match spawn_ffmpeg_constrained(
                    &exe_path,
                    &exec_args,
                    job_temp_workdir.as_deref(),
                    &cpu_topo,
                    &pass_constraint,
                ) {
                    Ok(c) => c,
                    Err(e) => {
                        job_failed_msg = Some(format!("Failed to launch ffmpeg: {e}"));
                        let mut eng = engine.lock().unwrap();
                        eng.console
                            .push_line(format!("ERROR: Failed to launch ffmpeg: {e}"));
                        eng.console_revision += 1;
                        break;
                    }
                };

                {
                    let pid = child.id();
                    #[cfg(target_os = "macos")]
                    let gov = MacCpuGovernor::start(
                        pid,
                        mac_governor_limit(&cpu_topo, &pass_constraint),
                        user_paused.clone(),
                    );
                    let expected_cores = resolve_target_cores(&cpu_topo, &pass_constraint);
                    let verified_note = if let Some(ref cores) = expected_cores {
                        if let Some(actual) = query_process_affinity_cpus(pid) {
                            if actual != *cores {
                                match apply_live_cpu_constraint(pid, &cpu_topo, &pass_constraint) {
                                    Ok(s) => format!(
                                        "[CPU] Job {}/{} (PID {pid}): {s}",
                                        idx + 1,
                                        total_jobs
                                    ),
                                    Err(e) => format!(
                                        "[CPU] Job {}/{} (PID {pid}) warning: {e}",
                                        idx + 1,
                                        total_jobs
                                    ),
                                }
                            } else {
                                format!(
                                    "[CPU] Job {}/{} (PID {pid}): pinned to CPUs {}",
                                    idx + 1,
                                    total_jobs,
                                    format_core_list_compact(&actual)
                                )
                            }
                        } else {
                            format!(
                                "[CPU] Job {}/{} (PID {pid}): {}",
                                idx + 1,
                                total_jobs,
                                format_cpu_summary(&cpu_topo, &pass_constraint)
                            )
                        }
                    } else {
                        String::new()
                    };
                    let mut eng = engine.lock().unwrap();
                    eng.active_pid = Some(pid);
                    #[cfg(target_os = "macos")]
                    {
                        eng.mac_governor = Some(gov);
                    }
                    if !verified_note.is_empty() {
                        eng.console.push_line(verified_note);
                        eng.console_revision += 1;
                    }
                }

                let stdout = child.stdout.take();
                let stderr = child.stderr.take();

                let eng_out = engine.clone();
                let stdout_handle = stdout.map(|mut out_pipe| {
                    std::thread::spawn(move || {
                        let mut buf = [0u8; 4096];
                        let mut pending = Vec::new();
                        let mut line_acc = String::new();
                        loop {
                            match out_pipe.read(&mut buf) {
                                Ok(0) | Err(_) => break,
                                Ok(n) => {
                                    let text = decode_utf8_streaming(&mut pending, &buf[..n]);
                                    if injected_progress {
                                        line_acc.push_str(&text);
                                        while let Some(pos) = line_acc.find('\n') {
                                            let line =
                                                line_acc[..pos].trim_end_matches('\r').to_string();
                                            line_acc.drain(..=pos);
                                            let mut eng = eng_out.lock().unwrap();
                                            parse_progress_kv(&line, &mut eng.current_snapshot);
                                            if let Some(dur) = eng
                                                .jobs
                                                .get(idx)
                                                .filter(|j| j.id == job_id)
                                                .and_then(|j| j.expected_duration_sec)
                                            {
                                                if let Some(t) = eng.current_snapshot.out_time_sec {
                                                    let pass_frac =
                                                        (t / dur).clamp(0.0, 1.0) as f32;
                                                    let overall_frac = (p_idx as f32 + pass_frac)
                                                        / pass_count as f32;
                                                    if let Some(j) = eng
                                                        .jobs
                                                        .get_mut(idx)
                                                        .filter(|j| j.id == job_id)
                                                    {
                                                        let prev_pct =
                                                            (j.progress * 100.0).floor() as i32;
                                                        let new_pct =
                                                            (overall_frac * 100.0).floor() as i32;
                                                        j.progress = overall_frac;
                                                        if new_pct != prev_pct {
                                                            eng.jobs_revision += 1;
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    } else {
                                        let mut eng = eng_out.lock().unwrap();
                                        eng.console.push_chunk(&text);
                                        eng.console_revision += 1;
                                    }
                                }
                            }
                        }
                    })
                });

                let eng_err = engine.clone();
                let stderr_handle = stderr.map(|mut err_pipe| {
                    std::thread::spawn(move || {
                        let mut buf = [0u8; 4096];
                        let mut pending = Vec::new();
                        let mut status_acc = String::new();
                        loop {
                            match err_pipe.read(&mut buf) {
                                Ok(0) | Err(_) => break,
                                Ok(n) => {
                                    let text = decode_utf8_streaming(&mut pending, &buf[..n]);
                                    let mut eng = eng_err.lock().unwrap();
                                    eng.console.push_chunk(&text);
                                    eng.console_revision += 1;

                                    if !injected_progress
                                        || eng.current_snapshot.out_time_sec.is_none()
                                    {
                                        status_acc.push_str(&text);
                                        if let Some(last_seg) =
                                            status_acc.rsplit(['\r', '\n']).next()
                                        {
                                            parse_stderr_stats(last_seg, &mut eng.current_snapshot);
                                            if let Some(dur) = eng
                                                .jobs
                                                .get(idx)
                                                .filter(|j| j.id == job_id)
                                                .and_then(|j| j.expected_duration_sec)
                                            {
                                                if let Some(t) = eng.current_snapshot.out_time_sec {
                                                    let pass_frac =
                                                        (t / dur).clamp(0.0, 1.0) as f32;
                                                    let overall_frac = (p_idx as f32 + pass_frac)
                                                        / pass_count as f32;
                                                    if let Some(j) = eng
                                                        .jobs
                                                        .get_mut(idx)
                                                        .filter(|j| j.id == job_id)
                                                    {
                                                        let prev_pct =
                                                            (j.progress * 100.0).floor() as i32;
                                                        let new_pct =
                                                            (overall_frac * 100.0).floor() as i32;
                                                        j.progress = overall_frac;
                                                        if new_pct != prev_pct {
                                                            eng.jobs_revision += 1;
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                        truncate_utf8_tail(&mut status_acc, 2048, 512);
                                    }
                                }
                            }
                        }
                    })
                });

                let exit_status = child.wait();
                #[cfg(target_os = "macos")]
                stop_mac_governor(&engine);
                {
                    let mut eng = engine.lock().unwrap();
                    eng.active_pid = None;
                }
                if let Some(h) = stdout_handle {
                    let _ = h.join();
                }
                if let Some(h) = stderr_handle {
                    let _ = h.join();
                }

                if cancel_flag.load(Ordering::SeqCst) || skip_flag.load(Ordering::SeqCst) {
                    break;
                }

                match exit_status {
                    Ok(st) if st.success() => {}
                    Ok(st) => {
                        let code = st
                            .code()
                            .map(|c| c.to_string())
                            .unwrap_or_else(|| "signal".to_string());
                        job_failed_msg = Some(format!("Exited with status {code}"));
                        break;
                    }
                    Err(e) => {
                        job_failed_msg = Some(format!("Wait error: {e}"));
                        break;
                    }
                }
            }

            if let Some(dir) = job_temp_workdir {
                let _ = std::fs::remove_dir_all(dir);
            }

            let cancelled = cancel_flag.load(Ordering::SeqCst);
            let skipped = skip_flag.load(Ordering::SeqCst);
            {
                let mut eng = engine.lock().unwrap();
                // Ensure paused state clears cleanly after Skip/Cancel/Job completion
                if let Some(ps) = eng.pause_started_at.take() {
                    eng.paused_accumulated += ps.elapsed();
                }
                eng.is_paused = false;
                user_paused.store(false, Ordering::SeqCst);

                let mut log_line_to_push: Option<String> = None;
                if let Some(j) = eng.jobs.get_mut(idx).filter(|j| j.id == job_id) {
                    if cancelled {
                        j.status = JobStatus::Cancelled;
                        j.note = "Cancelled".to_string();
                    } else if skipped {
                        j.status = JobStatus::Skipped;
                        j.progress = 1.0;
                        j.note = "Skipped by user".to_string();
                        log_line_to_push = Some(format!("Skipped job: {}", j.title));
                    } else if let Some(err) = job_failed_msg {
                        j.status = JobStatus::Failed;
                        j.note = err.clone();
                        log_line_to_push = Some(format!("Job FAILED ({}): {err}", j.title));
                    } else {
                        j.status = JobStatus::Completed;
                        j.progress = 1.0;
                    }
                }
                eng.jobs_revision += 1;
                if let Some(line) = log_line_to_push {
                    eng.console.push_line(line);
                    eng.console_revision += 1;
                }
            }
            wake_ui();

            if cancelled {
                break;
            }
        }

        // Finalize run state cleanly if cancelled/exited outside atomic queue-empty path
        if !finalized_atomically {
            let mut eng = engine.lock().unwrap();
            let was_cancelled = cancel_flag.load(Ordering::SeqCst);
            if was_cancelled {
                for j in &mut eng.jobs {
                    if j.status == JobStatus::Pending {
                        j.status = JobStatus::Cancelled;
                    }
                }
            }
            eng.is_running = false;
            eng.is_paused = false;
            eng.active_pid = None;
            eng.current_job_idx = None;
            eng.jobs_revision += 1;
            if let Some(ps) = eng.pause_started_at.take() {
                eng.paused_accumulated += ps.elapsed();
            }

            let done_cnt = eng
                .jobs
                .iter()
                .filter(|j| j.status == JobStatus::Completed)
                .count();
            let skip_cnt = eng
                .jobs
                .iter()
                .filter(|j| j.status == JobStatus::Skipped)
                .count();
            let fail_cnt = eng
                .jobs
                .iter()
                .filter(|j| j.status == JobStatus::Failed)
                .count();

            if was_cancelled {
                eng.overall_badge = (4, "Cancelled".to_string());
                eng.banner = Some((1, "Encode cancelled by user.".to_string()));
                eng.console.push_line("=== Encode queue cancelled ===");
            } else if fail_cnt > 0 {
                eng.overall_badge = (4, format!("Finished ({fail_cnt} failed)"));
                eng.banner = Some((
                    2,
                    format!(
                        "Completed with {fail_cnt} failure(s): {done_cnt} done, {skip_cnt} skipped."
                    ),
                ));
                eng.console.push_line(format!(
                    "=== Finished: {done_cnt} done, {skip_cnt} skipped, {fail_cnt} failed ==="
                ));
            } else {
                eng.overall_badge = (3, "Done".to_string());
                eng.banner = Some((
                    0,
                    format!(
                        "Queue finished cleanly ({done_cnt} done{}).",
                        if skip_cnt > 0 {
                            format!(", {skip_cnt} skipped")
                        } else {
                            String::new()
                        }
                    ),
                ));
                eng.console.push_line(format!(
                    "=== Finished cleanly ({done_cnt} done, {skip_cnt} skipped) ==="
                ));
            }
            eng.console_revision += 1;
        }

        wake_ui();
    });
}

fn dismiss_banner(ui: &RunnerWindow, ctrl_rc: &Rc<RefCell<RunnerController>>) {
    ctrl_rc.borrow().engine.lock().unwrap().banner = None;
    sync_runner_ui(ui, ctrl_rc);
}

fn load_commands_from_text(
    ui: &RunnerWindow,
    ctrl_rc: &Rc<RefCell<RunnerController>>,
    raw: String,
    banner_msg: Option<&str>,
) {
    let is_running = ctrl_rc.borrow().engine.lock().unwrap().is_running;
    if is_running {
        ctrl_rc.borrow_mut().pending_ipc_commands = Some(raw);
        let st = ui.global::<RunnerState>();
        st.set_pending_ipc_text(
            "New commands received from FFsake while encoding is active.".into(),
        );
        st.set_pending_ipc_visible(true);
        return;
    }

    let st = ui.global::<RunnerState>();
    st.set_commands_text(raw.into());
    st.set_pending_ipc_visible(false);
    ctrl_rc.borrow_mut().pending_ipc_commands = None;
    ctrl_rc.borrow().parse_command_box_into_queue(ui, true);
    if let Some(msg) = banner_msg {
        let engine = ctrl_rc.borrow().engine.clone();
        let mut eng = engine.lock().unwrap();
        if eng.banner.is_none() {
            eng.banner = Some((0, msg.to_string()));
        }
    }
    sync_runner_ui(ui, ctrl_rc);
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().collect();
    let smoke_test = args.iter().any(|a| a == "--smoke-test");

    let mut initial_commands: Option<String> = None;
    let mut initial_cmd_error: Option<String> = None;
    let mut i = 1usize;
    while i < args.len() {
        if args[i] == "--commands-file" && i + 1 < args.len() {
            let p = PathBuf::from(&args[i + 1]);
            match std::fs::read_to_string(&p) {
                Ok(content) => initial_commands = Some(content),
                Err(e) => {
                    initial_cmd_error = Some(format!(
                        "Could not read staged command file '{}': {e}",
                        p.display()
                    ));
                }
            }
            if p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("ffsake_handoff_"))
            {
                let _ = std::fs::remove_file(&p);
            }
            i += 2;
            continue;
        }
        if args[i] == "--commands" && i + 1 < args.len() {
            initial_commands = Some(args[i + 1].clone());
            i += 2;
            continue;
        }
        i += 1;
    }

    let persistence = PersistenceManager::new(None);
    let ipc_dir = persistence.config_dir.clone();

    let (_instance_server, ipc_rx) = if !smoke_test {
        match acquire_or_forward(&ipc_dir, "FFsakeRunner", initial_commands.clone()) {
            Ok(InstanceAcquireResult::Primary { server, receiver }) => {
                (Some(server), Some(receiver))
            }
            Ok(InstanceAcquireResult::ForwardedToExisting) => {
                // Commands & activate signal delivered to the running instance; exit immediately.
                return Ok(());
            }
            Err(e) => {
                eprintln!("FFsake Runner single-instance error: {e}");
                return Err(e.into());
            }
        }
    } else {
        (None, None)
    };

    let ui = RunnerWindow::new()?;
    let ctrl = Rc::new(RefCell::new(RunnerController::new(persistence)));

    {
        let c = ctrl.borrow();
        c.apply_theme_and_binaries(&ui);
        c.sync_cpu_ui(&ui);

        let w = c.settings.window_width.max(760) as f32;
        let h = c.settings.window_height.max(540) as f32;
        ui.window().set_size(slint::LogicalSize::new(w, h));
        if let (Some(wx), Some(wy)) = (c.settings.window_x, c.settings.window_y) {
            if wx > -16000 && wy > -16000 && wx < 32000 && wy < 32000 {
                ui.window()
                    .set_position(slint::PhysicalPosition::new(wx, wy));
            }
        }
    }

    if let Some(cmd_text) = initial_commands {
        load_commands_from_text(
            &ui,
            &ctrl,
            cmd_text,
            Some("Commands loaded. Review the queue and click Start Encode."),
        );
    } else {
        if let Some(err) = initial_cmd_error {
            let engine = ctrl.borrow().engine.clone();
            engine.lock().unwrap().banner = Some((2, err));
        }
        sync_runner_ui(&ui, &ctrl);
    }

    if smoke_test {
        let jobs = parse_commands("ffmpeg -y -i input.mp4 -c:v libx264 output.mp4")
            .expect("Smoke test failed to parse basic command");
        assert_eq!(jobs.len(), 1);
        return Ok(());
    }

    // Bridge Single-Instance IPC receiver to the Slint event loop immediately
    if let Some(rx) = ipc_rx {
        let ui_weak = ui.as_weak();
        let ipc_queue = Arc::new(Mutex::new(VecDeque::<IpcHandoffMessage>::new()));
        let ipc_queue_reader = ipc_queue.clone();

        // Check queued IPC messages whenever woken OR on a lightweight idle check fallback
        let ctrl_w = Rc::downgrade(&ctrl);
        let ui_w_dispatch = ui.as_weak();
        let dispatch_ipc = Rc::new(move || {
            let Some(u) = ui_w_dispatch.upgrade() else {
                return;
            };
            let Some(cr) = ctrl_w.upgrade() else { return };
            let msgs: Vec<IpcHandoffMessage> = {
                let mut q = ipc_queue_reader.lock().unwrap();
                q.drain(..).collect()
            };
            for m in msgs {
                if m.activate {
                    bring_window_to_front(u.window());
                }
                if let Some(cmd) = m.commands {
                    load_commands_from_text(
                        &u,
                        &cr,
                        cmd,
                        Some("Loaded new command(s) from FFsake. Click Start Encode when ready."),
                    );
                }
            }
        });

        ctrl.borrow()
            .ipc_timer
            .start(TimerMode::Repeated, Duration::from_millis(200), move || {
                dispatch_ipc();
            });

        std::thread::spawn(move || {
            while let Ok(msg) = rx.recv() {
                {
                    let mut q = ipc_queue.lock().unwrap();
                    q.push_back(msg);
                }
                let ui_w = ui_weak.clone();
                let _ = ui_w.upgrade_in_event_loop(|ui| {
                    bring_window_to_front(ui.window());
                });
            }
        });
    }

    // Window events (bounds safety, deferred maximize, geometry tracking)
    {
        let ui_weak = ui.as_weak();
        let ctrl_weak = Rc::downgrade(&ctrl);
        ui.window().on_winit_window_event(move |window, event| {
            if let (Some(ui), Some(ctrl_rc)) = (ui_weak.upgrade(), ctrl_weak.upgrade()) {
                match event {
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
                                        Some(Instant::now() + Duration::from_secs(2));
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
                                    .is_some_and(|d| Instant::now() >= d)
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
                                    if lw >= 760 && lh >= 540 {
                                        c.last_normal_width = lw;
                                        c.last_normal_height = lh;
                                    }
                                }
                                do_autosave = true;
                            }
                        }
                        if do_autosave {
                            let ui_w = ui.as_weak();
                            let cr = ctrl_rc.clone();
                            ctrl_rc.borrow_mut().schedule_autosave(ui_w, cr);
                        }
                    }
                    _ => {}
                }
            }
            EventResult::Propagate
        });
    }

    // Close handler: confirm if active encode is running, else persist geometry cleanly
    {
        let ui_weak = ui.as_weak();
        let ctrl_weak = Rc::downgrade(&ctrl);
        ui.window().on_close_requested(move || {
            let (Some(ui), Some(ctrl_rc)) = (ui_weak.upgrade(), ctrl_weak.upgrade()) else {
                return CloseRequestResponse::HideWindow;
            };
            let is_running = ctrl_rc.borrow().engine.lock().unwrap().is_running;
            let force = ctrl_rc.borrow().allow_close_now;
            if is_running && !force {
                ui.global::<RunnerState>().set_modal_kind(2);
                return CloseRequestResponse::KeepWindowShown;
            }
            let mut c = ctrl_rc.borrow_mut();
            c.autosave_timer.stop();
            c.poll_timer.stop();
            c.copy_timer.stop();
            c.ipc_timer.stop();
            let maximized = ui.window().is_maximized();
            let minimized = ui.window().is_minimized();
            c.window_maximized = maximized;
            if !maximized && !minimized {
                let sz = ui.window().size();
                let sf = ui.window().scale_factor().max(1.0);
                let lw = (sz.width as f32 / sf).round() as i32;
                let lh = (sz.height as f32 / sf).round() as i32;
                if lw >= 760 && lh >= 540 {
                    c.last_normal_width = lw;
                    c.last_normal_height = lh;
                }
                let pos = ui.window().position();
                if pos.x > -16000 && pos.y > -16000 && pos.x < 32000 && pos.y < 32000 {
                    c.last_normal_x = Some(pos.x);
                    c.last_normal_y = Some(pos.y);
                }
            }
            c.save_settings_synced();
            CloseRequestResponse::HideWindow
        });
    }

    // --- UI Callbacks ---
    let st = ui.global::<RunnerState>();

    {
        let ui_weak = ui.as_weak();
        let ctrl_rc = ctrl.clone();
        st.on_request_ui_sync(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let rendered_running = sync_runner_ui(&ui, &ctrl_rc);
            if !rendered_running {
                ctrl_rc.borrow().poll_timer.stop();
            }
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
            c.apply_theme_and_binaries(&ui);
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl_rc = ctrl.clone();
        st.on_open_settings(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let c = ctrl_rc.borrow();
            let st_g = ui.global::<RunnerState>();
            st_g.set_dlg_ffmpeg_path(c.settings.ffmpeg_path.clone().into());
            st_g.set_dlg_ffprobe_path(c.settings.ffprobe_path.clone().into());
            st_g.set_modal_kind(1);
        });
    }

    {
        let ui_weak = ui.as_weak();
        st.on_browse_ffmpeg(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            if let Some(p) = rfd::FileDialog::new().pick_file() {
                ui.global::<RunnerState>()
                    .set_dlg_ffmpeg_path(p.to_string_lossy().into_owned().into());
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        st.on_browse_ffprobe(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            if let Some(p) = rfd::FileDialog::new().pick_file() {
                ui.global::<RunnerState>()
                    .set_dlg_ffprobe_path(p.to_string_lossy().into_owned().into());
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl_rc = ctrl.clone();
        st.on_save_settings(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let st_g = ui.global::<RunnerState>();
            {
                let mut c = ctrl_rc.borrow_mut();
                let ff = st_g.get_dlg_ffmpeg_path().trim().to_string();
                let fp = st_g.get_dlg_ffprobe_path().trim().to_string();
                c.settings.ffmpeg_path = if ff.is_empty() {
                    "ffmpeg".to_string()
                } else {
                    ff
                };
                c.settings.ffprobe_path = if fp.is_empty() {
                    "ffprobe".to_string()
                } else {
                    fp
                };
                c.save_settings_synced();
                c.apply_theme_and_binaries(&ui);
            }
            st_g.set_modal_kind(0);
            sync_runner_ui(&ui, &ctrl_rc);
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl_rc = ctrl.clone();
        st.on_load_script(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            if let Some(p) = rfd::FileDialog::new()
                .add_filter("Command Scripts", &["ps1", "bat", "cmd", "sh", "txt"])
                .pick_file()
            {
                match std::fs::read_to_string(&p) {
                    Ok(content) => {
                        load_commands_from_text(
                            &ui,
                            &ctrl_rc,
                            content,
                            Some("Loaded script into command box."),
                        );
                    }
                    Err(e) => {
                        let engine = ctrl_rc.borrow().engine.clone();
                        engine.lock().unwrap().banner =
                            Some((2, format!("Failed to read script '{}': {e}", p.display())));
                        sync_runner_ui(&ui, &ctrl_rc);
                    }
                }
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl_rc = ctrl.clone();
        st.on_parse_queue(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            ctrl_rc.borrow().parse_command_box_into_queue(&ui, true);
            sync_runner_ui(&ui, &ctrl_rc);
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl_rc = ctrl.clone();
        st.on_commands_edited(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            ctrl_rc.borrow().parse_command_box_into_queue(&ui, false);
            sync_runner_ui(&ui, &ctrl_rc);
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl_rc = ctrl.clone();
        st.on_clear_commands(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            if ctrl_rc.borrow().engine.lock().unwrap().is_running {
                return;
            }
            ui.global::<RunnerState>().set_commands_text("".into());
            ctrl_rc.borrow().parse_command_box_into_queue(&ui, true);
            sync_runner_ui(&ui, &ctrl_rc);
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl_rc = ctrl.clone();
        st.on_start_encode(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            {
                let mut c = ctrl_rc.borrow_mut();
                if c.engine.lock().unwrap().is_running {
                    return;
                }
                if c.cpu_has_pending_changes {
                    c.reset_cpu_draft_to_committed();
                    c.sync_cpu_ui(&ui);
                }
                let keep_custom_queue = c.engine.lock().unwrap().queue_customized;
                if !keep_custom_queue {
                    c.parse_command_box_into_queue(&ui, true);
                }
                let job_empty = c.engine.lock().unwrap().jobs.is_empty();
                if job_empty {
                    drop(c);
                    sync_runner_ui(&ui, &ctrl_rc);
                    return;
                }
            }
            start_worker_thread(ui.as_weak(), &ctrl_rc);
            sync_runner_ui(&ui, &ctrl_rc);
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl_rc = ctrl.clone();
        st.on_pause_encode(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let (engine, user_paused) = {
                let c = ctrl_rc.borrow();
                (c.engine.clone(), c.user_paused.clone())
            };
            let pid_opt = {
                let eng = engine.lock().unwrap();
                if eng.is_running && !eng.is_paused {
                    eng.active_pid
                } else {
                    None
                }
            };
            if let Some(pid) = pid_opt {
                user_paused.store(true, Ordering::SeqCst);
                match os_proc::suspend_pid(pid) {
                    Ok(()) => {
                        let mut eng = engine.lock().unwrap();
                        eng.is_paused = true;
                        eng.pause_started_at = Some(Instant::now());
                        if let Some(jidx) = eng.current_job_idx {
                            if let Some(j) = eng.jobs.get_mut(jidx) {
                                j.status = JobStatus::Paused;
                            }
                        }
                        eng.jobs_revision += 1;
                        eng.overall_badge = (2, "Paused".to_string());
                        eng.console.push_line("--- FFmpeg paused ---");
                        eng.console_revision += 1;
                    }
                    Err(e) => {
                        user_paused.store(false, Ordering::SeqCst);
                        let mut eng = engine.lock().unwrap();
                        eng.banner = Some((2, format!("Pause failed: {e}")));
                    }
                }
            }
            sync_runner_ui(&ui, &ctrl_rc);
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl_rc = ctrl.clone();
        st.on_continue_encode(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let (engine, user_paused) = {
                let c = ctrl_rc.borrow();
                (c.engine.clone(), c.user_paused.clone())
            };
            let pid_opt = {
                let eng = engine.lock().unwrap();
                if eng.is_running && eng.is_paused {
                    eng.active_pid
                } else {
                    None
                }
            };
            if let Some(pid) = pid_opt {
                match os_proc::resume_pid(pid) {
                    Ok(()) => {
                        user_paused.store(false, Ordering::SeqCst);
                        let mut eng = engine.lock().unwrap();
                        eng.is_paused = false;
                        if let Some(ps) = eng.pause_started_at.take() {
                            eng.paused_accumulated += ps.elapsed();
                        }
                        let total = eng.jobs.len();
                        let cur = eng.current_job_idx.unwrap_or(0);
                        if let Some(j) = eng.jobs.get_mut(cur) {
                            j.status = JobStatus::Running;
                        }
                        eng.jobs_revision += 1;
                        eng.overall_badge = (1, format!("Running · {}/{}", cur + 1, total));
                        eng.console.push_line("--- FFmpeg resumed ---");
                        eng.console_revision += 1;
                    }
                    Err(e) => {
                        let mut eng = engine.lock().unwrap();
                        eng.banner = Some((2, format!("Continue failed: {e}")));
                    }
                }
            }
            sync_runner_ui(&ui, &ctrl_rc);
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl_rc = ctrl.clone();
        st.on_skip_file(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let (pid_opt, _engine) = {
                let c = ctrl_rc.borrow();
                c.skip_flag.store(true, Ordering::SeqCst);
                c.user_paused.store(false, Ordering::SeqCst);
                let pid = c.engine.lock().unwrap().active_pid;
                (pid, c.engine.clone())
            };
            #[cfg(target_os = "macos")]
            stop_mac_governor(&_engine);
            if let Some(pid) = pid_opt {
                os_proc::terminate_pid(pid);
            }
            sync_runner_ui(&ui, &ctrl_rc);
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl_rc = ctrl.clone();
        st.on_cancel_encode(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let (pid_opt, _engine) = {
                let c = ctrl_rc.borrow();
                c.cancel_flag.store(true, Ordering::SeqCst);
                c.user_paused.store(false, Ordering::SeqCst);
                let pid = c.engine.lock().unwrap().active_pid;
                (pid, c.engine.clone())
            };
            #[cfg(target_os = "macos")]
            stop_mac_governor(&_engine);
            if let Some(pid) = pid_opt {
                os_proc::terminate_pid(pid);
            }
            sync_runner_ui(&ui, &ctrl_rc);
        });
    }

    {
        let ctrl_rc = ctrl.clone();
        st.on_open_output_folder(move || {
            let out_opt = ctrl_rc
                .borrow()
                .engine
                .lock()
                .unwrap()
                .last_output_path
                .clone();
            if let Some(out) = out_opt {
                let path = Path::new(&out);
                let dir = if path.is_dir() {
                    path.to_path_buf()
                } else {
                    path.parent()
                        .filter(|p| !p.as_os_str().is_empty())
                        .unwrap_or(Path::new("."))
                        .to_path_buf()
                };
                if dir.exists() {
                    #[cfg(windows)]
                    {
                        let normalized = dir.to_string_lossy().replace('/', "\\");
                        let _ = Command::new("explorer").arg(normalized).spawn();
                    }
                    #[cfg(unix)]
                    {
                        let _ = Command::new("xdg-open").arg(&dir).spawn();
                    }
                }
            }
        });
    }

    {
        let ctrl_rc = ctrl.clone();
        st.on_auto_scroll_changed(move |checked| {
            let mut c = ctrl_rc.borrow_mut();
            c.settings.auto_scroll = checked;
            c.save_settings_synced();
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl_rc = ctrl.clone();
        st.on_clear_log(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            {
                let mut c = ctrl_rc.borrow_mut();
                {
                    let mut eng = c.engine.lock().unwrap();
                    eng.console.clear();
                    eng.console_revision += 1;
                }
                c.last_rendered_console_rev = u64::MAX;
            }
            sync_runner_ui(&ui, &ctrl_rc);
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl_rc = ctrl.clone();
        st.on_copy_log(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let st_g = ui.global::<RunnerState>();
            let text = st_g.get_console_text().to_string();
            if text.is_empty() {
                return;
            }
            match arboard::Clipboard::new().and_then(|mut cb| cb.set_text(text)) {
                Ok(()) => {
                    st_g.set_copy_log_text("Copied!".into());
                    let ui_w = ui.as_weak();
                    ctrl_rc.borrow().copy_timer.start(
                        TimerMode::SingleShot,
                        Duration::from_millis(1500),
                        move || {
                            if let Some(u) = ui_w.upgrade() {
                                u.global::<RunnerState>()
                                    .set_copy_log_text("Copy Log".into());
                            }
                        },
                    );
                }
                Err(e) => {
                    let engine = ctrl_rc.borrow().engine.clone();
                    engine.lock().unwrap().banner = Some((2, format!("Clipboard error: {e}")));
                    sync_runner_ui(&ui, &ctrl_rc);
                }
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl_rc = ctrl.clone();
        st.on_save_log(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let text = ui.global::<RunnerState>().get_console_text().to_string();
            if let Some(path) = rfd::FileDialog::new()
                .add_filter("Log File", &["log", "txt"])
                .set_file_name("ffsake_runner.log")
                .save_file()
            {
                if let Err(e) = std::fs::write(&path, text) {
                    let engine = ctrl_rc.borrow().engine.clone();
                    engine.lock().unwrap().banner =
                        Some((2, format!("Failed to save log '{}': {e}", path.display())));
                    sync_runner_ui(&ui, &ctrl_rc);
                }
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl_rc = ctrl.clone();
        st.on_apply_pending_ipc(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let pending = ctrl_rc.borrow_mut().pending_ipc_commands.take();
            if let Some(cmd) = pending {
                load_commands_from_text(
                    &ui,
                    &ctrl_rc,
                    cmd,
                    Some("Loaded staged command(s) from FFsake."),
                );
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl_rc = ctrl.clone();
        st.on_append_pending_ipc(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let pending = ctrl_rc.borrow_mut().pending_ipc_commands.take();
            if let Some(cmd) = pending {
                match append_commands_to_queue(&ui, &ctrl_rc, &cmd) {
                    Ok(_) => {
                        ui.global::<RunnerState>().set_pending_ipc_visible(false);
                    }
                    Err(e) => {
                        let engine = ctrl_rc.borrow().engine.clone();
                        engine.lock().unwrap().banner =
                            Some((2, format!("Could not append incoming commands: {e}")));
                        ui.global::<RunnerState>().set_pending_ipc_visible(false);
                        sync_runner_ui(&ui, &ctrl_rc);
                    }
                }
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl_rc = ctrl.clone();
        st.on_dismiss_pending_ipc(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            ctrl_rc.borrow_mut().pending_ipc_commands = None;
            ui.global::<RunnerState>().set_pending_ipc_visible(false);
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl_rc = ctrl.clone();
        st.on_dismiss_banner(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            dismiss_banner(&ui, &ctrl_rc);
        });
    }

    // --- Live Queue Manipulation & Add Commands Modal ---
    {
        let ui_weak = ui.as_weak();
        st.on_open_add_queue_modal(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let st_g = ui.global::<RunnerState>();
            st_g.set_add_modal_text("".into());
            st_g.set_add_modal_valid(false);
            st_g.set_add_modal_status("Paste FFmpeg command(s) above.".into());
            st_g.set_add_modal_error("".into());
            st_g.set_add_modal_warning("".into());
            st_g.set_modal_kind(4);
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl_rc = ctrl.clone();
        st.on_add_modal_text_edited(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            update_add_modal_validation(&ui, &ctrl_rc);
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl_rc = ctrl.clone();
        st.on_add_modal_load_script(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            if let Some(p) = rfd::FileDialog::new()
                .add_filter("Command Scripts", &["ps1", "bat", "cmd", "sh", "txt"])
                .pick_file()
            {
                let st_g = ui.global::<RunnerState>();
                match std::fs::read_to_string(&p) {
                    Ok(content) => {
                        st_g.set_add_modal_text(content.into());
                        update_add_modal_validation(&ui, &ctrl_rc);
                    }
                    Err(e) => {
                        st_g.set_add_modal_valid(false);
                        st_g.set_add_modal_status("Read failed".into());
                        st_g.set_add_modal_error(
                            format!("Failed to read script '{}': {e}", p.display()).into(),
                        );
                    }
                }
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl_rc = ctrl.clone();
        st.on_add_modal_clear(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            ui.global::<RunnerState>().set_add_modal_text("".into());
            update_add_modal_validation(&ui, &ctrl_rc);
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl_rc = ctrl.clone();
        st.on_confirm_add_queue_modal(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let st_g = ui.global::<RunnerState>();
            let raw = st_g.get_add_modal_text().to_string();
            match append_commands_to_queue(&ui, &ctrl_rc, &raw) {
                Ok(_) => {
                    st_g.set_add_modal_text("".into());
                    st_g.set_add_modal_valid(false);
                    st_g.set_add_modal_error("".into());
                    st_g.set_add_modal_warning("".into());
                    st_g.set_modal_kind(0);
                }
                Err(e) => {
                    st_g.set_add_modal_valid(false);
                    st_g.set_add_modal_status("Invalid command".into());
                    st_g.set_add_modal_error(e.into());
                }
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl_rc = ctrl.clone();
        st.on_move_queue_job(move |job_id, delta| {
            if job_id <= 0 {
                return;
            }
            let Some(ui) = ui_weak.upgrade() else { return };
            {
                let engine = ctrl_rc.borrow().engine.clone();
                let mut eng = engine.lock().unwrap();
                if let Err(msg) = eng.move_pending_job(job_id as u64, delta) {
                    eng.banner = Some((1, msg.to_string()));
                }
            }
            sync_runner_ui(&ui, &ctrl_rc);
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl_rc = ctrl.clone();
        st.on_remove_queue_job(move |job_id| {
            if job_id <= 0 {
                return;
            }
            let Some(ui) = ui_weak.upgrade() else { return };
            {
                let engine = ctrl_rc.borrow().engine.clone();
                let mut eng = engine.lock().unwrap();
                match eng.remove_pending_job(job_id as u64) {
                    Ok(title) => {
                        eng.banner = Some((0, format!("Removed pending job: {title}")));
                    }
                    Err(msg) => {
                        eng.banner = Some((1, msg.to_string()));
                    }
                }
            }
            sync_runner_ui(&ui, &ctrl_rc);
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl_rc = ctrl.clone();
        st.on_confirm_force_close(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let (pid_opt, engine) = {
                let mut c = ctrl_rc.borrow_mut();
                c.allow_close_now = true;
                c.cancel_flag.store(true, Ordering::SeqCst);
                c.user_paused.store(false, Ordering::SeqCst);
                c.autosave_timer.stop();
                c.poll_timer.stop();
                c.copy_timer.stop();
                c.ipc_timer.stop();
                let maximized = ui.window().is_maximized();
                let minimized = ui.window().is_minimized();
                c.window_maximized = maximized;
                if !maximized && !minimized {
                    let sz = ui.window().size();
                    let sf = ui.window().scale_factor().max(1.0);
                    let lw = (sz.width as f32 / sf).round() as i32;
                    let lh = (sz.height as f32 / sf).round() as i32;
                    if lw >= 760 && lh >= 540 {
                        c.last_normal_width = lw;
                        c.last_normal_height = lh;
                    }
                    let pos = ui.window().position();
                    if pos.x > -16000 && pos.y > -16000 && pos.x < 32000 && pos.y < 32000 {
                        c.last_normal_x = Some(pos.x);
                        c.last_normal_y = Some(pos.y);
                    }
                }
                c.save_settings_synced();
                let pid = c.engine.lock().unwrap().active_pid;
                (pid, c.engine.clone())
            };
            #[cfg(target_os = "macos")]
            stop_mac_governor(&engine);
            if let Some(pid) = pid_opt {
                os_proc::terminate_pid(pid);
            }
            for _ in 0..25 {
                if !engine.lock().unwrap().is_running {
                    break;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            ui.global::<RunnerState>().set_modal_kind(0);
            let _ = ui.hide();
        });
    }

    // --- CPU Cores / Threads Control Callbacks (requires explicit confirmation) ---
    {
        let ui_weak = ui.as_weak();
        let ctrl_rc = ctrl.clone();
        st.on_cpu_mode_changed(move |idx| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut open_modal = false;
            {
                let mut c = ctrl_rc.borrow_mut();
                let mode = match idx {
                    1 => "count",
                    2 if c.cpu_topo.supports_custom_mask => "custom",
                    _ => "all",
                };
                if mode == "custom" {
                    // Stage modal core picker WITHOUT altering committed settings until user clicks Apply.
                    let mut normalized = normalize_custom_cores(
                        &c.settings.cpu_custom_cores,
                        &c.cpu_topo.allowed_cpus,
                    );
                    if normalized.is_empty() {
                        let half = c
                            .cpu_topo
                            .physical_core_count
                            .min(c.cpu_topo.allowed_cpus.len())
                            .max(1);
                        normalized = c.cpu_topo.physical_first_order[..half].to_vec();
                        normalized.sort_unstable();
                    }
                    c.draft_custom_cores = normalized;
                    c.populate_cpu_modal_model(&ui);
                    open_modal = true;
                } else {
                    c.draft_cpu_limit_mode = mode.to_string();
                    c.recompute_cpu_pending();
                    c.sync_cpu_ui(&ui);
                }
            }
            if open_modal {
                ui.global::<RunnerState>().set_modal_kind(3);
            }
            sync_runner_ui(&ui, &ctrl_rc);
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl_rc = ctrl.clone();
        st.on_cpu_count_changed(move |val| {
            let Some(ui) = ui_weak.upgrade() else { return };
            {
                let mut c = ctrl_rc.borrow_mut();
                let max_c = c.cpu_topo.allowed_cpus.len().max(1) as i32;
                c.draft_cpu_thread_count = val.clamp(1, max_c);
                c.recompute_cpu_pending();
                c.sync_cpu_ui(&ui);
            }
            sync_runner_ui(&ui, &ctrl_rc);
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl_rc = ctrl.clone();
        st.on_cpu_prefer_physical_toggled(move |checked| {
            let Some(ui) = ui_weak.upgrade() else { return };
            {
                let mut c = ctrl_rc.borrow_mut();
                c.draft_cpu_prefer_physical = checked;
                c.recompute_cpu_pending();
                c.sync_cpu_ui(&ui);
            }
            sync_runner_ui(&ui, &ctrl_rc);
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl_rc = ctrl.clone();
        st.on_apply_cpu_changes(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            {
                let mut c = ctrl_rc.borrow_mut();
                let max_c = c.cpu_topo.allowed_cpus.len().max(1) as i32;
                let committed_mode = match c.draft_cpu_limit_mode.as_str() {
                    "count" => "count",
                    "custom" if c.cpu_topo.supports_custom_mask => "custom",
                    _ => "all",
                };
                c.settings.cpu_limit_mode = committed_mode.to_string();
                c.settings.cpu_thread_count = c.draft_cpu_thread_count.clamp(1, max_c);
                c.settings.cpu_prefer_physical = c.draft_cpu_prefer_physical;
                c.cpu_has_pending_changes = false;
                c.save_settings_synced();
                c.sync_cpu_ui(&ui);
                c.apply_cpu_change_to_active_process();
            }
            sync_runner_ui(&ui, &ctrl_rc);
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl_rc = ctrl.clone();
        st.on_revert_cpu_changes(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            {
                let mut c = ctrl_rc.borrow_mut();
                c.reset_cpu_draft_to_committed();
                c.sync_cpu_ui(&ui);
            }
            sync_runner_ui(&ui, &ctrl_rc);
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl_rc = ctrl.clone();
        st.on_open_cpu_modal(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            {
                let mut c = ctrl_rc.borrow_mut();
                if !c.cpu_topo.supports_custom_mask {
                    return;
                }
                let mut current =
                    normalize_custom_cores(&c.settings.cpu_custom_cores, &c.cpu_topo.allowed_cpus);
                if current.is_empty() {
                    current = c.cpu_topo.allowed_cpus.clone();
                }
                c.draft_custom_cores = current;
                c.populate_cpu_modal_model(&ui);
            }
            ui.global::<RunnerState>().set_modal_kind(3);
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl_rc = ctrl.clone();
        st.on_toggle_cpu_core(move |core_id| {
            if core_id < 0 {
                return;
            }
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut c = ctrl_rc.borrow_mut();
            let id = core_id as usize;
            if let Some(pos) = c.draft_custom_cores.iter().position(|&x| x == id) {
                if c.draft_custom_cores.len() > 1 {
                    c.draft_custom_cores.remove(pos);
                }
            } else if c.cpu_topo.allowed_cpus.contains(&id) {
                c.draft_custom_cores.push(id);
                c.draft_custom_cores.sort_unstable();
            }
            c.populate_cpu_modal_model(&ui);
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl_rc = ctrl.clone();
        st.on_apply_cpu_preset(move |preset| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut c = ctrl_rc.borrow_mut();
            let allowed = &c.cpu_topo.allowed_cpus;
            let picked: Vec<usize> = match preset.as_str() {
                "all" => allowed.clone(),
                "half" => {
                    let half = (allowed.len() / 2).max(1);
                    allowed[..half].to_vec()
                }
                "physical" => {
                    let phys_count = c
                        .cpu_topo
                        .physical_core_count
                        .min(c.cpu_topo.physical_first_order.len())
                        .max(1);
                    let mut v = c.cpu_topo.physical_first_order[..phys_count].to_vec();
                    v.sort_unstable();
                    v
                }
                "even" => allowed.iter().copied().filter(|id| id % 2 == 0).collect(),
                "odd" => {
                    let v: Vec<usize> = allowed.iter().copied().filter(|id| id % 2 == 1).collect();
                    if v.is_empty() {
                        allowed.iter().copied().take(1).collect()
                    } else {
                        v
                    }
                }
                "first" => allowed.iter().copied().take(1).collect(),
                _ => allowed.clone(),
            };
            let normalized = normalize_custom_cores(&picked, allowed);
            if !normalized.is_empty() {
                c.draft_custom_cores = normalized;
            }
            c.populate_cpu_modal_model(&ui);
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl_rc = ctrl.clone();
        st.on_save_cpu_modal(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            {
                let mut c = ctrl_rc.borrow_mut();
                let mut normalized =
                    normalize_custom_cores(&c.draft_custom_cores, &c.cpu_topo.allowed_cpus);
                if normalized.is_empty() {
                    normalized = c.cpu_topo.allowed_cpus.iter().copied().take(1).collect();
                }
                c.settings.cpu_limit_mode = "custom".to_string();
                c.settings.cpu_custom_cores = normalized;
                c.reset_cpu_draft_to_committed();
                c.save_settings_synced();
                c.sync_cpu_ui(&ui);
                c.apply_cpu_change_to_active_process();
            }
            ui.global::<RunnerState>().set_modal_kind(0);
            sync_runner_ui(&ui, &ctrl_rc);
        });
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl_rc = ctrl.clone();
        st.on_cancel_cpu_modal(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            {
                let mut c = ctrl_rc.borrow_mut();
                c.reset_cpu_draft_to_committed();
                c.sync_cpu_ui(&ui);
            }
            ui.global::<RunnerState>().set_modal_kind(0);
            sync_runner_ui(&ui, &ctrl_rc);
        });
    }

    ui.run()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use slint::platform::software_renderer::{
        MinimalSoftwareWindow, PremultipliedRgbaColor, RepaintBufferType,
    };
    use slint::platform::{set_platform, Platform, WindowAdapter};

    struct DummyPlatform {
        win: Rc<MinimalSoftwareWindow>,
    }
    impl Platform for DummyPlatform {
        fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, slint::PlatformError> {
            Ok(self.win.clone())
        }
    }

    #[test]
    fn test_queue_last_job_updates_visually_and_in_model() {
        let win = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
        win.set_size(slint::PhysicalSize::new(1120, 760));
        let _ = set_platform(Box::new(DummyPlatform { win: win.clone() }));

        let tmp_dir =
            std::env::temp_dir().join(format!("ffsake_runner_ui_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp_dir);

        let ui = RunnerWindow::new().unwrap();
        let persistence = PersistenceManager::new(Some(tmp_dir.clone()));
        let ctrl = Rc::new(RefCell::new(RunnerController::new(persistence)));

        let raw = "ffmpeg -y -i a.mp4 a_out.mp4\nffmpeg -y -i b.mp4 b_out.mp4\nffmpeg -y -i c.mp4 c_out.mp4";
        ui.global::<RunnerState>().set_commands_text(raw.into());
        ctrl.borrow().parse_command_box_into_queue(&ui, true);
        sync_runner_ui(&ui, &ctrl);

        let mut buf_pending = vec![PremultipliedRgbaColor::default(); 1120 * 760];
        win.draw_if_needed(|r| {
            r.render(&mut buf_pending, 1120);
        });

        let st = ui.global::<RunnerState>();
        assert_eq!(st.get_queue_jobs().row_count(), 3);
        assert_eq!(
            st.get_queue_jobs()
                .row_data(2)
                .unwrap()
                .status_text
                .as_str(),
            "Pending"
        );

        // Simulate exact worker lifecycle through job 0, job 1, job 2, and finalization
        {
            let engine = ctrl.borrow().engine.clone();
            let mut eng = engine.lock().unwrap();
            eng.is_running = true;
            eng.jobs_revision += 1;
            eng.current_job_idx = Some(0);
            eng.jobs[0].status = JobStatus::Running;
            eng.jobs_revision += 1;
        }
        sync_runner_ui(&ui, &ctrl);
        let mut tmp = vec![PremultipliedRgbaColor::default(); 1120 * 760];
        win.draw_if_needed(|r| {
            r.render(&mut tmp, 1120);
        });

        {
            let engine = ctrl.borrow().engine.clone();
            let mut eng = engine.lock().unwrap();
            eng.jobs[0].status = JobStatus::Completed;
            eng.jobs[0].progress = 1.0;
            eng.current_job_idx = Some(1);
            eng.jobs[1].status = JobStatus::Completed;
            eng.jobs[1].progress = 1.0;
            eng.current_job_idx = Some(2);
            eng.jobs[2].status = JobStatus::Running;
            eng.jobs_revision += 1;
        }
        sync_runner_ui(&ui, &ctrl);
        win.draw_if_needed(|r| {
            r.render(&mut tmp, 1120);
        });

        // Complete last job + finalize
        {
            let engine = ctrl.borrow().engine.clone();
            let mut eng = engine.lock().unwrap();
            eng.jobs[2].status = JobStatus::Completed;
            eng.jobs[2].progress = 1.0;
            eng.is_running = false;
            eng.current_job_idx = None;
            eng.overall_badge = (3, "Done".to_string());
            eng.jobs_revision += 1;
            eng.console
                .push_line("=== Finished cleanly (3 done, 0 skipped) ===");
            eng.console_revision += 1;
        }
        sync_runner_ui(&ui, &ctrl);

        for i in 0..3 {
            let row = st.get_queue_jobs().row_data(i).unwrap();
            assert_eq!(row.status_text.as_str(), "Done", "row {i} text");
            assert_eq!(row.status_code, 3, "row {i} code");
            assert_eq!(row.progress_text.as_str(), "100%", "row {i} pct");
            assert!(!row.is_current, "row {i} is_current");
        }

        let mut buf_done = vec![PremultipliedRgbaColor::default(); 1120 * 760];
        win.draw_if_needed(|r| {
            r.render(&mut buf_done, 1120);
        });

        // Check full queue area (y=120..400, x=550..1120) per row band AND compare single-row pixels
        let mut green_bands = Vec::new();
        for y in (120..400).step_by(10) {
            let mut row_g = 0;
            let mut row_diff = 0;
            for yy in y..(y + 10) {
                for x in 550..1120 {
                    let p1 = buf_pending[yy * 1120 + x];
                    let p2 = buf_done[yy * 1120 + x];
                    if (p1.red, p1.green, p1.blue) != (p2.red, p2.green, p2.blue) {
                        row_diff += 1;
                    }
                    if p2.green > p2.red.saturating_add(30) && p2.green > p2.blue.saturating_add(20)
                    {
                        row_g += 1;
                    }
                }
            }
            if row_g > 0 || row_diff > 0 {
                green_bands.push((y, row_g, row_diff));
            }
        }
        println!("FULL QUEUE AREA BANDS:");
        for (y, g, d) in &green_bands {
            println!("  y={y:3}..{:3}: green={g:4} diff={d:4}", y + 10);
        }
        assert!(green_bands.iter().any(|(_, g, _)| *g > 50));

        // Now check specifically row 2 (when rendered with banner visible vs hidden)
        let r2 = st.get_queue_jobs().row_data(2).unwrap();
        println!("ROW 2 MODEL: {r2:?}");
        // Find actual row y by checking border/background changes across x=600..1110
        let mut y_done_badges = 0;
        let mut in_badge = false;
        for y in 120..400 {
            let mut g = 0;
            for x in 900..1100 {
                let p = buf_done[y * 1120 + x];
                if p.green > p.red.saturating_add(30) && p.green > p.blue.saturating_add(20) {
                    g += 1;
                }
            }
            if g >= 10 && !in_badge {
                in_badge = true;
                y_done_badges += 1;
                println!("Badge #{y_done_badges} starts at y={y}");
            } else if g == 0 {
                in_badge = false;
            }
        }
        println!("Total distinct green badges in x=900..1100: {y_done_badges}");
        // Also test what happens with full ModelRc replacement
        let mut cloned = Vec::new();
        for i in 0..st.get_queue_jobs().row_count() {
            cloned.push(st.get_queue_jobs().row_data(i).unwrap());
        }
        st.set_queue_jobs(ModelRc::new(VecModel::from(cloned)));
        let mut buf_replaced = vec![PremultipliedRgbaColor::default(); 1120 * 760];
        win.draw_if_needed(|r| {
            r.render(&mut buf_replaced, 1120);
        });
        let mut r_badges = 0;
        let mut in_b = false;
        for y in 120..400 {
            let mut g = 0;
            for x in 900..1100 {
                let p = buf_replaced[y * 1120 + x];
                if p.green > p.red.saturating_add(30) && p.green > p.blue.saturating_add(20) {
                    g += 1;
                }
            }
            if g >= 10 && !in_b {
                in_b = true;
                r_badges += 1;
                println!("After replace Badge #{r_badges} starts at y={y}");
            } else if g == 0 {
                in_b = false;
            }
        }
        let mut diff_after_replace = 0;
        for y in 120..400 {
            for x in 550..1120 {
                let p1 = buf_done[y * 1120 + x];
                let p2 = buf_replaced[y * 1120 + x];
                if (p1.red, p1.green, p1.blue) != (p2.red, p2.green, p2.blue) {
                    diff_after_replace += 1;
                }
            }
        }
        println!("diff_after_replace={diff_after_replace}, r_badges={r_badges}");
        assert_eq!(
            y_done_badges, 3,
            "expected all 3 rows to render green Done badges"
        );
        assert_eq!(
            r_badges, 3,
            "expected 3 green badges after full ModelRc replace"
        );
        assert_eq!(
            diff_after_replace, 0,
            "in-place VecModel update must match full ModelRc replace pixel-for-pixel"
        );

        // Verify notification banner close button renders vertically centered at the right end
        // even when banner text is very long, and disappears cleanly on dismiss.
        {
            let engine = ctrl.borrow().engine.clone();
            engine.lock().unwrap().banner = Some((
                2,
                "Operation cancelled — a very long diagnostic message that must elide cleanly without pushing the close button off the right edge of the banner.".to_string(),
            ));
        }
        sync_runner_ui(&ui, &ctrl);
        assert!(st.get_banner_visible());
        let mut buf_banner_shown = vec![PremultipliedRgbaColor::default(); 1120 * 760];
        win.draw_if_needed(|r| {
            r.render(&mut buf_banner_shown, 1120);
        });

        dismiss_banner(&ui, &ctrl);
        assert!(ctrl.borrow().engine.lock().unwrap().banner.is_none());
        assert!(!st.get_banner_visible());
        // Subsequent sync ticks must keep banner dismissed.
        sync_runner_ui(&ui, &ctrl);
        assert!(!st.get_banner_visible());

        // New banner after dismissal appears normally.
        ctrl.borrow().engine.lock().unwrap().banner =
            Some((0, "Removed pending job: test.mp4".to_string()));
        sync_runner_ui(&ui, &ctrl);
        assert!(st.get_banner_visible());
        assert_eq!(
            st.get_banner_text().as_str(),
            "Removed pending job: test.mp4"
        );

        dismiss_banner(&ui, &ctrl);
        assert!(!st.get_banner_visible());
        let mut buf_banner_hidden = vec![PremultipliedRgbaColor::default(); 1120 * 760];
        win.draw_if_needed(|r| {
            r.render(&mut buf_banner_hidden, 1120);
        });

        let mut close_glyph_pixels = 0;
        let mut y_min = usize::MAX;
        let mut y_max = 0usize;
        for y in 66..98 {
            for x in 1078..1102 {
                let p1 = buf_banner_shown[y * 1120 + x];
                let p2 = buf_banner_hidden[y * 1120 + x];
                if p1.red > p2.red.saturating_add(40)
                    && p1.green > p2.green.saturating_add(40)
                    && p1.blue > p2.blue.saturating_add(40)
                {
                    close_glyph_pixels += 1;
                    y_min = y_min.min(y);
                    y_max = y_max.max(y);
                }
            }
        }
        assert!(
            close_glyph_pixels >= 4,
            "expected close glyph pixels in right end of banner, found {close_glyph_pixels}"
        );
        // Banner starts at y=66 (top bar 54 + body padding 12) and has height 32 (y=66..98, center y=82).
        let center_y = (y_min + y_max) as f32 / 2.0;
        assert!(
            (center_y - 82.0).abs() <= 2.5,
            "expected close glyph centered around y=82, got {center_y} (y_min={y_min}, y_max={y_max})"
        );

        let _ = std::fs::remove_dir_all(&tmp_dir);

        // Part 2: verify sync_runner_ui returns the snapshot's is_running flag so poll_timer
        // cannot stop prematurely when the worker finishes between sync and timer check.
        let tmp_dir2 =
            std::env::temp_dir().join(format!("ffsake_runner_sync_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp_dir2);
        let ui2 = RunnerWindow::new().unwrap();
        let ctrl2 = Rc::new(RefCell::new(RunnerController::new(
            PersistenceManager::new(Some(tmp_dir2.clone())),
        )));
        let raw2 = "ffmpeg -y -i a.mp4 a_out.mp4\nffmpeg -y -i b.mp4 b_out.mp4";
        ui2.global::<RunnerState>().set_commands_text(raw2.into());
        ctrl2.borrow().parse_command_box_into_queue(&ui2, true);

        {
            let engine = ctrl2.borrow().engine.clone();
            let mut eng = engine.lock().unwrap();
            eng.is_running = true;
            eng.current_job_idx = Some(0);
            eng.jobs[0].status = JobStatus::Completed;
            eng.jobs[0].progress = 1.0;
            eng.jobs[1].status = JobStatus::Pending;
            eng.jobs_revision += 1;
        }
        assert!(
            sync_runner_ui(&ui2, &ctrl2),
            "sync_runner_ui must return true when snapshot showed is_running=true"
        );
        assert_eq!(
            ui2.global::<RunnerState>()
                .get_queue_jobs()
                .row_data(1)
                .unwrap()
                .status_text
                .as_str(),
            "Pending"
        );

        // Worker finishes right after sync_runner_ui returned (before poll timer check).
        {
            let engine = ctrl2.borrow().engine.clone();
            let mut eng = engine.lock().unwrap();
            eng.jobs[1].status = JobStatus::Completed;
            eng.jobs[1].progress = 1.0;
            eng.is_running = false;
            eng.current_job_idx = None;
            eng.overall_badge = (3, "Done".to_string());
            eng.jobs_revision += 1;
        }

        // Because the previous snapshot returned true, poll_timer stays alive and runs one more sync.
        assert!(
            !sync_runner_ui(&ui2, &ctrl2),
            "final sync_runner_ui must return false once finalized state is rendered"
        );
        let last_row = ui2
            .global::<RunnerState>()
            .get_queue_jobs()
            .row_data(1)
            .unwrap();
        assert_eq!(last_row.status_text.as_str(), "Done");
        assert_eq!(last_row.status_code, 3);
        assert_eq!(last_row.progress_text.as_str(), "100%");
        assert!(!last_row.is_current);
        assert_eq!(
            ui2.global::<RunnerState>().get_status_badge_text().as_str(),
            "Done"
        );

        // Part 3: verify UI row flags (can_move_up / can_move_down / can_remove) during active run
        let ui3 = RunnerWindow::new().unwrap();
        let ctrl3 = Rc::new(RefCell::new(RunnerController::new(
            PersistenceManager::new(Some(tmp_dir2.clone())),
        )));
        let raw3 = "ffmpeg -y -i a.mp4 a_out.mp4\nffmpeg -y -i b.mp4 b_out.mp4";
        ui3.global::<RunnerState>().set_commands_text(raw3.into());
        ctrl3.borrow().parse_command_box_into_queue(&ui3, true);
        {
            let engine = ctrl3.borrow().engine.clone();
            let mut eng = engine.lock().unwrap();
            eng.is_running = true;
            eng.current_job_idx = Some(0);
            eng.jobs[0].status = JobStatus::Running;
            let extra =
                parse_commands("ffmpeg -y -i c.mp4 c_out.mp4\nffmpeg -y -i d.mp4 d_out.mp4")
                    .unwrap();
            eng.append_jobs(extra);
            assert_eq!(eng.overall_badge.1, "Running · 1/4");
        }
        sync_runner_ui(&ui3, &ctrl3);
        let m = ui3.global::<RunnerState>().get_queue_jobs();
        assert_eq!(m.row_count(), 4);
        let r0 = m.row_data(0).unwrap();
        let r1 = m.row_data(1).unwrap();
        let r2 = m.row_data(2).unwrap();
        let r3 = m.row_data(3).unwrap();
        assert!(!r0.can_remove && !r0.can_move_up && !r0.can_move_down);
        assert!(r1.can_remove && !r1.can_move_up && r1.can_move_down);
        assert!(r2.can_remove && r2.can_move_up && r2.can_move_down);
        assert!(r3.can_remove && r3.can_move_up && !r3.can_move_down);
        assert!(
            ui3.global::<RunnerState>()
                .get_queue_summary()
                .contains("3 pending"),
            "queue summary should show pending count"
        );

        // Part 4: deleting every job from a customized queue must NOT re-enable Start Encode
        // from stale commands_text.
        let ui4 = RunnerWindow::new().unwrap();
        let ctrl4 = Rc::new(RefCell::new(RunnerController::new(
            PersistenceManager::new(Some(tmp_dir2.clone())),
        )));
        ui4.global::<RunnerState>().set_ffmpeg_ok(true);
        ui4.global::<RunnerState>()
            .set_commands_text("ffmpeg -y -i a.mp4 a_out.mp4".into());
        ctrl4.borrow().parse_command_box_into_queue(&ui4, true);
        let sole_id = ctrl4.borrow().engine.lock().unwrap().jobs[0].id;
        ctrl4
            .borrow()
            .engine
            .lock()
            .unwrap()
            .remove_pending_job(sole_id)
            .unwrap();
        sync_runner_ui(&ui4, &ctrl4);
        assert!(
            !ui4.global::<RunnerState>().get_can_start(),
            "Start Encode must stay disabled when customized queue was emptied"
        );

        // Part 5: resumed partial queue computes ETA relative to run_baseline_progress
        {
            let engine = ctrl4.borrow().engine.clone();
            let mut eng = engine.lock().unwrap();
            let jobs = parse_commands("ffmpeg -y -i a.mp4 a_out.mp4\nffmpeg -y -i b.mp4 b_out.mp4")
                .unwrap();
            eng.replace_jobs(jobs);
            eng.jobs[0].status = JobStatus::Completed;
            eng.jobs[0].progress = 1.0;
            eng.jobs[1].status = JobStatus::Running;
            eng.jobs[1].progress = 0.5;
            eng.is_running = true;
            eng.queue_customized = true;
            eng.run_baseline_progress = 0.5;
            eng.started_at = Some(Instant::now() - Duration::from_secs(10));
            eng.current_job_idx = Some(1);
            eng.jobs_revision += 1;
        }
        sync_runner_ui(&ui4, &ctrl4);
        let metrics = ui4.global::<RunnerState>().get_total_metrics().to_string();
        assert!(
            metrics.contains("ETA 00:10")
                || metrics.contains("ETA 00:09")
                || metrics.contains("ETA 00:11"),
            "Expected ~10s remaining ETA on resumed run, got: {metrics}"
        );

        let _ = std::fs::remove_dir_all(&tmp_dir2);
    }

    #[test]
    fn test_dynamic_queue_append_reorder_remove_and_validation() {
        let mut eng = EngineShared::new();
        let initial =
            parse_commands("ffmpeg -y -i a.mp4 a_out.mp4\nffmpeg -y -i b.mp4 b_out.mp4").unwrap();
        eng.replace_jobs(initial);
        assert!(!eng.queue_customized);
        let id_a = eng.jobs[0].id;
        let id_b = eng.jobs[1].id;
        assert_ne!(id_a, id_b);

        // Simulate job 0 actively running
        eng.is_running = true;
        eng.current_job_idx = Some(0);
        eng.jobs[0].status = JobStatus::Running;
        eng.reindex_and_refresh_badge();
        assert_eq!(eng.overall_badge.1, "Running · 1/2");

        // Validate modal helper checks
        let (v_empty, _, _, _) = validate_add_modal_text("   ", &eng);
        assert!(!v_empty);
        let (v_bad, _, err_bad, _) = validate_add_modal_text("notffmpeg -i x.mp4 y.mp4", &eng);
        assert!(!v_bad && err_bad.contains("only executes ffmpeg"));
        let (v_dup, _, err_dup, warn_dup) =
            validate_add_modal_text("ffmpeg -y -i x.mp4 b_out.mp4", &eng);
        assert!(v_dup && err_dup.is_empty() && warn_dup.contains("b_out.mp4"));
        let (v_null, _, _, warn_null) =
            validate_add_modal_text("ffmpeg -y -i x.mp4 -f null NUL", &eng);
        assert!(v_null && warn_null.is_empty());

        // Append c and d while running
        let extra =
            parse_commands("ffmpeg -y -i c.mp4 c_out.mp4\nffmpeg -y -i d.mp4 d_out.mp4").unwrap();
        let added = eng.append_jobs(extra);
        assert_eq!(added.len(), 2);
        assert!(eng.queue_customized);
        assert_eq!(eng.overall_badge.1, "Running · 1/4");
        let id_c = eng.jobs[2].id;
        let id_d = eng.jobs[3].id;

        // Active job cannot be moved or removed; pending job cannot move past active job
        assert!(eng.move_pending_job(id_a, 1).is_err());
        assert!(eng.remove_pending_job(id_a).is_err());
        assert!(eng.move_pending_job(id_b, -1).is_err());

        // Move d up twice: [a, b, c, d] -> [a, b, d, c] -> [a, d, b, c]
        assert_eq!(eng.move_pending_job(id_d, -1), Ok(true));
        assert_eq!(eng.move_pending_job(id_d, -1), Ok(true));
        assert_eq!(
            eng.jobs.iter().map(|j| j.id).collect::<Vec<_>>(),
            vec![id_a, id_d, id_b, id_c]
        );
        // Active job stayed at index 0 untouched
        assert_eq!(eng.jobs[0].index, 0);
        assert_eq!(eng.jobs[0].status, JobStatus::Running);
        assert_eq!(eng.jobs[1].index, 1);
        assert_eq!(eng.jobs[2].index, 2);
        assert_eq!(eng.jobs[3].index, 3);

        // Moving d up again past active job a is rejected
        assert!(eng.move_pending_job(id_d, -1).is_err());
        // Moving last pending job c down is a harmless no-op
        assert_eq!(eng.move_pending_job(id_c, 1), Ok(false));

        // Remove pending job b
        let removed_title = eng.remove_pending_job(id_b).unwrap();
        assert_eq!(removed_title, "b_out.mp4");
        assert_eq!(
            eng.jobs.iter().map(|j| j.id).collect::<Vec<_>>(),
            vec![id_a, id_d, id_c]
        );
        assert_eq!(
            eng.jobs.iter().map(|j| j.index).collect::<Vec<_>>(),
            vec![0, 1, 2]
        );
        assert_eq!(eng.overall_badge.1, "Running · 1/3");
        // Removing already-removed job returns Err
        assert!(eng.remove_pending_job(id_b).is_err());
    }

    #[test]
    fn test_truncate_utf8_tail_multibyte_safe() {
        let mut s = "é".repeat(1200); // 2400 bytes, every char boundary is even
        truncate_utf8_tail(&mut s, 2048, 511); // odd keep_tail forces mid-codepoint drop_len
        assert!(s.len() <= 511);
        assert!(s.chars().all(|c| c == 'é'));
    }
}
