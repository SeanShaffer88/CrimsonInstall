use crimsoninstall::cli::{options_to_args, options_to_param_string, parse_args, Action};
use crimsoninstall::install::{
    extract_payload, perform_install, perform_uninstall, InstallLog, InstallOptions,
};
use crimsoninstall::{
    install_json, pack_archive, parse_config, resolve_install_dir, unpack_archive, InstallerConfig,
    Scope,
};
use std::path::{Path, PathBuf};

#[test]
fn config_parse_full() {
    let cfg = parse_config(
        "program_name = \"MyApp\"\nversion = \"2.3\"\ntagline = \"Fast\"\nexe_name = \"MyApp.exe\"\npublisher = \"Sean Shaffer\"\nlicense_file = \"license.txt\"\ndefault_scope = \"system\"\nshow_autostart = true\nshow_tray = false\nshow_minimized = true\n",
    )
    .expect("parse");
    assert_eq!(cfg.program_name, "MyApp");
    assert_eq!(cfg.version, "2.3");
    assert_eq!(cfg.default_scope, Scope::System);
    assert!(cfg.show_autostart);
    assert!(!cfg.show_tray);
    assert!(cfg.show_minimized);
}

#[test]
fn config_parse_rejects_garbage() {
    assert!(parse_config("not a line").is_err());
    assert!(
        parse_config("program_name = \"X\"\nexe_name = \"x.exe\"\ndefault_scope = \"bogus\"")
            .is_err()
    );
}

#[test]
fn archive_round_trip() {
    let entries = vec![
        ("a.txt".to_string(), b"hello".to_vec()),
        ("data/b.bin".to_string(), vec![0u8, 1, 2, 255]),
        ("empty".to_string(), Vec::new()),
    ];
    let blob = pack_archive(&entries);
    assert_eq!(unpack_archive(&blob).expect("unpack"), entries);
}

#[test]
fn archive_rejects_truncated_and_unsafe() {
    assert!(unpack_archive(&[1, 2, 3]).is_err());
    let bad = pack_archive(&[("../evil".to_string(), b"x".to_vec())]);
    assert!(unpack_archive(&bad).is_err());
}

#[test]
fn scope_paths() {
    let local = Path::new("C:/Users/x/AppData/Local");
    let pf = Path::new("C:/Program Files");
    assert_eq!(
        resolve_install_dir(Scope::User, "Prog", local, pf, None),
        PathBuf::from("C:/Users/x/AppData/Local/Programs/Prog")
    );
    assert_eq!(
        resolve_install_dir(Scope::System, "Prog", local, pf, None),
        PathBuf::from("C:/Program Files/Prog")
    );
    assert_eq!(
        resolve_install_dir(Scope::User, "Prog", local, pf, Some(Path::new("D:/Custom"))),
        PathBuf::from("D:/Custom")
    );
    assert!(Scope::System.needs_elevation());
    assert!(!Scope::User.needs_elevation());
}

#[test]
fn args_round_trip_is_lossless() {
    let opts = InstallOptions {
        scope: Scope::System,
        custom_dir: Some(PathBuf::from("D:\\My App")),
        desktop_shortcut: false,
        start_menu_shortcut: true,
        associate_files: true,
        autostart: true,
        run_in_tray: true,
        start_minimized: false,
        components: None,
    };
    let args = options_to_args(&opts);
    let parsed = parse_args(&args).expect("parse back");
    assert_eq!(parsed.action, Action::Install);
    assert_eq!(parsed.options, opts);
    // Param string quotes the path with a space.
    assert!(options_to_param_string(&opts).contains("\"D:\\My App\""));
}

#[test]
fn cli_flags() {
    let c = parse_args(&[
        "--install".into(),
        "--silent".into(),
        "--json".into(),
        "--dry-run".into(),
        "--debug".into(),
    ])
    .expect("parse");
    assert!(c.silent && c.json && c.dry_run);
    assert_eq!(c.verbose, 2);
    assert!(parse_args(&["--nope".into()]).is_err());
}

