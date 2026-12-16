use std::path::Path;
use std::process::{Child, Command, Stdio};
#[cfg(target_os = "macos")]
use std::sync::atomic::AtomicBool;
#[cfg(target_os = "macos")]
use std::sync::Arc;

#[derive(Debug, Clone)]
pub struct CpuTopology {
    pub total_logical: usize,
    pub allowed_cpus: Vec<usize>,
    /// Logical CPU IDs ordered with one thread per physical core first, then remaining SMT siblings.
    pub physical_first_order: Vec<usize>,
    pub physical_core_count: usize,
    pub is_macos_quota_only: bool,
    pub supports_custom_mask: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CpuConstraint {
    Unlimited,
    LimitCount { count: usize, prefer_physical: bool },
    CustomCores(Vec<usize>),
}

impl CpuConstraint {
    pub fn from_settings(
        mode: &str,
        count: i32,
        prefer_physical: bool,
        custom_cores: &[usize],
        topo: &CpuTopology,
    ) -> Self {
        match mode {
            "count" => {
                let capped = (count.max(1) as usize).min(topo.allowed_cpus.len().max(1));
                if capped >= topo.allowed_cpus.len() {
                    Self::Unlimited
                } else {
                    Self::LimitCount {
                        count: capped,
                        prefer_physical,
                    }
                }
            }
            "custom" if topo.supports_custom_mask => {
                let valid = normalize_custom_cores(custom_cores, &topo.allowed_cpus);
                if valid.is_empty() || valid.len() >= topo.allowed_cpus.len() {
                    Self::Unlimited
                } else {
                    Self::CustomCores(valid)
                }
            }
            _ => Self::Unlimited,
        }
    }
}

pub fn normalize_custom_cores(raw: &[usize], allowed: &[usize]) -> Vec<usize> {
    let mut out: Vec<usize> = raw
        .iter()
        .copied()
        .filter(|id| allowed.contains(id))
        .collect();
    out.sort_unstable();
    out.dedup();
    out
}

/// Resolves the concrete sorted list of logical CPU indices to allow for Windows/Linux.
/// Returns `None` when unrestricted (`Unlimited`).
pub fn resolve_target_cores(topo: &CpuTopology, constraint: &CpuConstraint) -> Option<Vec<usize>> {
    let max_allowed = topo.allowed_cpus.len().max(1);
    match constraint {
        CpuConstraint::Unlimited => None,
        CpuConstraint::LimitCount {
            count,
            prefer_physical,
        } => {
            let n = (*count).clamp(1, max_allowed);
            if n >= max_allowed {
                return None;
            }
            let source = if *prefer_physical && topo.physical_first_order.len() == max_allowed {
                &topo.physical_first_order
            } else {
                &topo.allowed_cpus
            };
            let mut chosen: Vec<usize> = source.iter().copied().take(n).collect();
            chosen.sort_unstable();
            chosen.dedup();
            if chosen.is_empty() {
                None
            } else {
                Some(chosen)
            }
        }
        CpuConstraint::CustomCores(ids) => {
            let valid = normalize_custom_cores(ids, &topo.allowed_cpus);
            if valid.is_empty() || valid.len() >= max_allowed {
                None
            } else {
                Some(valid)
            }
        }
    }
}

pub fn format_core_list_compact(cores: &[usize]) -> String {
    if cores.is_empty() {
        return "none".to_string();
    }
    if cores.len() <= 8 {
        return cores
            .iter()
            .map(|c| c.to_string())
            .collect::<Vec<_>>()
            .join(",");
    }
    let head: String = cores[..6]
        .iter()
        .map(|c| c.to_string())
        .collect::<Vec<_>>()
        .join(",");
    format!("{head},... ({} total)", cores.len())
}

pub fn format_cpu_summary(topo: &CpuTopology, constraint: &CpuConstraint) -> String {
    match constraint {
        CpuConstraint::Unlimited => format!("All ({})", topo.total_logical),
        CpuConstraint::LimitCount { count, .. } => {
            let n = (*count).clamp(1, topo.allowed_cpus.len().max(1));
            if topo.is_macos_quota_only {
                format!("{n}/{} threads (OS quota)", topo.total_logical)
            } else if let Some(cores) = resolve_target_cores(topo, constraint) {
                format!(
                    "{n}/{} · CPUs {}",
                    topo.total_logical,
                    format_core_list_compact(&cores)
                )
            } else {
                format!("All ({})", topo.total_logical)
            }
        }
        CpuConstraint::CustomCores(ids) => {
            if let Some(cores) =
                resolve_target_cores(topo, &CpuConstraint::CustomCores(ids.clone()))
            {
                format!(
                    "{}/{} · CPUs {}",
                    cores.len(),
                    topo.total_logical,
                    format_core_list_compact(&cores)
                )
            } else {
                format!("All ({})", topo.total_logical)
            }
        }
    }
}

fn order_physical_first_from_groups(allowed: &[usize], groups: &[Vec<usize>]) -> Vec<usize> {
    let mut ordered = Vec::with_capacity(allowed.len());
    let mut seen = vec![false; allowed.iter().copied().max().unwrap_or(0) + 1];

    // Round-robin pass 0 takes the first sibling from each physical core, pass 1 takes second, etc.
    let max_depth = groups.iter().map(|g| g.len()).max().unwrap_or(0);
    for depth in 0..max_depth {
        for g in groups {
            if let Some(&cpu) = g.get(depth) {
                if allowed.contains(&cpu) && cpu < seen.len() && !seen[cpu] {
                    seen[cpu] = true;
                    ordered.push(cpu);
                }
            }
        }
    }
    for &cpu in allowed {
        if cpu < seen.len() && !seen[cpu] {
            seen[cpu] = true;
            ordered.push(cpu);
        }
    }
    ordered
}

#[cfg(windows)]
mod platform {
    use super::*;
    use std::ffi::c_void;
    use std::os::windows::io::AsRawHandle;
    use std::os::windows::process::CommandExt;

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    const CREATE_SUSPENDED: u32 = 0x0000_0004;
    const ALL_PROCESSOR_GROUPS: u16 = 0xFFFF;
    const PROCESS_SET_INFORMATION: u32 = 0x0200;
    const PROCESS_QUERY_INFORMATION: u32 = 0x0400;
    const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
    const RELATION_PROCESSOR_CORE: i32 = 0;

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct GroupAffinity {
        mask: usize,
        group: u16,
        reserved: [u16; 3],
    }

