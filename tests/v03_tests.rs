//! v0.3.0 batch tests: richer config, install plans as data, dry-run,
//! cancellation rollback, collision + disk-space checks, uninstall
//! plans, archive v2 + v1 compatibility, extract (portable) mode.

use crimsoninstall::bundle::{build_packed, run_bundle_cli, source_from_bytes, EXIT_OK};
use crimsoninstall::install::{
    perform_install, perform_install_full, uninstall_plan, InstallCtx, InstallLog, InstallOptions,
};
use crimsoninstall::{
    build_install_plan, classify_target, install_plan_json, pack_archive, pack_archive_v2,
    parse_config, required_space, space_ok, uninstall_plan_text, unpack_archive, Compression,
    MemoryRegistry, Scope, TargetState,
};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

fn tmp(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("ci-v03-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).expect("tmp");
    d
}

const FULL_CFG: &str = r#"
program_name = "Widget"
version = "3.1"
exe_name = "Widget.exe"
publisher = "Sean Shaffer"
built_by = ""
window_title = "Widget Installer"
install_dir_name = "WidgetDir"
default_desktop = false
default_start_menu = true
default_autostart = true
default_tray = true
default_minimized = true
min_windows_build = 22000
success_message = "Widget is ready."
failure_message = "Widget setup failed."
compression = "deflate"
[[extra_shortcut]]
exe = "WidgetHelper.exe"
name = "Widget Helper"
desktop = true
start_menu = true
[[extra_shortcut]]
exe = "tools/WidgetCli.exe"
name = "Widget CLI"
start_menu = false
"#;

#[test]
fn config_v03_keys_parse() {
    let cfg = parse_config(FULL_CFG).expect("parse");
    assert_eq!(cfg.built_by, ""); // empty hides the header
    assert_eq!(cfg.title(), "Widget Installer");
    assert_eq!(cfg.dir_name(), "WidgetDir");
    assert!(!cfg.default_desktop);
    assert!(cfg.default_start_menu && cfg.default_autostart);
    assert!(cfg.default_tray && cfg.default_minimized);
    assert_eq!(cfg.min_windows_build, 22000);
    assert_eq!(cfg.success_message, "Widget is ready.");
    assert_eq!(cfg.compression, Compression::Deflate);
    assert_eq!(cfg.extra_shortcuts.len(), 2);
    assert_eq!(cfg.extra_shortcuts[0].name, "Widget Helper");
    assert!(cfg.extra_shortcuts[0].desktop && cfg.extra_shortcuts[0].start_menu);
    assert!(!cfg.extra_shortcuts[1].desktop && !cfg.extra_shortcuts[1].start_menu);
    // Defaults preserve old behaviour.
    let d = parse_config("program_name = \"X\"\nexe_name = \"x.exe\"\n").expect("parse");
    assert_eq!(d.built_by, "Built by Sean Shaffer");
    assert_eq!(d.title(), "X Setup");
    assert_eq!(d.dir_name(), "X");
    assert!(d.default_desktop && d.default_start_menu);
    assert_eq!(d.compression, Compression::Store);
}

#[test]
fn config_serialize_round_trip_v03() {
    let cfg = parse_config(FULL_CFG).expect("parse");
    let text = crimsoninstall::bundle::serialize_config(&cfg);
    let cfg2 = parse_config(&text).expect("reparse");
    assert_eq!(cfg, cfg2);
}

#[test]
fn archive_v2_deflate_round_trip_and_v1_compat() {
    let entries = vec![
        ("a.txt".to_string(), b"hello hello hello hello".to_vec()),
        ("b.bin".to_string(), vec![7u8; 3]),
    ];
    let v2 = pack_archive_v2(&entries, Compression::Deflate);
    assert!(v2.starts_with(b"CRA2"));
    assert_eq!(unpack_archive(&v2).expect("v2"), entries);
    let v2s = pack_archive_v2(&entries, Compression::Store);
    assert_eq!(unpack_archive(&v2s).expect("v2 store"), entries);
    // v1 fixture via the old writer must still unpack.
    let v1 = pack_archive(&entries);
    assert!(!v1.starts_with(b"CRA2"));
    assert_eq!(unpack_archive(&v1).expect("v1"), entries);
}

#[test]
fn plan_carries_shortcuts_registry_and_run() {
    let cfg = parse_config(FULL_CFG).expect("parse");
    let opts = InstallOptions {
        autostart: true,
        start_minimized: true,
        components: None,
        ..InstallOptions::from_config(&cfg)
    };
    let blob = pack_archive(&[
        ("Widget.exe".to_string(), b"w".to_vec()),
        ("WidgetHelper.exe".to_string(), b"h".to_vec()),
    ]);
    let plan = build_install_plan(
        &cfg,
        &opts,
        &blob,
        Path::new("C:/Local"),
        Path::new("C:/PF"),
    )
    .expect("plan");
    assert!(plan.install_dir.ends_with("WidgetDir"));
    // desktop off (default_desktop=false), start menu on: primary SM +
    // uninstall + helper (both) + CLI is start_menu=false/desktop=false.
    let names: Vec<&str> = plan.shortcuts.iter().map(|s| s.name.as_str()).collect();
    assert!(names.contains(&"Widget Helper"));
    assert!(!names.contains(&"Widget CLI"));
    assert!(plan
        .registry
        .iter()
        .any(|r| r.name == "DisplayName" && r.root == "HKCU"));
    let (name, cmd) = plan.run_entry.clone().expect("run entry");
    assert_eq!(name, "Widget");
    assert!(cmd.contains("--minimized"));
    let json = install_plan_json(&plan);
    assert!(json.contains("\"registry\""));
    assert!(json.contains("\"run_entry\""));
}

#[test]
fn dry_run_install_touches_nothing() {
    let root = tmp("dryrun");
    let cfg = parse_config(FULL_CFG).expect("parse");
    let target = root.join("target");
    let opts = InstallOptions {
        custom_dir: Some(target.clone()),
        desktop_shortcut: false,
        start_menu_shortcut: false,
        ..InstallOptions::default()
    };
    let blob = pack_archive(&[("Widget.exe".to_string(), b"w".to_vec())]);
    let mut log = InstallLog::new(None);
    let mut registry = MemoryRegistry::new();
    let rep = perform_install_full(
        &cfg,
        &opts,
        &blob,
        &root.join("local"),
        &root.join("pf"),
        Path::new("/nonexistent/stub.exe"),
        InstallCtx {
            registry: Some(&mut registry),
            dry_run: true,
            ..InstallCtx::default()
        },
        &mut log,
    )
    .expect("dry run");
    assert!(rep.dry_run);
    assert!(!target.exists(), "dry run must not create the target");
    let plan = rep.plan.expect("plan");
    assert_eq!(plan.files.len(), 1);
}

#[test]
fn cancel_mid_install_leaves_no_partial_state() {
    let root = tmp("cancel");
    let cfg = parse_config(FULL_CFG).expect("parse");
    let target = root.join("target");
    let entries: Vec<(String, Vec<u8>)> = (0..6)
        .map(|i| (format!("f{i}.txt"), format!("data-{i}").into_bytes()))
        .collect();
    let blob = pack_archive(&entries);
    let cancel = AtomicBool::new(false);
    // Flip the flag after the second file via the after-file hook: the
    // hook borrows the flag through a raw pointer to keep the test
    // single-threaded and simple.
    let flag_ptr = &cancel as *const AtomicBool as usize;
    let hook = move |n: usize| {
        if n == 2 {
            let f = unsafe { &*(flag_ptr as *const AtomicBool) };
            f.store(true, Ordering::SeqCst);
        }
    };
    let opts = InstallOptions {
        custom_dir: Some(target.clone()),
        desktop_shortcut: false,
        start_menu_shortcut: false,
        ..InstallOptions::default()
    };
    let mut log = InstallLog::new(None);
    let mut registry = MemoryRegistry::new();
    let res = perform_install_full(
        &cfg,
        &opts,
        &blob,
        &root.join("local"),
        &root.join("pf"),
        Path::new("/nonexistent/stub.exe"),
        InstallCtx {
            registry: Some(&mut registry),
            cancel: Some(&cancel),
            after_file: Some(&hook),
            ..InstallCtx::default()
        },
        &mut log,
    );
    let err = res.expect_err("install must fail as cancelled");
    assert!(err.to_string().contains("cancelled"), "got: {err}");
    // No partial state: files from this run are gone, no install.json.
    assert!(!target.join("f0.txt").exists());
    assert!(!target.join("f1.txt").exists());
    assert!(!target.join("install.json").exists());
}

#[test]
fn collision_and_space_checks() {
    let root = tmp("collide");
    let foreign = root.join("foreign");
    std::fs::create_dir_all(&foreign).expect("mkdir");
    std::fs::write(foreign.join("someone.txt"), b"x").expect("write");
    assert_eq!(classify_target(&foreign), TargetState::Foreign);
    assert_eq!(classify_target(&root.join("nope")), TargetState::Fresh);
    let ours = root.join("ours");
    std::fs::create_dir_all(&ours).expect("mkdir");
    std::fs::write(ours.join("install.json"), b"{}").expect("write");
    assert_eq!(classify_target(&ours), TargetState::Ours);

    // Install into the foreign dir without force must refuse...
    let cfg = parse_config(FULL_CFG).expect("parse");
    let blob = pack_archive(&[("Widget.exe".to_string(), b"w".to_vec())]);
    let opts = InstallOptions {
        custom_dir: Some(foreign.clone()),
        desktop_shortcut: false,
        start_menu_shortcut: false,
        ..InstallOptions::default()
    };
    let mut log = InstallLog::new(None);
    let mut registry = MemoryRegistry::new();
    let res = perform_install_full(
        &cfg,
        &opts,
        &blob,
        &root.join("local"),
        &root.join("pf"),
        Path::new("/nonexistent/stub.exe"),
        InstallCtx {
            registry: Some(&mut registry),
            ..InstallCtx::default()
        },
        &mut log,
    );
    assert!(res.is_err());
    assert!(foreign.join("someone.txt").exists());
    // ...and with force it proceeds.
    let rep = perform_install_full(
        &cfg,
        &opts,
        &blob,
        &root.join("local"),
        &root.join("pf"),
        Path::new("/nonexistent/stub.exe"),
        InstallCtx {
            force: true,
            registry: Some(&mut registry),
            ..InstallCtx::default()
        },
        &mut log,
    )
    .expect("forced install");
    assert!(rep.install_dir.join("Widget.exe").exists());

    // Disk space: required = total x 1.1.
    assert_eq!(required_space(100), 110);
    assert!(space_ok(100, 110));
    assert!(!space_ok(100, 109));
    let mut log2 = InstallLog::new(None);
    let mut fresh_registry = MemoryRegistry::new();
    let target2 = root.join("t2");
    let opts2 = InstallOptions {
        custom_dir: Some(target2),
        desktop_shortcut: false,
        start_menu_shortcut: false,
        ..InstallOptions::default()
    };
    let res2 = perform_install_full(
        &cfg,
        &opts2,
        &blob,
        &root.join("local"),
        &root.join("pf"),
        Path::new("/nonexistent/stub.exe"),
        InstallCtx {
            free_space: Some(0),
            registry: Some(&mut fresh_registry),
            ..InstallCtx::default()
        },
        &mut log2,
    );
    assert_eq!(res2.unwrap_err().kind(), std::io::ErrorKind::StorageFull);
}

#[test]
fn install_then_uninstall_postconditions_and_plan() {
    let root = tmp("postcond");
    let cfg = parse_config(FULL_CFG).expect("parse");
    let target = root.join("target");
    let blob = pack_archive(&[
        ("Widget.exe".to_string(), b"w".to_vec()),
        ("WidgetHelper.exe".to_string(), b"h".to_vec()),
        ("data/x.txt".to_string(), b"x".to_vec()),
    ]);
    let opts = InstallOptions {
        custom_dir: Some(target.clone()),
        autostart: true,
        ..InstallOptions::from_config(&cfg)
    };
    let mut log = InstallLog::new(None);
    perform_install(
        &cfg,
        &opts,
        &blob,
        &root.join("local"),
        &root.join("pf"),
        Path::new("/nonexistent/stub.exe"),
        false,
        &mut log,
    )
    .expect("install");
    // Post-conditions: files + install.json fields.
    for f in [
        "Widget.exe",
        "WidgetHelper.exe",
        "data/x.txt",
        "install.json",
    ] {
        assert!(target.join(f).exists(), "missing {f}");
    }
    let json = std::fs::read_to_string(target.join("install.json")).expect("json");
    assert!(json.contains("\"files\""));
    assert!(json.contains("WidgetHelper.exe"));
    assert!(json.contains("\"extra_shortcuts\""));

    // Uninstall plan reads the record back.
    let plan = uninstall_plan(
        &cfg,
        Scope::User,
        &root.join("local"),
        &root.join("pf"),
        Some(&target),
    );
    assert!(plan.has_record);
    assert_eq!(plan.files.len(), 3);
    assert!(plan.shortcut_names.contains(&"Widget Helper".to_string()));
    assert_eq!(plan.run_entry.as_deref(), Some("Widget"));
    let text = uninstall_plan_text(&plan);
    assert!(text.contains("Will be removed"));
    assert!(text.contains("Will NOT be removed"));

    // Uninstall removes the payload files.
    crimsoninstall::install::perform_uninstall(
        &cfg,
        Scope::User,
        &root.join("local"),
        &root.join("pf"),
        Some(&target),
        false,
        &mut log,
    )
    .expect("uninstall");
    assert!(!target.join("Widget.exe").exists());
    assert!(!target.join("install.json").exists());
}

#[test]
fn extract_subcommand_is_portable_only() {
    let root = tmp("extract");
    let cfg = parse_config(FULL_CFG).expect("parse");
    let stub: Vec<u8> = (0..2048).map(|i| (i % 253) as u8).collect();
    let entries = vec![
        ("Widget.exe".to_string(), b"w".to_vec()),
        ("data/x.txt".to_string(), b"x".to_vec()),
    ];
    let packed = build_packed(&stub, &cfg, "MIT\n", &entries).expect("pack");
    let packed_path = root.join("Widget-v3.1-x64-Setup.exe");
    std::fs::write(&packed_path, &packed).expect("write packed");
    // The packed bundle carries the deflate config; source resolves it.
    let (cfg2, _, _) = source_from_bytes(&packed).expect("source");
    assert_eq!(cfg2.compression, Compression::Deflate);
    let out_dir = root.join("out");
    let (code, _) = run_bundle_cli(&[
        "extract".into(),
        packed_path.to_string_lossy().to_string(),
        "--to".into(),
        out_dir.to_string_lossy().to_string(),
        "--json".into(),
    ]);
    assert_eq!(code, EXIT_OK);
    assert!(out_dir.join("Widget.exe").exists());
    assert!(out_dir.join("data/x.txt").exists());
    // Portable: no install.json, no .crimson metadata.
    assert!(!out_dir.join("install.json").exists());
    assert!(!out_dir.join(".crimson").exists());
}

#[test]
fn progress_callback_reports_files_and_bytes() {
    let root = tmp("progress");
    let cfg = parse_config(FULL_CFG).expect("parse");
    let target = root.join("target");
    let blob = pack_archive(&[
        ("a.txt".to_string(), b"aaaa".to_vec()),
        ("b.txt".to_string(), b"bbbbbb".to_vec()),
    ]);
    let opts = InstallOptions {
        custom_dir: Some(target),
        desktop_shortcut: false,
        start_menu_shortcut: false,
        ..InstallOptions::default()
    };
    let mut seen: Vec<String> = Vec::new();
    let mut progress = |info: &crimsoninstall::install::ProgressInfo| {
        seen.push(info.describe());
    };
    let mut log = InstallLog::new(None);
    let mut registry = MemoryRegistry::new();
    perform_install_full(
        &cfg,
        &opts,
        &blob,
        &root.join("local"),
        &root.join("pf"),
        Path::new("/nonexistent/stub.exe"),
        InstallCtx {
            registry: Some(&mut registry),
            progress: Some(&mut progress),
            ..InstallCtx::default()
        },
        &mut log,
    )
    .expect("install");
    assert_eq!(seen.len(), 2);
    assert!(seen[0].contains("a.txt") && seen[0].contains("1 of 2"));
    assert!(seen[1].contains("100%"));
}

#[test]
fn measures_large_file_before_registration_and_mirrors_log() {
    use crimsoninstall::install::{InstallPhase, ProgressInfo};
    use std::sync::{Arc, Mutex};

    let root = tmp("measured-progress");
    let target = root.join("target");
    let cfg = parse_config("program_name = \"CrimsonProgressFixture\"\nexe_name = \"large.bin\"\n")
        .expect("fixture config");
    let large_len = (4 << 20) + 17;
    let blob = pack_archive(&[
        ("small.txt".into(), b"ready".to_vec()),
        ("large.bin".into(), vec![0x41; large_len]),
        ("empty.txt".into(), Vec::new()),
    ]);
    let opts = InstallOptions {
        custom_dir: Some(target.clone()),
        desktop_shortcut: false,
        start_menu_shortcut: false,
        ..InstallOptions::default()
    };

    let registering = AtomicBool::new(false);
    let mut phases = Vec::new();
    let mut phase = |phase| {
        if phase == InstallPhase::Registering {
            registering.store(true, Ordering::SeqCst);
        }
        phases.push(phase);
    };
    let mut seen = Vec::new();
    let mut progress = |info: &ProgressInfo| {
        assert!(!registering.load(Ordering::SeqCst));
        seen.push(info.clone());
    };
    let observed = Arc::new(Mutex::new(Vec::new()));
    let sink = observed.clone();
    let mut log = InstallLog::new(None).with_listener(move |line| {
        sink.lock().unwrap().push(line.to_owned());
    });

    let mut registry = crimsoninstall::MemoryRegistry::new();
    perform_install_full(
        &cfg,
        &opts,
        &blob,
        &root.join("local"),
        &root.join("pf"),
        Path::new("/nonexistent/stub.exe"),
        InstallCtx {
            progress: Some(&mut progress),
            phase: Some(&mut phase),
            registry: Some(&mut registry),
            ..Default::default()
        },
        &mut log,
    )
    .expect("fixture install");

    assert_eq!(
        phases,
        [
            InstallPhase::Preparing,
            InstallPhase::Copying,
            InstallPhase::Registering
        ]
    );
    assert_eq!(
        seen.iter()
            .filter(|p| p.current_file == "large.bin" && p.files_done == 1)
            .map(|p| p.bytes_done - 5)
            .collect::<Vec<_>>(),
        [1 << 20, 2 << 20, 3 << 20, 4 << 20],
    );
    for adjacent in seen.windows(2) {
        assert!(adjacent[0].bytes_done <= adjacent[1].bytes_done);
        assert!(adjacent[0].files_done <= adjacent[1].files_done);
    }
    let last = seen.last().unwrap();
    assert_eq!(last.bytes_done, (5 + large_len) as u64);
    assert_eq!(last.bytes_total, last.bytes_done);
    assert_eq!(last.files_done, 3);
    assert_eq!(last.files_total, last.files_done);
    assert_eq!(observed.lock().unwrap().join("\n"), log.text());
    assert!(log.text().contains("large.bin"));
}

#[test]
fn measured_progress_cancel_during_large_file_rolls_back() {
    use crimsoninstall::install::{InstallPhase, ProgressInfo};

    let root = tmp("measured-cancel");
    let target = root.join("target");
    let cfg =
        parse_config("program_name = \"CrimsonProgressCancelFixture\"\nexe_name = \"large.bin\"\n")
            .expect("fixture config");
    let blob = pack_archive(&[
        ("small.txt".into(), b"ready".to_vec()),
        ("large.bin".into(), vec![0x41; 3 << 20]),
    ]);
    let opts = InstallOptions {
        custom_dir: Some(target.clone()),
        desktop_shortcut: false,
        start_menu_shortcut: false,
        ..InstallOptions::default()
    };
    let cancelled = AtomicBool::new(false);
    let mut seen = Vec::new();
    let mut progress = |info: &ProgressInfo| {
        if info.current_file == "large.bin" {
            assert_eq!(info.bytes_done, (1 << 20) + 5);
            cancelled.store(true, Ordering::SeqCst);
        }
        seen.push(info.clone());
    };
    let mut phases = Vec::new();
    let mut phase = |phase| phases.push(phase);
    let mut registry = crimsoninstall::MemoryRegistry::new();
    let err = perform_install_full(
        &cfg,
        &opts,
        &blob,
        &root.join("local"),
        &root.join("pf"),
        Path::new("/nonexistent/stub.exe"),
        InstallCtx {
            cancel: Some(&cancelled),
            progress: Some(&mut progress),
            phase: Some(&mut phase),
            registry: Some(&mut registry),
            ..Default::default()
        },
        &mut InstallLog::new(None),
    )
    .expect_err("cancelled fixture");
    assert_eq!(err.kind(), std::io::ErrorKind::Interrupted);
    assert_eq!(phases, [InstallPhase::Preparing, InstallPhase::Copying]);
    assert_eq!(seen.len(), 2);
    assert!(!target.join("small.txt").exists());
    assert!(!target.join("large.bin").exists());
    assert!(!target.join("install.json").exists());
}

#[test]
fn percent_for_empty_files_uses_file_count() {
    let mut info = crimsoninstall::install::ProgressInfo {
        current_file: "a.txt".into(),
        files_done: 1,
        files_total: 4,
        bytes_done: 0,
        bytes_total: 0,
    };
    assert_eq!(info.percent(), 25);
    info.files_done = 4;
    assert_eq!(info.percent(), 100);
}
