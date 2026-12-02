//! v0.7.0 features: built-in `verify`, version awareness (downgrade guard
//! included), the association opt-out, and the small wins such as `hash`,
//! `--log-to-install-dir` and long-path warnings.

use crimsoninstall::bundle::{EXIT_IO, EXIT_OK, EXIT_USAGE};
use crimsoninstall::install::{
    copy_log_to_install_dir, perform_install_full, InstallCtx, InstallLog, InstallOptions,
};
use crimsoninstall::pack_archive;
use crimsoninstall::{
    build_install_plan, compare_versions, long_path_warnings, parse_config, parse_install_json,
    verify, InstallPlan, MemoryRegistry, Scope,
};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

const CFG: &str = r#"
program_name = "VerifyApp"
version = "2.0"
exe_name = "VerifyApp.bat"
publisher = "Sean Shaffer"
"#;

const ASSOC_CFG: &str = r#"
program_name = "VerifyApp"
version = "2.0"
exe_name = "VerifyApp.bat"
publisher = "Sean Shaffer"
[[file_association]]
extension = ".sax"
"#;

fn blob() -> Vec<u8> {
    pack_archive(&[
        ("VerifyApp.bat".to_string(), b"@echo verify".to_vec()),
        ("data/note.txt".to_string(), b"note".to_vec()),
    ])
}

fn cfg_with_version(version: &str) -> crimsoninstall::InstallerConfig {
    let text = CFG.replace("2.0", version);
    parse_config(&text).expect("parse")
}