    #[repr(C)]
    struct SystemLogicalProcessorInfoExCore {
        relationship: i32,
        size: u32,
        flags: u8,
        efficiency_class: u8,
        reserved: [u8; 20],
        group_count: u16,
        group_mask: [GroupAffinity; 1],
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn GetActiveProcessorCount(group_number: u16) -> u32;
        fn GetCurrentProcess() -> *mut c_void;
        fn GetProcessAffinityMask(
            h_process: *mut c_void,
            lp_process_affinity_mask: *mut usize,
            lp_system_affinity_mask: *mut usize,
        ) -> i32;
        fn SetProcessAffinityMask(h_process: *mut c_void, dw_process_affinity_mask: usize) -> i32;
        fn OpenProcess(
            dw_desired_access: u32,
            b_inherit_handle: i32,
            dw_process_id: u32,
        ) -> *mut c_void;
        fn CloseHandle(h_object: *mut c_void) -> i32;
        fn GetLogicalProcessorInformationEx(
            relationship_type: i32,
            buffer: *mut u8,
            returned_length: *mut u32,
        ) -> i32;
    }

    #[link(name = "ntdll")]
    extern "system" {
        fn NtResumeProcess(process_handle: *mut c_void) -> i32;
    }

    fn current_group_masks() -> (usize, usize) {
        let mut proc_mask: usize = 0;
        let mut sys_mask: usize = 0;
        let ok =
            unsafe { GetProcessAffinityMask(GetCurrentProcess(), &mut proc_mask, &mut sys_mask) };
        if ok != 0 && sys_mask != 0 {
            (proc_mask, sys_mask)
        } else {
            let fallback = usize::MAX;
            (fallback, fallback)
        }
    }

