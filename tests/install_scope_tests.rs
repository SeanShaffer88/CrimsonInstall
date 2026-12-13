use crimsoninstall::install::InstallOptions;
use crimsoninstall::install_scope::{check, detect, selection, Selection};
use crimsoninstall::{
    install_json, parse_config, resolve_install_dir, InstallerConfig, MemoryRegistry, RegValue,
    RegistryStore, Scope,
};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

static NEXT: AtomicU64 = AtomicU64::new(0);
const KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\Scope Fixture";

struct Fixture {
    base: PathBuf,
    cfg: InstallerConfig,
    local: PathBuf,
    pf: PathBuf,
    user: PathBuf,
    system: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let base = std::env::temp_dir().join(format!(
            "crimson-scope-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&base).unwrap();
        let cfg = parse_config(
            "program_name = \"Scope Fixture\"\nexe_name = \"fixture.exe\"\nversion = \"1.2.3\"\ninstall_dir_name = \"FixtureDir\"\n",
        ).unwrap();
        let local = base.join("Local");
        let pf = base.join("Program Files");
        let dir = |scope| resolve_install_dir(scope, cfg.dir_name(), &local, &pf, None);
        let (user, system) = (dir(Scope::User), dir(Scope::System));
        Self {
            base,
            cfg,
            local,
            pf,
            user,
            system,
        }
    }

    fn make_record(&self, scope: Scope, dir: &Path) {
        fs::create_dir_all(dir).unwrap();
        fs::write(dir.join(&self.cfg.exe_name), b"owned build").unwrap();
        let opts = InstallOptions {
            scope,
            ..InstallOptions::default()
        };
        fs::write(
            dir.join("install.json"),
            install_json(
                &self.cfg,
                &opts,
                dir,
                std::slice::from_ref(&self.cfg.exe_name),
                &[],
            ),
        )
        .unwrap();
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.base);
    }
}

#[test]
fn fresh_setup_allows_either_scope() {
    let f = Fixture::new();
    let found = detect(&f.cfg, &f.local, &f.pf, None, None);
    assert_eq!(selection(&found, Scope::User, &f.user), Selection::Fresh);
    assert_eq!(
        selection(&found, Scope::System, &f.system),
        Selection::Fresh
    );
}

#[test]
fn either_single_existing_scope_can_update_only_that_folder() {
    for scope in [Scope::User, Scope::System] {
        let f = Fixture::new();
        let dir = if scope == Scope::User {
            &f.user
        } else {
            &f.system
        };
        let other = if scope == Scope::User {
            Scope::System
        } else {
            Scope::User
        };
        f.make_record(scope, dir);
        let found = detect(&f.cfg, &f.local, &f.pf, None, None);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].version.as_deref(), Some("1.2.3"));
        assert_eq!(selection(&found, scope, &dir.join(".")), Selection::Update);
        assert_eq!(selection(&found, other, dir), Selection::UseExisting);
        assert_eq!(
            selection(&found, scope, &f.base.join("Different folder")),
            Selection::UseExisting
        );
    }
}

#[test]
fn legacy_dual_installs_block_without_changing_either_copy() {
    let f = Fixture::new();
    f.make_record(Scope::User, &f.user);
    f.make_record(Scope::System, &f.system);
    let found = detect(&f.cfg, &f.local, &f.pf, None, Some(&f.user));
    assert_eq!(found.len(), 2);
    assert_eq!(selection(&found, Scope::User, &f.user), Selection::Multiple);
    assert_eq!(
        selection(&found, Scope::System, &f.system),
        Selection::Multiple
    );
    for dir in [&f.user, &f.system] {
        assert_eq!(fs::read(dir.join(&f.cfg.exe_name)).unwrap(), b"owned build");
        assert!(dir.join("install.json").is_file());
    }
}

#[test]
fn registered_custom_path_is_deduplicated_and_cannot_be_bypassed_by_another_path() {
    let f = Fixture::new();
    let dir = f.base.join("Game tools").join("Fixture");
    f.make_record(Scope::System, &dir);
    let mut registry = MemoryRegistry::new();
    registry.set_value(
        "HKLM",
        KEY,
        "InstallLocation",
        &RegValue::Sz(dir.to_string_lossy().into_owned()),
    );
    let found = detect(
        &f.cfg,
        &f.local,
        &f.pf,
        Some(&registry),
        Some(&dir.join(".")),
    );
    assert_eq!(found.len(), 1);
    assert_eq!(selection(&found, Scope::System, &dir), Selection::Update);
    assert_eq!(
        selection(&found, Scope::User, &f.base.join("Other").join("Fixture")),
        Selection::UseExisting
    );
    assert_eq!(
        selection(&found, Scope::System, &f.system),
        Selection::UseExisting
    );
}

#[test]
fn a_bare_exe_foreign_record_or_moved_marker_is_not_an_update() {
    let f = Fixture::new();
    fs::create_dir_all(&f.user).unwrap();
    fs::write(f.user.join(&f.cfg.exe_name), b"not an install record").unwrap();
    assert!(detect(&f.cfg, &f.local, &f.pf, None, None).is_empty());

    f.make_record(Scope::System, &f.system);
    fs::copy(f.system.join("install.json"), f.user.join("install.json")).unwrap();
    let found = detect(&f.cfg, &f.local, &f.base.join("Absent"), None, None);
    assert!(found.is_empty());

    let other = InstallerConfig {
        exe_name: "other.exe".into(),
        ..f.cfg.clone()
    };
    let opts = InstallOptions {
        scope: Scope::User,
        ..InstallOptions::default()
    };
    fs::write(
        f.user.join("install.json"),
        install_json(&other, &opts, &f.user, &["other.exe".into()], &[]),
    )
    .unwrap();
    assert!(detect(
        &f.cfg,
        &f.local,
        &f.base.join("Absent"),
        None,
        Some(&f.user)
    )
    .is_empty());
}

