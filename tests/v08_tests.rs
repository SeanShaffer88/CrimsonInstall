//! v0.8.0 work-in-progress features: the `--repair` mode (re-extract the
//! payload over an existing install of ours without the uninstall
//! round-trip) and its CLI surface.

use crimsoninstall::install::{perform_install_full, InstallCtx, InstallLog, InstallOptions};
use crimsoninstall::pack_archive;
use crimsoninstall::{parse_config, parse_install_json, MemoryRegistry};
use std::path::{Path, PathBuf};

const CFG: &str = r#"
program_name = "RepairApp"
version = "2.0"
exe_name = "RepairApp.bat"
publisher = "Sean Shaffer"
"#;

fn blob() -> Vec<u8> {
    pack_archive(&[
        ("RepairApp.bat".to_string(), b"@echo repair".to_vec()),
        ("data/note.txt".to_string(), b"note".to_vec()),
    ])
}

fn cfg_with_version(version: &str) -> crimsoninstall::InstallerConfig {
    let text = CFG.replace("2.0", version);
    parse_config(&text).expect("parse")
}

fn workspace(tag: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!("ci-v08-{tag}-{}", std::process::id()));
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
    root: &Path,
) -> std::io::Result<crimsoninstall::install::InstallReport> {
    run(cfg, dir, registry, root, false)
}

fn run(
    cfg: &crimsoninstall::InstallerConfig,
    dir: &Path,
    registry: &mut MemoryRegistry,
    root: &Path,
    repair: bool,
) -> std::io::Result<crimsoninstall::install::InstallReport> {
    let opts = InstallOptions {
        custom_dir: Some(dir.to_path_buf()),
        ..InstallOptions::default()
    };
    // The stub lives next to (never inside) the install dir, so the
    // collision guard only ever sees our own previous install.
    let stub = self_exe(root);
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
            repair,
            ..InstallCtx::default()
        },
        &mut log,
    )
}

// ------------------------------------------------------------- repair mode

#[test]
fn repair_restores_tampered_payload_files() {
    let root = workspace("restore");
    let dir = root.join("app");
    let cfg = cfg_with_version("2.0");
    let mut reg = MemoryRegistry::new();
    install(&cfg, &dir, &mut reg, &root).expect("install");

    std::fs::write(dir.join("RepairApp.bat"), b"tampered").expect("tamper");
    std::fs::remove_file(dir.join("data/note.txt")).expect("remove");

    run(&cfg, &dir, &mut reg, &root, true).expect("repair");
    assert_eq!(
        std::fs::read(dir.join("RepairApp.bat")).expect("read"),
        b"@echo repair".to_vec()
    );
    assert_eq!(
        std::fs::read(dir.join("data/note.txt")).expect("read"),
        b"note".to_vec()
    );
    let record =
        parse_install_json(&std::fs::read_to_string(dir.join("install.json")).expect("read"))
            .expect("parse");
    assert_eq!(record.version.as_deref(), Some("2.0"));

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn repair_skips_downgrade_guard() {
    let root = workspace("downgrade");
    let dir = root.join("app");
    let mut reg = MemoryRegistry::new();
    install(&cfg_with_version("2.0"), &dir, &mut reg, &root).expect("install");

    // Without repair the older installer is refused (v0.7.0 guard).
    let err =
        install(&cfg_with_version("1.0"), &dir, &mut reg, &root).expect_err("downgrade must fail");
    assert!(err.to_string().contains("downgrade refused"));

    // With repair the same older payload is restored as-is.
    run(&cfg_with_version("1.0"), &dir, &mut reg, &root, true).expect("repair");

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn repair_on_fresh_target_behaves_like_install() {
    let root = workspace("fresh");
    let dir = root.join("app");
    let mut reg = MemoryRegistry::new();
    let cfg = cfg_with_version("2.0");
    run(&cfg, &dir, &mut reg, &root, true).expect("repair on fresh target");
    assert_eq!(
        std::fs::read(dir.join("RepairApp.bat")).expect("read"),
        b"@echo repair".to_vec()
    );
    assert!(dir.join("install.json").exists());
    assert!(dir.join("Uninstall.exe").exists());
    assert!(reg.has_values_under(
        "HKCU",
        "Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\RepairApp"
    ));

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn repair_still_refuses_foreign_target() {
    let root = workspace("foreign");
    let dir = root.join("app");
    std::fs::create_dir_all(&dir).expect("mkdir");
    std::fs::write(dir.join("someone-elses.txt"), b"keep out").expect("foreign file");

    let mut reg = MemoryRegistry::new();
    let cfg = cfg_with_version("2.0");
    let err = run(&cfg, &dir, &mut reg, &root, true).expect_err("foreign target");
    assert!(err.to_string().contains("not created by this installer"));
    assert!(dir.join("someone-elses.txt").exists());

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn repair_keeps_uninstall_registry_entry() {
    let root = workspace("uninkey");
    let dir = root.join("app");
    let mut reg = MemoryRegistry::new();
    let cfg = cfg_with_version("2.0");
    install(&cfg, &dir, &mut reg, &root).expect("install");
    let key = "Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\RepairApp";
    assert!(reg.has_values_under("HKCU", key));
    run(&cfg, &dir, &mut reg, &root, true).expect("repair");
    assert!(reg.has_values_under("HKCU", key));

    let _ = std::fs::remove_dir_all(&root);
}

// --------------------------------------------------------------- CLI flag

#[test]
fn cli_parses_repair_flag() {
    use crimsoninstall::cli::{parse_args, Action};
    let cli = parse_args(&["--repair".to_string(), "--silent".to_string()]).expect("parse");
    assert!(cli.repair);
    assert_eq!(cli.action, Action::Install);

    let plain = parse_args(&["--install".to_string()]).expect("parse");
    assert!(!plain.repair);
}