    pub fn detect_topology() -> CpuTopology {
        let active = unsafe { GetActiveProcessorCount(ALL_PROCESSOR_GROUPS) } as usize;
        let fallback_n = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(1);
        let total = active.max(fallback_n).max(1);

        // SetProcessAffinityMask operates on Group-0 64-bit masks cleanly up to 64 CPUs per group.
        let (_, sys_mask) = current_group_masks();
        let bit_limit = (std::mem::size_of::<usize>() * 8).min(total);
        let mut allowed = Vec::with_capacity(bit_limit);
        for bit in 0..bit_limit {
            if (sys_mask & (1usize << bit)) != 0 {
                allowed.push(bit);
            }
        }
        if allowed.is_empty() {
            allowed = (0..bit_limit).collect();
        }

        let groups = query_physical_core_groups(&allowed);
        let physical_first_order = if groups.is_empty() {
            allowed.clone()
        } else {
            order_physical_first_from_groups(&allowed, &groups)
        };
        let physical_core_count = if groups.is_empty() {
            allowed.len().max(1)
        } else {
            groups.len().min(allowed.len()).max(1)
        };

        CpuTopology {
            total_logical: allowed.len().max(total),
            allowed_cpus: allowed,
            physical_first_order,
            physical_core_count,
            is_macos_quota_only: false,
            supports_custom_mask: true,
        }
    }

    fn query_physical_core_groups(allowed: &[usize]) -> Vec<Vec<usize>> {
        let mut needed: u32 = 0;
        unsafe {
            GetLogicalProcessorInformationEx(
                RELATION_PROCESSOR_CORE,
                std::ptr::null_mut(),
                &mut needed,
            );
        }
        if needed == 0 || needed > 4 * 1024 * 1024 {
            return Vec::new();
        }
        let mut buf = vec![0u8; needed as usize];
        let ok = unsafe {
            GetLogicalProcessorInformationEx(RELATION_PROCESSOR_CORE, buf.as_mut_ptr(), &mut needed)
        };
        if ok == 0 {
            return Vec::new();
        }

        let mut groups = Vec::new();
        let mut offset = 0usize;
        let len = (needed as usize).min(buf.len());
        let min_entry = std::mem::size_of::<SystemLogicalProcessorInfoExCore>();
        while offset + 8 <= len {
            let info = unsafe {
                std::ptr::read_unaligned(
                    buf.as_ptr().add(offset) as *const SystemLogicalProcessorInfoExCore
                )
            };
            let rel = info.relationship;
            let size = info.size as usize;
            if size < min_entry || offset + size > len {
                break;
            }
            if rel == RELATION_PROCESSOR_CORE && info.group_count >= 1 {
                let ga = info.group_mask[0];
                if ga.group == 0 && ga.mask != 0 {
                    let mut siblings = Vec::new();
                    for &cpu in allowed {
                        if cpu < std::mem::size_of::<usize>() * 8
                            && (ga.mask & (1usize << cpu)) != 0
                        {
                            siblings.push(cpu);
                        }
                    }
                    if !siblings.is_empty() {
                        groups.push(siblings);
                    }
                }
            }
            offset += size;
        }
        groups
    }

    fn mask_from_cores(cores: &[usize], sys_mask: usize) -> usize {
        let bits = std::mem::size_of::<usize>() * 8;
        let mut mask = 0usize;
        for &id in cores {
            if id < bits {
                mask |= 1usize << id;
            }
        }
        let clipped = mask & sys_mask;
        if clipped == 0 {
            sys_mask
        } else {
            clipped
        }
    }

