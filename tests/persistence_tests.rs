use ffsake::models::{AppSettings, EncodingConfig, VideoConfig};
use ffsake::persistence::{get_builtin_profiles, PersistenceManager};
use std::time::{SystemTime, UNIX_EPOCH};

fn temp_dir(tag: &str) -> std::path::PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("ffsake_test_{tag}_{nanos}"));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn test_settings_and_profiles_persistence_and_restore() {
    let dir = temp_dir("persist");
    let pm = PersistenceManager::new(Some(dir.clone()));

    let mut settings = pm.load_settings();
    assert_eq!(settings.theme, "dark");
    settings.theme = "light".into();
    settings.shell_style = "bash".into();
    settings.default_output_suffix = "_rust".into();
    settings.window_maximized = true;
    settings.window_x = Some(240);
    settings.window_y = Some(120);
    settings.window_width = 1360;
    settings.window_height = 840;
    pm.save_settings(&settings).unwrap();

    let reloaded = pm.load_settings();
    assert_eq!(reloaded.theme, "light");
    assert_eq!(reloaded.shell_style, "bash");
    assert_eq!(reloaded.default_output_suffix, "_rust");
    assert!(reloaded.window_maximized);
    assert_eq!(reloaded.window_x, Some(240));
    assert_eq!(reloaded.window_y, Some(120));
    assert_eq!(reloaded.window_width, 1360);
    assert_eq!(reloaded.window_height, 840);

    let builtins = get_builtin_profiles().len();
    let cfg = EncodingConfig {
        container: "mkv".into(),
        video: VideoConfig {
            codec: "libx265".into(),
            crf: 22,
            ..Default::default()
        },
        ..Default::default()
    };
    let all = pm
        .upsert_custom_profile("My Archive", "HEVC archive", &cfg)
        .unwrap();
    assert_eq!(all.len(), builtins + 1);

    let after_del = pm.delete_custom_profile("my archive").unwrap();
    assert_eq!(after_del.len(), builtins);

    pm.upsert_custom_profile("Temp", "", &cfg).unwrap();
    pm.save_settings(&AppSettings {
        theme: "light".into(),
        ..Default::default()
    })
    .unwrap();
    let (restored_s, restored_p) = pm.restore_all_defaults().unwrap();
    assert_eq!(restored_s.theme, "dark");
    assert_eq!(restored_p.len(), builtins);

    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn test_partial_json_resilience() {
    let bad: AppSettings =
        serde_json::from_str(r#"{"theme":"purple","window_width":100,"window_x":-32000}"#).unwrap();
    let norm = bad.normalized();
    assert_eq!(norm.theme, "dark");
    assert_eq!(norm.window_width, 880);
    assert_eq!(norm.window_x, None);
    assert!(!norm.window_maximized);
}
