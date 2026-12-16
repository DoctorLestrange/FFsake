use ffsake::cpu_affinity::{
    apply_live_cpu_constraint, detect_cpu_topology, format_cpu_summary, normalize_custom_cores,
    query_process_affinity_cpus, resolve_target_cores, spawn_ffmpeg_constrained, CpuConstraint,
    CpuTopology,
};
use ffsake::models::RunnerSettings;
use ffsake::persistence::PersistenceManager;

#[test]
fn test_cpu_topology_detection_sanity() {
    let topo = detect_cpu_topology();
    assert!(topo.total_logical >= 1);
    assert!(!topo.allowed_cpus.is_empty());
    assert_eq!(topo.physical_first_order.len(), topo.allowed_cpus.len());
    assert!(topo.physical_core_count >= 1);
    assert!(topo.physical_core_count <= topo.allowed_cpus.len());

    let mut a = topo.allowed_cpus.clone();
    let mut b = topo.physical_first_order.clone();
    a.sort_unstable();
    b.sort_unstable();
    assert_eq!(a, b);

    #[cfg(target_os = "macos")]
    {
        assert!(topo.is_macos_quota_only);
        assert!(!topo.supports_custom_mask);
    }
    #[cfg(not(target_os = "macos"))]
    {
        assert!(!topo.is_macos_quota_only);
        assert!(topo.supports_custom_mask);
    }
}

#[test]
fn test_constraint_resolution_and_normalization() {
    let synthetic_topo = CpuTopology {
        total_logical: 4,
        allowed_cpus: vec![0, 1, 2, 3],
        physical_first_order: vec![0, 2, 1, 3],
        physical_core_count: 2,
        is_macos_quota_only: false,
        supports_custom_mask: true,
    };

    assert_eq!(
        normalize_custom_cores(&[99, 2, 0, 2, 7, 1], &synthetic_topo.allowed_cpus),
        vec![0, 1, 2]
    );

    assert_eq!(
        resolve_target_cores(&synthetic_topo, &CpuConstraint::Unlimited),
        None
    );

    // Physical-first picks one sibling per physical core before SMT twins
    assert_eq!(
        resolve_target_cores(
            &synthetic_topo,
            &CpuConstraint::LimitCount {
                count: 2,
                prefer_physical: true
            }
        ),
        Some(vec![0, 2])
    );

    // Sequential picks lowest logical CPU IDs in order
    assert_eq!(
        resolve_target_cores(
            &synthetic_topo,
            &CpuConstraint::LimitCount {
                count: 2,
                prefer_physical: false
            }
        ),
        Some(vec![0, 1])
    );

    // Asking for >= total cores collapses cleanly to Unlimited (None)
    assert_eq!(
        resolve_target_cores(
            &synthetic_topo,
            &CpuConstraint::LimitCount {
                count: 4,
                prefer_physical: true
            }
        ),
        None
    );

    // Custom subset
    assert_eq!(
        resolve_target_cores(&synthetic_topo, &CpuConstraint::CustomCores(vec![3, 1, 3])),
        Some(vec![1, 3])
    );
    assert_eq!(
        resolve_target_cores(
            &synthetic_topo,
            &CpuConstraint::CustomCores(vec![0, 1, 2, 3])
        ),
        None
    );

    // Settings conversion
    let c1 = CpuConstraint::from_settings("count", 2, true, &[], &synthetic_topo);
    assert_eq!(
        c1,
        CpuConstraint::LimitCount {
            count: 2,
            prefer_physical: true
        }
    );
    let c2 = CpuConstraint::from_settings("count", 99, true, &[], &synthetic_topo);
    assert_eq!(c2, CpuConstraint::Unlimited);
    let c3 = CpuConstraint::from_settings("custom", 2, true, &[1, 3], &synthetic_topo);
    assert_eq!(c3, CpuConstraint::CustomCores(vec![1, 3]));
    let c4 = CpuConstraint::from_settings("unknown", 2, true, &[1], &synthetic_topo);
    assert_eq!(c4, CpuConstraint::Unlimited);

    let summary_all = format_cpu_summary(&synthetic_topo, &CpuConstraint::Unlimited);
    assert_eq!(summary_all, "All (4)");
    let summary_limit = format_cpu_summary(&synthetic_topo, &c1);
    assert_eq!(summary_limit, "2/4 · CPUs 0,2");
}