    pub fn spawn_ffmpeg_constrained(
        exe_path: &Path,
        args: &[String],
        working_dir: Option<&Path>,
        topo: &CpuTopology,
        constraint: &CpuConstraint,
    ) -> std::io::Result<Child> {
        let target_cores = resolve_target_cores(topo, constraint);
        let mut cmd = Command::new(exe_path);
        cmd.args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if let Some(dir) = working_dir {
            cmd.current_dir(dir);
        }

        if let Some(cores) = target_cores {
            let (_, sys_mask) = current_group_masks();
            let desired_mask = mask_from_cores(&cores, sys_mask);
            // Launch suspended before CRT/codec thread-pool init so encoder pools obey the mask cleanly.
            cmd.creation_flags(CREATE_NO_WINDOW | CREATE_SUSPENDED);
            let mut child = cmd.spawn()?;
            let handle = child.as_raw_handle();
            let set_ok = unsafe { SetProcessAffinityMask(handle, desired_mask) };
            let nt_status = unsafe { NtResumeProcess(handle) };
            if nt_status != 0 {
                let _ = child.kill();
                return Err(std::io::Error::other(format!(
                    "Failed to resume suspended ffmpeg process (NTSTATUS 0x{nt_status:08X})"
                )));
            }
            if set_ok == 0
                || query_process_affinity_cpus(child.id()).as_deref() != Some(cores.as_slice())
            {
                let _ = apply_live_cpu_constraint(child.id(), topo, constraint);
            }
            Ok(child)
        } else {
            cmd.creation_flags(CREATE_NO_WINDOW);
            cmd.spawn()
        }
    }

    pub fn apply_live_cpu_constraint(
        pid: u32,
        topo: &CpuTopology,
        constraint: &CpuConstraint,
    ) -> Result<String, String> {
        let handle =
            unsafe { OpenProcess(PROCESS_SET_INFORMATION | PROCESS_QUERY_INFORMATION, 0, pid) };
        if handle.is_null() {
            return Err(format!(
                "OpenProcess({pid}) failed while updating CPU affinity."
            ));
        }
        let mut proc_mask = 0usize;
        let mut sys_mask = 0usize;
        let query_ok = unsafe { GetProcessAffinityMask(handle, &mut proc_mask, &mut sys_mask) };
        let desired_mask = if query_ok != 0 && sys_mask != 0 {
            if let Some(cores) = resolve_target_cores(topo, constraint) {
                mask_from_cores(&cores, sys_mask)
            } else {
                sys_mask
            }
        } else {
            let (_, fallback_sys) = current_group_masks();
            if let Some(cores) = resolve_target_cores(topo, constraint) {
                mask_from_cores(&cores, fallback_sys)
            } else {
                fallback_sys
            }
        };
        let ok = unsafe { SetProcessAffinityMask(handle, desired_mask) };
        unsafe { CloseHandle(handle) };
        if ok != 0 {
            Ok(format_cpu_summary(topo, constraint))
        } else {
            Err(format!(
                "SetProcessAffinityMask failed for PID {pid}: {}",
                std::io::Error::last_os_error()
            ))
        }
    }

    pub fn query_process_affinity_cpus(pid: u32) -> Option<Vec<usize>> {
        let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
        if handle.is_null() {
            return None;
        }
        let mut proc_mask = 0usize;
        let mut sys_mask = 0usize;
        let ok = unsafe { GetProcessAffinityMask(handle, &mut proc_mask, &mut sys_mask) };
        unsafe { CloseHandle(handle) };
        if ok == 0 {
            return None;
        }
        let mut out = Vec::new();
        for bit in 0..(std::mem::size_of::<usize>() * 8) {
            if (proc_mask & (1usize << bit)) != 0 {
                out.push(bit);
            }
        }
        Some(out)
    }
}

#[cfg(target_os = "linux")]
mod platform {
    use super::*;
    use std::os::unix::process::CommandExt;