#[test]
fn an_oversized_marker_does_not_count_as_an_owned_install() {
    let f = Fixture::new();
    f.make_record(Scope::User, &f.user);
    fs::OpenOptions::new()
        .write(true)
        .open(f.user.join("install.json"))
        .unwrap()
        .set_len(16 * 1024 * 1024 + 1)
        .unwrap();
    assert!(detect(&f.cfg, &f.local, &f.pf, None, None).is_empty());
}

#[cfg(windows)]
#[test]
fn install_engine_refuses_the_other_scope_even_with_force() {
    use crimsoninstall::install::{perform_install_full, InstallCtx, InstallLog};
    use crimsoninstall::pack_archive;

    let f = Fixture::new();
    f.make_record(Scope::User, &f.user);
    let opts = InstallOptions {
        scope: Scope::System,
        ..InstallOptions::default()
    };
    let payload = pack_archive(&[(f.cfg.exe_name.clone(), b"new build".to_vec())]);
    let mut registry = MemoryRegistry::new();
    let error = perform_install_full(
        &f.cfg,
        &opts,
        &payload,
        &f.local,
        &f.pf,
        &f.base.join("test-installer.exe"),
        InstallCtx {
            force: true,
            registry: Some(&mut registry),
            ..InstallCtx::default()
        },
        &mut InstallLog::new(None),
    )
    .unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::AlreadyExists);
    assert!(!f.system.exists());
    assert_eq!(
        fs::read(f.user.join(&f.cfg.exe_name)).unwrap(),
        b"owned build"
    );
    assert!(!registry.has_values_under("HKLM", KEY));
}

const INNO: &str = "{3114132b-886c-4c1f-9e39-8d9cd4fa970d}}_is1";

fn legacy_key(root: &str) -> String {
    format!(r"{root}\{INNO}")
}

fn with_legacy(f: &mut Fixture) {
    f.cfg.legacy_uninstall_keys = format!(" {INNO} ; ");
}

#[test]
fn a_registered_older_installer_copy_blocks_every_scope_until_removed() {
    for (hive, root) in [
        (
            "HKCU",
            r"Software\Microsoft\Windows\CurrentVersion\Uninstall",
        ),
        (
            "HKLM",
            r"Software\Microsoft\Windows\CurrentVersion\Uninstall",
        ),
        (
            "HKLM",
            r"Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall",
        ),
    ] {
        let mut f = Fixture::new();
        with_legacy(&mut f);
        let mut reg = MemoryRegistry::default();
        reg.set_value(
            hive,
            &legacy_key(root),
            "UninstallString",
            &RegValue::Sz("unins000.exe".into()),
        );
        for scope in [Scope::User, Scope::System] {
            let found = check(&f.cfg, &[], Some(&reg), scope, &f.user);
            assert_eq!(found, Selection::Legacy);
            assert!(found.refusal().unwrap().contains("Uninstall"));
        }
    }
}

#[test]
fn unlisted_or_absent_legacy_keys_do_not_block() {
    let mut f = Fixture::new();
    let mut reg = MemoryRegistry::default();
    let key = legacy_key(r"Software\Microsoft\Windows\CurrentVersion\Uninstall");
    reg.set_value("HKCU", &key, "UninstallString", &RegValue::Sz("u".into()));
    // Not listed in the manifest.
    assert_eq!(
        check(&f.cfg, &[], Some(&reg), Scope::User, &f.user),
        Selection::Fresh
    );
    with_legacy(&mut f);
    reg.delete_tree("HKCU", &key);
    assert_eq!(
        check(&f.cfg, &[], Some(&reg), Scope::User, &f.user),
        Selection::Fresh
    );
}

#[test]
fn an_owned_copy_still_updates_beside_a_leftover_legacy_entry() {
    let mut f = Fixture::new();
    with_legacy(&mut f);
    f.make_record(Scope::User, &f.user);
    let mut reg = MemoryRegistry::default();
    reg.set_value(
        "HKCU",
        &legacy_key(r"Software\Microsoft\Windows\CurrentVersion\Uninstall"),
        "UninstallString",
        &RegValue::Sz("u".into()),
    );
    let found = detect(&f.cfg, &f.local, &f.pf, Some(&reg), Some(&f.user));
    assert_eq!(
        check(&f.cfg, &found, Some(&reg), Scope::User, &f.user),
        Selection::Update
    );
}

#[test]
fn legacy_keys_survive_the_bundle_manifest_and_reject_paths() {
    let cfg = parse_config(
        "program_name = \"A\"\nexe_name = \"a.exe\"\nversion = \"1\"\nlegacy_uninstall_keys = \"Old_is1\"\n",
    )
    .unwrap();
    assert_eq!(cfg.legacy_uninstall_keys, "Old_is1");
    assert!(parse_config(
        "program_name = \"A\"\nexe_name = \"a.exe\"\nversion = \"1\"\nlegacy_uninstall_keys = \"a\\\\b\"\n",
    )
    .is_err());
}