#[test]
fn test_runner_settings_cpu_persistence_roundtrip() {
    let dir = std::env::temp_dir().join(format!("ffsake_cpu_persist_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let pm = PersistenceManager::new(Some(dir.clone()));

    let settings = RunnerSettings {
        cpu_limit_mode: "count".to_string(),
        cpu_thread_count: 3,
        cpu_prefer_physical: false,
        cpu_custom_cores: vec![0, 2],
        ..Default::default()
    };
    pm.save_runner_settings(&settings).unwrap();

    let reloaded = pm.load_runner_settings();
    assert_eq!(reloaded.cpu_limit_mode, "count");
    assert_eq!(reloaded.cpu_thread_count, 3);
    assert!(!reloaded.cpu_prefer_physical);
    assert_eq!(reloaded.cpu_custom_cores, vec![0, 2]);

    let invalid = RunnerSettings {
        cpu_limit_mode: "bogus".to_string(),
        cpu_thread_count: 0,
        ..Default::default()
    }
    .normalized();
    assert_eq!(invalid.cpu_limit_mode, "all");
    assert_eq!(invalid.cpu_thread_count, 1);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn test_real_ffmpeg_spawn_and_live_affinity_enforcement() {
    let Ok(ffmpeg) = which::which("ffmpeg") else {
        eprintln!("Skipping live ffmpeg CPU affinity test: ffmpeg not found on PATH.");
        return;
    };

    let topo = detect_cpu_topology();
    let dir = std::env::temp_dir().join(format!("ffsake_cpu_aff_{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    let out_file = dir.join("out_aff.mp4");

    // Pick a long enough tiny lavfi encode so we can inspect & mutate OS affinity while alive.
    let duration_flag = if topo.supports_custom_mask && topo.allowed_cpus.len() >= 2 {
        "2.0"
    } else {
        "0.5"
    };

    let args: Vec<String> = vec![
        "-y",
        "-v",
        "error",
        "-f",
        "lavfi",
        "-i",
        "testsrc2=size=128x72:rate=30",
        "-t",
        duration_flag,
        "-c:v",
        "libx264",
        "-preset",
        "ultrafast",
        &out_file.to_string_lossy(),
    ]
    .into_iter()
    .map(String::from)
    .collect();

    if topo.supports_custom_mask && topo.allowed_cpus.len() >= 2 {
        let c0 = topo.allowed_cpus[0];
        let c1 = topo.allowed_cpus[1];

        let initial_constraint = CpuConstraint::CustomCores(vec![c0]);
        let mut child =
            spawn_ffmpeg_constrained(&ffmpeg, &args, Some(&dir), &topo, &initial_constraint)
                .expect("Failed to spawn CPU-constrained ffmpeg");
        let pid = child.id();

        let observed_initial = query_process_affinity_cpus(pid);
        assert_eq!(
            observed_initial.as_deref(),
            Some(&[c0][..]),
            "Spawned ffmpeg PID did not inherit strict initial core [{c0}] affinity!"
        );

        // Live-update affinity to core c1 while ffmpeg is still running
        let live_res = apply_live_cpu_constraint(pid, &topo, &CpuConstraint::CustomCores(vec![c1]));
        assert!(
            live_res.is_ok(),
            "Live CPU affinity switch failed: {live_res:?}"
        );
        let observed_live = query_process_affinity_cpus(pid);
        assert_eq!(
            observed_live.as_deref(),
            Some(&[c1][..]),
            "Live affinity switch to core [{c1}] was not reflected in OS process affinity mask!"
        );

        let status = child.wait().expect("Wait on ffmpeg child failed");
        assert!(status.success(), "ffmpeg exited unsuccessfully: {status}");
        let meta = std::fs::metadata(&out_file).expect("Expected output file missing");
        assert!(meta.len() > 0, "Output file was empty");
    } else {
        let mut child =
            spawn_ffmpeg_constrained(&ffmpeg, &args, Some(&dir), &topo, &CpuConstraint::Unlimited)
                .expect("Failed to spawn ffmpeg");
        let status = child.wait().expect("Wait failed");
        assert!(status.success(), "ffmpeg exited unsuccessfully: {status}");
    }

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn test_sequential_multi_file_affinity_enforcement() {
    let Ok(ffmpeg) = which::which("ffmpeg") else {
        eprintln!("Skipping sequential multi-file affinity test: ffmpeg not found on PATH.");
        return;
    };
    let topo = detect_cpu_topology();
    if !topo.supports_custom_mask || topo.allowed_cpus.len() < 2 {
        return;
    }

    let dir = std::env::temp_dir().join(format!("ffsake_cpu_multi_{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);

    let chosen = vec![topo.allowed_cpus[0], topo.allowed_cpus[1]];
    let constraint = CpuConstraint::CustomCores(chosen.clone());

    for job_idx in 1..=2 {
        let out_file = dir.join(format!("job_{job_idx}.mp4"));
        let args: Vec<String> = vec![
            "-y",
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=128x72:rate=30",
            "-t",
            "0.8",
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            &out_file.to_string_lossy(),
        ]
        .into_iter()
        .map(String::from)
        .collect();

        let mut child = spawn_ffmpeg_constrained(&ffmpeg, &args, Some(&dir), &topo, &constraint)
            .unwrap_or_else(|e| panic!("Job {job_idx} spawn failed: {e}"));
        let pid = child.id();
        let observed = query_process_affinity_cpus(pid);
        assert_eq!(
            observed.as_deref(),
            Some(chosen.as_slice()),
            "Sequential job {job_idx} did not enforce custom affinity {chosen:?}"
        );
        let status = child.wait().expect("Wait failed");
        assert!(status.success(), "Job {job_idx} failed: {status}");
    }

    let _ = std::fs::remove_dir_all(&dir);
}