    fn make_cpu_set(cores: &[usize]) -> libc::cpu_set_t {
        unsafe {
            let mut set: libc::cpu_set_t = std::mem::zeroed();
            libc::CPU_ZERO(&mut set);
            for &cpu in cores {
                if cpu < 1024 {
                    libc::CPU_SET(cpu, &mut set);
                }
            }
            set
        }
    }

    fn read_allowed_cpus_from_kernel(max_scan: usize) -> Vec<usize> {
        unsafe {
            let mut set: libc::cpu_set_t = std::mem::zeroed();
            if libc::sched_getaffinity(0, std::mem::size_of::<libc::cpu_set_t>(), &mut set) == 0 {
                let mut out = Vec::new();
                for cpu in 0..max_scan.min(1024) {
                    if libc::CPU_ISSET(cpu, &set) {
                        out.push(cpu);
                    }
                }
                if !out.is_empty() {
                    return out;
                }
            }
        }
        (0..max_scan.max(1)).collect()
    }

    fn read_linux_core_groups(allowed: &[usize]) -> Vec<Vec<usize>> {
        let mut groups: Vec<Vec<usize>> = Vec::new();
        let mut seen_list = Vec::<String>::new();
        for &cpu in allowed {
            let path = format!("/sys/devices/system/cpu/cpu{cpu}/topology/thread_siblings_list");
            if let Ok(raw) = std::fs::read_to_string(path) {
                let trimmed = raw.trim().to_string();
                if seen_list.contains(&trimmed) {
                    continue;
                }
                let mut siblings = Vec::new();
                for part in trimmed.split(',') {
                    let p = part.trim();
                    if let Some((a, b)) = p.split_once('-') {
                        if let (Ok(start), Ok(end)) = (a.parse::<usize>(), b.parse::<usize>()) {
                            for id in start..=end {
                                if allowed.contains(&id) {
                                    siblings.push(id);
                                }
                            }
                        }
                    } else if let Ok(id) = p.parse::<usize>() {
                        if allowed.contains(&id) {
                            siblings.push(id);
                        }
                    }
                }
                siblings.sort_unstable();
                siblings.dedup();
                if !siblings.is_empty() {
                    seen_list.push(trimmed);
                    groups.push(siblings);
                }
            }
        }
        groups
    }

    pub fn detect_topology() -> CpuTopology {
        let nconf = unsafe { libc::sysconf(libc::_SC_NPROCESSORS_ONLN) };
        let fallback = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(1);
        let scan_max = if nconf > 0 { nconf as usize } else { fallback }.max(fallback);
        let allowed = read_allowed_cpus_from_kernel(scan_max.max(256));
        let groups = read_linux_core_groups(&allowed);
        let physical_first_order = if groups.is_empty() {
            allowed.clone()
        } else {
            order_physical_first_from_groups(&allowed, &groups)
        };
        let physical_core_count = if groups.is_empty() {
            allowed.len().max(1)
        } else {
            groups.len().min(allowed.len()).max(1)
        };
        CpuTopology {
            total_logical: allowed.len().max(1),
            allowed_cpus: allowed,
            physical_first_order,
            physical_core_count,
            is_macos_quota_only: false,
            supports_custom_mask: true,
        }
    }