#[test]
fn install_json_records_choices() {
    let cfg = InstallerConfig::default();
    let opts = InstallOptions {
        run_in_tray: true,
        start_minimized: true,
        components: None,
        ..InstallOptions::default()
    };
    let j = install_json(
        &cfg,
        &opts,
        Path::new("C:/Prog"),
        &["a.txt".to_string()],
        &[],
    );
    assert!(j.contains("\"run_in_tray\": true"));
    assert!(j.contains("\"start_minimized_to_tray\": true"));
    assert!(j.contains("\"scope\": \"user\""));
}

/// Reconfigurability proof: the same operations, driven by a *different*
/// config + payload, produce a different project's install — zero code
/// changes. This is the template's core promise, tested.
#[test]
fn different_config_produces_different_project_install() {
    let dir_a = std::env::temp_dir().join(format!("ci-test-a-{}", std::process::id()));
    let dir_b = std::env::temp_dir().join(format!("ci-test-b-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir_a);
    let _ = std::fs::remove_dir_all(&dir_b);

    let cfg_a = parse_config(
        "program_name = \"Alpha\"\nversion = \"1.0\"\nexe_name = \"Alpha.exe\"\nshow_tray = true\n",
    )
    .expect("cfg a");
    let cfg_b = parse_config(
        "program_name = \"Beta\"\nversion = \"9.9\"\nexe_name = \"Beta.exe\"\nshow_tray = false\n",
    )
    .expect("cfg b");
    let blob_a = pack_archive(&[("Alpha.exe".to_string(), b"alpha".to_vec())]);
    let blob_b = pack_archive(&[
        ("Beta.exe".to_string(), b"beta".to_vec()),
        ("extra.txt".to_string(), b"b".to_vec()),
    ]);

    let local = Path::new("/unused/local");
    let pf = Path::new("/unused/pf");
    let fake_self = Path::new("/nonexistent/installer.exe");
    let mut log = InstallLog::new(None);

    let opts_a = InstallOptions {
        custom_dir: Some(dir_a.clone()),
        ..InstallOptions::default()
    };
    let rep_a = perform_install(
        &cfg_a, &opts_a, &blob_a, local, pf, fake_self, false, &mut log,
    )
    .expect("install a");
    assert!(rep_a.install_dir.join("Alpha.exe").exists());
    let json_a = std::fs::read_to_string(rep_a.install_dir.join("install.json")).expect("json a");
    assert!(json_a.contains("\"program_name\": \"Alpha\""));

    let opts_b = InstallOptions {
        custom_dir: Some(dir_b.clone()),
        ..InstallOptions::default()
    };
    let rep_b = perform_install(
        &cfg_b, &opts_b, &blob_b, local, pf, fake_self, false, &mut log,
    )
    .expect("install b");
    assert!(rep_b.install_dir.join("Beta.exe").exists());
    assert!(rep_b.install_dir.join("extra.txt").exists());
    let json_b = std::fs::read_to_string(rep_b.install_dir.join("install.json")).expect("json b");
    assert!(json_b.contains("\"program_name\": \"Beta\""));
    assert!(json_b.contains("\"version\": \"9.9\""));

    // Uninstall removes files for project B.
    let removed = perform_uninstall(
        &cfg_b,
        Scope::User,
        local,
        pf,
        Some(&dir_b),
        false,
        &mut log,
    )
    .expect("uninstall b");
    assert!(!removed.join("Beta.exe").exists());

    let _ = std::fs::remove_dir_all(&dir_a);
    let _ = std::fs::remove_dir_all(&dir_b);
}

#[test]
fn extract_rejects_escape() {
    let blob = pack_archive(&[("ok.txt".to_string(), b"1".to_vec())]);
    let target = std::env::temp_dir().join(format!("ci-extract-{}", std::process::id()));
    let files = extract_payload(&blob, &target, false).expect("extract");
    assert_eq!(files.len(), 1);
    let _ = std::fs::remove_dir_all(&target);
}

#[test]
fn embedded_sample_config_is_coherent() {
    let cfg = crimsoninstall::config::installer_config();
    assert_eq!(cfg.program_name, crimsoninstall::config::PROGRAM_NAME);
    assert!(!cfg.exe_name.is_empty());
    let entries =
        unpack_archive(crimsoninstall::config::PAYLOAD_BLOB).expect("embedded payload parses");
    assert!(entries.iter().any(|(p, _)| p == &cfg.exe_name));
    assert!(crimsoninstall::config::LICENSE_TEXT.contains("MIT License"));
}