fn workspace(tag: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!("ci-v07-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).expect("mkdir");
    root
}

fn self_exe(root: &Path) -> PathBuf {
    let p = root.join("setup.exe");
    std::fs::write(&p, b"stub").expect("stub");
    p
}

fn install(
    cfg: &crimsoninstall::InstallerConfig,
    dir: &Path,
    registry: &mut MemoryRegistry,
    force: bool,
) -> std::io::Result<crimsoninstall::install::InstallReport> {
    let opts = InstallOptions {
        custom_dir: Some(dir.to_path_buf()),
        ..InstallOptions::default()
    };
    // The stub lives next to (never inside) the install dir, so the
    // collision guard only ever sees our own previous install.
    let stub = self_exe(dir.parent().unwrap_or(dir));
    let mut log = InstallLog::new(None);
    perform_install_full(
        cfg,
        &opts,
        &blob(),
        Path::new("/unused/local"),
        Path::new("/unused/pf"),
        &stub,
        InstallCtx {
            registry: Some(registry),
            force,
            ..InstallCtx::default()
        },
        &mut log,
    )
}

// -------------------------------------------------------- version compare

#[test]
fn version_compare_numeric_and_lexical() {
    use std::cmp::Ordering::*;
    assert_eq!(compare_versions("1.9", "1.10"), Less);
    assert_eq!(compare_versions("1.10", "1.9"), Greater);
    assert_eq!(compare_versions("2.0", "2.0.0"), Equal);
    assert_eq!(compare_versions("2.0", "2.0.1"), Less);
    assert_eq!(compare_versions("3.1", "3.1"), Equal);
    assert_eq!(compare_versions(" 1.2 ", "1.2"), Equal);
    assert_eq!(compare_versions("beta", "alpha"), Greater);
    assert_eq!(compare_versions("", "0"), Less);
}

// --------------------------------------------------- install.json version

#[test]
fn install_json_records_installer_version_and_flags() {
    let root = workspace("record");
    let cfg = cfg_with_version("2.0");
    let dir = root.join("app");
    let mut reg = MemoryRegistry::new();
    let rep = install(&cfg, &dir, &mut reg, false).expect("install");
    assert!(!rep.dry_run);

    let text = std::fs::read_to_string(dir.join("install.json")).expect("install.json");
    assert!(
        text.contains(&format!(
            "\"installer_version\": \"{}\"",
            env!("CARGO_PKG_VERSION")
        )),
        "text: {text}"
    );
    let record = parse_install_json(&text).expect("parse back");
    assert_eq!(record.version.as_deref(), Some("2.0"));
    assert_eq!(record.scope, "user");
    assert!(record.desktop_shortcut);
    assert!(record.start_menu_shortcut);

    let _ = std::fs::remove_dir_all(&root);
}

// --------------------------------------------------------- downgrade guard

#[test]
fn downgrade_refused_without_force_allowed_with_it() {
    let root = workspace("downgrade");
    let dir = root.join("app");
    let mut reg = MemoryRegistry::new();
    let newer = cfg_with_version("2.0");
    install(&newer, &dir, &mut reg, false).expect("first install");

    let older = cfg_with_version("1.9");
    let err = install(&older, &dir, &mut reg, false).expect_err("downgrade must fail");
    assert_eq!(err.kind(), std::io::ErrorKind::AlreadyExists);
    let msg = err.to_string();
    assert!(msg.contains("downgrade refused"), "msg: {msg}");
    assert!(msg.contains("2.0") && msg.contains("1.9"), "msg: {msg}");
    // The refused install must not have touched the record.
    let record =
        parse_install_json(&std::fs::read_to_string(dir.join("install.json")).expect("read"))
            .expect("parse");
    assert_eq!(record.version.as_deref(), Some("2.0"));

    // Same-version reinstall is fine; forced downgrade goes through.
    let same = install(&newer, &dir, &mut reg, false).expect("reinstall");
    assert_eq!(same.prior_version.as_deref(), Some("2.0"));
    let forced = install(&older, &dir, &mut reg, true).expect("forced downgrade");
    assert_eq!(forced.prior_version.as_deref(), Some("2.0"));

    // Upgrade path reports the prior version.
    let upgraded = install(&newer, &dir, &mut reg, false).expect("upgrade");
    assert_eq!(upgraded.prior_version.as_deref(), Some("1.9"));

    let _ = std::fs::remove_dir_all(&root);
}

// ------------------------------------------------------ association opt-out

#[test]
fn associate_opt_out_removes_associations_from_plan_and_record() {
    let cfg = parse_config(ASSOC_CFG).expect("parse");
    let base = InstallOptions {
        custom_dir: Some(PathBuf::from("C:/Apps/VerifyApp")),
        ..InstallOptions::default()
    };
    let mut on = base.clone();
    on.associate_files = true;
    let mut off = base;
    off.associate_files = false;
    let plan_on: InstallPlan =
        build_install_plan(&cfg, &on, &blob(), Path::new("/l"), Path::new("/pf")).expect("plan");
    let plan_off: InstallPlan =
        build_install_plan(&cfg, &off, &blob(), Path::new("/l"), Path::new("/pf")).expect("plan");
    assert!(!plan_on.associations.is_empty());
    assert!(plan_off.associations.is_empty());
    assert!(plan_on.registry.iter().any(|w| w.key.contains("\\.sax")));
    assert!(plan_off.registry.iter().all(|w| !w.key.contains("\\.sax")));

    // End to end: the record with the opt-out carries no associations,
    // and the registry never sees the ProgId.
    let root = workspace("optout");
    let dir = root.join("app");
    let mut reg = MemoryRegistry::new();
    let opts = InstallOptions {
        custom_dir: Some(dir.clone()),
        associate_files: false,
        ..InstallOptions::default()
    };
    let stub = self_exe(&root);
    let mut log = InstallLog::new(None);
    perform_install_full(
        &cfg,
        &opts,
        &blob(),
        Path::new("/unused/local"),
        Path::new("/unused/pf"),
        &stub,
        InstallCtx {
            registry: Some(&mut reg),
            ..InstallCtx::default()
        },
        &mut log,
    )
    .expect("install");
    let record =
        parse_install_json(&std::fs::read_to_string(dir.join("install.json")).expect("read"))
            .expect("parse");
    assert!(record.associations.is_empty());
    assert!(!reg.has_values_under("HKCU", "Software\\Classes\\.sax"));

    let _ = std::fs::remove_dir_all(&root);
}

// ----------------------------------------------------------------- verify

fn fake_shortcuts(dir: &Path, desktop: &Path, start_menu: &Path) {
    std::fs::create_dir_all(start_menu.join("VerifyApp")).expect("sm dir");
    std::fs::write(start_menu.join("VerifyApp").join("VerifyApp.lnk"), b"lnk").expect("sm lnk");
    std::fs::write(
        start_menu.join("VerifyApp").join("Uninstall VerifyApp.lnk"),
        b"lnk",
    )
    .expect("sm lnk2");
    std::fs::create_dir_all(desktop).expect("desk dir");
    std::fs::write(desktop.join("VerifyApp.lnk"), b"lnk").expect("desk lnk");
    let _ = dir;
}

#[test]
fn verify_passes_on_a_fresh_install_and_fails_on_tampering() {
    let root = workspace("verify");
    let dir = root.join("app");
    let mut reg = MemoryRegistry::new();
    let cfg = cfg_with_version("2.0");
    install(&cfg, &dir, &mut reg, false).expect("install");

    let desktop = root.join("Desktop");
    let start_menu = root.join("Start Menu");
    fake_shortcuts(&dir, &desktop, &start_menu);

    let entries = crimsoninstall::unpack_archive(&blob()).expect("unpack");
    let report = verify::verify_install(
        &dir,
        &cfg,
        Some(&entries),
        Some(&reg),
        Some(&desktop),
        Some(&start_menu),
    );
    assert!(report.ok(), "report: {:#?}", report.checks);
    assert_eq!(report.failed, 0);
    assert!(report.skipped == 0, "report: {:#?}", report.checks);
    let json = verify::report_json(&report);
    assert!(json.contains("\"ok\": true"), "json: {json}");

    // No payload reference: files are only checked for presence
    // (folders for shortcuts/registry are unknown -> skipped, not failed).
    let report = verify::verify_install(&dir, &cfg, None, Some(&reg), None, None);
    assert!(
        !report.checks.iter().any(|c| !c.ok),
        "report: {:#?}",
        report.checks
    );
    assert!(report.skipped > 0, "report: {:#?}", report.checks);

    // Corrupt a payload file -> that file's check fails.
    let mut f = std::fs::OpenOptions::new()
        .append(true)
        .open(dir.join("data/note.txt"))
        .expect("open");
    f.write_all(b" tampered").expect("append");
    drop(f);
    let report = verify::verify_install(
        &dir,
        &cfg,
        Some(&entries),
        Some(&reg),
        Some(&desktop),
        Some(&start_menu),
    );
    assert!(!report.ok());
    assert!(
        report
            .checks
            .iter()
            .any(|c| !c.ok && c.detail.contains("note.txt")),
        "report: {:#?}",
        report.checks
    );

    // Remove a file -> missing.
    std::fs::remove_file(dir.join("VerifyApp.bat")).expect("remove");
    let report = verify::verify_install(
        &dir,
        &cfg,
        Some(&entries),
        Some(&reg),
        Some(&desktop),
        Some(&start_menu),
    );
    assert!(report
        .checks
        .iter()
        .any(|c| !c.ok && c.detail.contains("missing")));

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn verify_fails_on_missing_record_and_bad_registry_state() {
    let root = workspace("verify2");
    let dir = root.join("nowhere");
    let cfg = cfg_with_version("2.0");
    // Nonexistent dir: single failed check, early return.
    let report = verify::verify_install(&dir, &cfg, None, None, None, None);
    assert!(!report.ok());
    assert_eq!(report.checks.len(), 1);

    // A foreign install.json (different program) fails the identity check.
    let other = root.join("other");
    std::fs::create_dir_all(&other).expect("mkdir");
    std::fs::write(
        other.join("install.json"),
        r#"{"program_name": "SomeoneElse"}"#,
    )
    .expect("foreign record");
    let report = verify::verify_install(&other, &cfg, None, None, None, None);
    assert!(report
        .checks
        .iter()
        .any(|c| !c.ok && c.name == "install-json"));

    // Missing uninstall registry state with a real record.
    let cfg_assoc = parse_config(ASSOC_CFG).expect("parse");
    let dir = root.join("app");
    std::fs::create_dir_all(&dir).expect("mkdir");
    std::fs::write(
        dir.join("install.json"),
        r#"{
  "program_name": "VerifyApp",
  "version": "2.0",
  "exe_name": "VerifyApp.bat",
  "scope": "user",
  "install_dir": "C:/Apps/VerifyApp",
  "autostart": true,
  "desktop_shortcut": false,
  "start_menu_shortcut": false,
  "files": [],
  "extra_shortcuts": [],
  "associations": [{"extension": ".sax", "prog_id": "VerifyApp.Sax", "previous_default": null, "created_progid": true, "previous_shell_default": null, "verbs": []}]
}
"#,
    )
    .expect("record");
    let reg = MemoryRegistry::new();
    let report = verify::verify_install(&dir, &cfg_assoc, None, Some(&reg), None, None);
    let failed: Vec<&verify::VerifyCheck> = report.checks.iter().filter(|c| !c.ok).collect();
    assert!(failed.iter().any(|c| c.detail.contains("uninstall key")));
    assert!(failed.iter().any(|c| c.detail.contains("Run entry")));
    assert!(failed
        .iter()
        .any(|c| c.name == "association" && c.detail.contains(".sax")));

    let _ = std::fs::remove_dir_all(&root);
}

// -------------------------------------------------------------- small wins

#[test]
fn hash_cli_formats_and_errors() {
    let root = workspace("hash");
    let a = root.join("a.txt");
    std::fs::write(&a, b"hello").expect("write");
    let b = root.join("b.txt");
    std::fs::write(&b, b"world").expect("write");

    let path_str = |p: &Path| p.to_string_lossy().into_owned();
    let (code, out) = crimsoninstall::cli::run_hash_cli(&[path_str(&a)]);
    assert_eq!(code, EXIT_OK, "out: {out}");
    assert_eq!(
        out,
        format!(
            "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824  {}\n",
            path_str(&a)
        ),
        "out: {out}"
    );
    let (code, out2) = crimsoninstall::cli::run_hash_cli(&[path_str(&a), path_str(&b)]);
    assert_eq!(code, EXIT_OK);
    assert_eq!(out2.lines().count(), 2);
    let (code, out_json) = crimsoninstall::cli::run_hash_cli(&[path_str(&a), "--json".to_string()]);
    assert_eq!(code, EXIT_OK);
    assert!(out_json.contains("\"ok\":true"), "json: {out_json}");
    assert!(out_json.contains("\"sha256\":\""), "json: {out_json}");

    // No files -> usage; missing file -> io error naming the file.
    assert_eq!(crimsoninstall::cli::run_hash_cli(&[]).0, EXIT_USAGE);
    let missing = root.join("missing.txt");
    let (code, out) = crimsoninstall::cli::run_hash_cli(&[path_str(&missing)]);
    assert_eq!(code, EXIT_IO);
    assert!(out.contains("missing.txt"), "out: {out}");

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn log_copies_into_install_dir() {
    let root = workspace("logcopy");
    let dir = root.join("app");
    std::fs::create_dir_all(&dir).expect("mkdir");
    let mut log = InstallLog::new(None);
    log.line("line one");
    log.line("line two");
    let dest = copy_log_to_install_dir(&log, &dir).expect("copy");
    assert_eq!(dest, dir.join("install.log"));
    let text = std::fs::read_to_string(&dest).expect("read");
    assert_eq!(text, "line one\nline two");
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn long_path_warning_only_past_260() {
    let cfg = parse_config(CFG).expect("parse");
    let shallow = InstallOptions {
        custom_dir: Some(PathBuf::from("C:/Apps/VerifyApp")),
        ..InstallOptions::default()
    };
    let plan: InstallPlan =
        build_install_plan(&cfg, &shallow, &blob(), Path::new("/l"), Path::new("/pf"))
            .expect("plan");
    assert!(long_path_warnings(&plan).is_empty());

    let deep_root = workspace("longpath");
    let deep = deep_root.join("d".repeat(300));
    let deep_opts = InstallOptions {
        custom_dir: Some(deep.clone()),
        ..InstallOptions::default()
    };
    let plan: InstallPlan =
        build_install_plan(&cfg, &deep_opts, &blob(), Path::new("/l"), Path::new("/pf"))
            .expect("plan");
    let warnings = long_path_warnings(&plan);
    assert_eq!(warnings.len(), 1, "warnings: {warnings:?}");
    assert!(warnings[0].contains("260"), "warnings: {warnings:?}");
    assert!(
        warnings[0].contains("VerifyApp.bat"),
        "warnings: {warnings:?}"
    );
    let _ = std::fs::remove_dir_all(&deep_root);
}

// --------------------------------------------------- misc plumbing checks

#[test]
fn scope_and_cancel_plumbing_still_works() {
    // A system-scope record parses with scope "system"; a cancelled
    // context aborts with the documented error.
    let root = workspace("plumbing");
    let dir = root.join("app");
    let mut reg = MemoryRegistry::new();
    let cfg = cfg_with_version("2.0");
    let opts = InstallOptions {
        custom_dir: Some(dir.clone()),
        scope: Scope::System,
        ..InstallOptions::default()
    };
    let stub = self_exe(&root);
    let mut log = InstallLog::new(None);
    let cancel = Arc::new(AtomicBool::new(true));
    let err = perform_install_full(
        &cfg,
        &opts,
        &blob(),
        Path::new("/unused/local"),
        Path::new("/unused/pf"),
        &stub,
        InstallCtx {
            registry: Some(&mut reg),
            cancel: Some(&cancel),
            ..InstallCtx::default()
        },
        &mut log,
    )
    .expect_err("cancelled");
    assert_eq!(err.to_string(), "installation cancelled");
    let _ = std::fs::remove_dir_all(&root);
}