    pub fn spawn_ffmpeg_constrained(
        exe_path: &Path,
        args: &[String],
        working_dir: Option<&Path>,
        topo: &CpuTopology,
        constraint: &CpuConstraint,
    ) -> std::io::Result<Child> {
        let target_cores = resolve_target_cores(topo, constraint);
        let mut cmd = Command::new(exe_path);
        cmd.args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if let Some(dir) = working_dir {
            cmd.current_dir(dir);
        }

        if let Some(cores) = target_cores {
            let cpu_set = make_cpu_set(&cores);
            unsafe {
                cmd.pre_exec(move || {
                    let rc = libc::sched_setaffinity(
                        0,
                        std::mem::size_of::<libc::cpu_set_t>(),
                        &cpu_set,
                    );
                    if rc == 0 {
                        Ok(())
                    } else {
                        Err(std::io::Error::last_os_error())
                    }
                });
            }
        }

        cmd.spawn()
    }

    pub fn apply_live_cpu_constraint(
        pid: u32,
        topo: &CpuTopology,
        constraint: &CpuConstraint,
    ) -> Result<String, String> {
        let cores =
            resolve_target_cores(topo, constraint).unwrap_or_else(|| topo.allowed_cpus.clone());
        let cpu_set = make_cpu_set(&cores);
        let size = std::mem::size_of::<libc::cpu_set_t>();

        let mut tids = Vec::new();
        if let Ok(entries) = std::fs::read_dir(format!("/proc/{pid}/task")) {
            for entry in entries.flatten() {
                if let Some(tid) = entry
                    .file_name()
                    .to_str()
                    .and_then(|s| s.parse::<libc::pid_t>().ok())
                {
                    tids.push(tid);
                }
            }
        }
        if tids.is_empty() {
            tids.push(pid as libc::pid_t);
        }

        let mut any_ok = false;
        let mut last_err = None;
        for tid in tids {
            let rc = unsafe { libc::sched_setaffinity(tid, size, &cpu_set) };
            if rc == 0 {
                any_ok = true;
            } else {
                last_err = Some(std::io::Error::last_os_error());
            }
        }

        if any_ok {
            Ok(format_cpu_summary(topo, constraint))
        } else {
            Err(format!(
                "sched_setaffinity failed for PID {pid}: {}",
                last_err
                    .map(|e| e.to_string())
                    .unwrap_or_else(|| "unknown error".to_string())
            ))
        }
    }

    pub fn query_process_affinity_cpus(pid: u32) -> Option<Vec<usize>> {
        unsafe {
            let mut set: libc::cpu_set_t = std::mem::zeroed();
            if libc::sched_getaffinity(
                pid as libc::pid_t,
                std::mem::size_of::<libc::cpu_set_t>(),
                &mut set,
            ) == 0
            {
                let mut out = Vec::new();
                for cpu in 0..1024 {
                    if libc::CPU_ISSET(cpu, &set) {
                        out.push(cpu);
                    }
                }
                return Some(out);
            }
        }
        None
    }
}

#[cfg(target_os = "macos")]
mod platform {
    use super::*;
    use std::sync::atomic::AtomicU64;
    use std::sync::atomic::Ordering;
    use std::time::{Duration, Instant};

    #[repr(C)]
    struct MachTimebaseInfo {
        numer: u32,
        denom: u32,
    }

    extern "C" {
        fn mach_timebase_info(info: *mut MachTimebaseInfo) -> i32;
    }

    fn timebase_ratio() -> (u128, u128) {
        let mut info = MachTimebaseInfo { numer: 1, denom: 1 };
        let rc = unsafe { mach_timebase_info(&mut info) };
        if rc == 0 && info.denom > 0 && info.numer > 0 {
            (info.numer as u128, info.denom as u128)
        } else {
            (1, 1)
        }
    }

    fn read_task_cpu_ns(pid: u32, numer: u128, denom: u128) -> Option<u64> {
        unsafe {
            let mut ti: libc::proc_taskinfo = std::mem::zeroed();
            let sz = std::mem::size_of::<libc::proc_taskinfo>() as libc::c_int;
            let ret = libc::proc_pidinfo(
                pid as libc::c_int,
                libc::PROC_PIDTASKINFO,
                0,
                &mut ti as *mut _ as *mut libc::c_void,
                sz,
            );
            if ret != sz {
                return None;
            }
            let ticks = (ti.pti_total_user as u128).saturating_add(ti.pti_total_system as u128);
            Some(((ticks * numer) / denom).min(u64::MAX as u128) as u64)
        }
    }

    pub fn detect_topology() -> CpuTopology {
        let total = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(1)
            .max(1);
        let allowed: Vec<usize> = (0..total).collect();
        CpuTopology {
            total_logical: total,
            physical_first_order: allowed.clone(),
            physical_core_count: total,
            allowed_cpus: allowed,
            is_macos_quota_only: true,
            supports_custom_mask: false,
        }
    }

    pub fn spawn_ffmpeg_constrained(
        exe_path: &Path,
        args: &[String],
        working_dir: Option<&Path>,
        _topo: &CpuTopology,
        _constraint: &CpuConstraint,
    ) -> std::io::Result<Child> {
        // macOS XNU/Apple Silicon lacks per-core affinity bitmasks;
        // runtime CPU consumption is strictly enforced by MacCpuGovernor after spawn.
        let mut cmd = Command::new(exe_path);
        cmd.args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if let Some(dir) = working_dir {
            cmd.current_dir(dir);
        }
        cmd.spawn()
    }

    pub fn apply_live_cpu_constraint(
        _pid: u32,
        topo: &CpuTopology,
        constraint: &CpuConstraint,
    ) -> Result<String, String> {
        Ok(format_cpu_summary(topo, constraint))
    }

    pub fn query_process_affinity_cpus(_pid: u32) -> Option<Vec<usize>> {
        None
    }

    /// Strict nanosecond CPU-budget token-bucket governor for macOS using `proc_pidinfo` + `SIGSTOP`/`SIGCONT`.
    #[derive(Debug)]
    pub struct MacCpuGovernor {
        stop_flag: Arc<AtomicBool>,
        target_cores_bits: Arc<AtomicU64>, // 0.0 => unlimited
        handle: Option<std::thread::JoinHandle<()>>,
    }

    impl MacCpuGovernor {
        pub fn start(
            pid: u32,
            initial_max_cores: Option<usize>,
            user_paused: Arc<AtomicBool>,
        ) -> Self {
            let stop_flag = Arc::new(AtomicBool::new(false));
            let initial_val = initial_max_cores.map(|n| n as f64).unwrap_or(0.0);
            let target_cores_bits = Arc::new(AtomicU64::new(initial_val.to_bits()));

            let sf = stop_flag.clone();
            let tb = target_cores_bits.clone();
            let up = user_paused;

            let handle = std::thread::spawn(move || {
                let (numer, denom) = timebase_ratio();
                let mut prev_cpu_ns = read_task_cpu_ns(pid, numer, denom);
                let mut prev_wall = Instant::now();
                let mut debt_ns: f64 = 0.0;
                let mut governor_stopped = false;

                while !sf.load(Ordering::SeqCst) {
                    std::thread::sleep(Duration::from_millis(40));
                    if sf.load(Ordering::SeqCst) {
                        break;
                    }

                    let max_cores = f64::from_bits(tb.load(Ordering::Relaxed));
                    let is_user_paused = up.load(Ordering::SeqCst);

                    if max_cores <= 0.0 || is_user_paused {
                        if governor_stopped && !is_user_paused {
                            unsafe { libc::kill(pid as libc::pid_t, libc::SIGCONT) };
                            governor_stopped = false;
                        }
                        debt_ns = 0.0;
                        prev_wall = Instant::now();
                        prev_cpu_ns = read_task_cpu_ns(pid, numer, denom);
                        continue;
                    }

                    let now = Instant::now();
                    let wall_ns = now.duration_since(prev_wall).as_nanos() as f64;
                    prev_wall = now;

                    let cur_cpu_ns = match read_task_cpu_ns(pid, numer, denom) {
                        Some(v) => v,
                        None => break,
                    };
                    let delta_cpu = if let Some(prev) = prev_cpu_ns {
                        cur_cpu_ns.saturating_sub(prev) as f64
                    } else {
                        0.0
                    };
                    prev_cpu_ns = Some(cur_cpu_ns);

                    let allowed_ns = max_cores * wall_ns;
                    debt_ns =
                        (debt_ns + delta_cpu - allowed_ns).clamp(0.0, max_cores * 400_000_000.0);

                    if debt_ns > 5_000_000.0 {
                        if !governor_stopped && !up.load(Ordering::SeqCst) {
                            unsafe { libc::kill(pid as libc::pid_t, libc::SIGSTOP) };
                            governor_stopped = true;
                        }
                        let sleep_ms =
                            ((debt_ns / max_cores) / 1_000_000.0).clamp(15.0, 90.0) as u64;
                        let deadline = Instant::now() + Duration::from_millis(sleep_ms);
                        while Instant::now() < deadline {
                            if sf.load(Ordering::SeqCst) || up.load(Ordering::SeqCst) {
                                break;
                            }
                            std::thread::sleep(Duration::from_millis(10));
                        }
                        if governor_stopped
                            && !up.load(Ordering::SeqCst)
                            && !sf.load(Ordering::SeqCst)
                        {
                            unsafe { libc::kill(pid as libc::pid_t, libc::SIGCONT) };
                            governor_stopped = false;
                        }
                        // Account elapsed sleep toward debt recovery
                        let waited_ns = sleep_ms as f64 * 1_000_000.0;
                        debt_ns = (debt_ns - max_cores * waited_ns).max(0.0);
                        prev_wall = Instant::now();
                        prev_cpu_ns = read_task_cpu_ns(pid, numer, denom);
                    } else if governor_stopped && !up.load(Ordering::SeqCst) {
                        unsafe { libc::kill(pid as libc::pid_t, libc::SIGCONT) };
                        governor_stopped = false;
                    }
                }

                if governor_stopped && !up.load(Ordering::SeqCst) {
                    unsafe { libc::kill(pid as libc::pid_t, libc::SIGCONT) };
                }
            });

            Self {
                stop_flag,
                target_cores_bits,
                handle: Some(handle),
            }
        }

        pub fn update_target(&self, max_cores: Option<usize>) {
            let val = max_cores.map(|n| n as f64).unwrap_or(0.0);
            self.target_cores_bits
                .store(val.to_bits(), std::sync::atomic::Ordering::Relaxed);
        }

        pub fn stop(mut self) {
            self.stop_flag
                .store(true, std::sync::atomic::Ordering::SeqCst);
            if let Some(h) = self.handle.take() {
                let _ = h.join();
            }
        }
    }

    impl Drop for MacCpuGovernor {
        fn drop(&mut self) {
            self.stop_flag
                .store(true, std::sync::atomic::Ordering::SeqCst);
            if let Some(h) = self.handle.take() {
                let _ = h.join();
            }
        }
    }
}

pub fn detect_cpu_topology() -> CpuTopology {
    platform::detect_topology()
}

pub fn spawn_ffmpeg_constrained(
    exe_path: &Path,
    args: &[String],
    working_dir: Option<&Path>,
    topo: &CpuTopology,
    constraint: &CpuConstraint,
) -> std::io::Result<Child> {
    platform::spawn_ffmpeg_constrained(exe_path, args, working_dir, topo, constraint)
}

pub fn apply_live_cpu_constraint(
    pid: u32,
    topo: &CpuTopology,
    constraint: &CpuConstraint,
) -> Result<String, String> {
    platform::apply_live_cpu_constraint(pid, topo, constraint)
}

pub fn query_process_affinity_cpus(pid: u32) -> Option<Vec<usize>> {
    platform::query_process_affinity_cpus(pid)
}

#[cfg(target_os = "macos")]
pub use platform::MacCpuGovernor;
