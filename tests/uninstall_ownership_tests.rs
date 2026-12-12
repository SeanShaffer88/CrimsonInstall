//! A normal uninstall removes the installed payload, not the selected folder.
use crimsoninstall::install::{
    perform_install_full, perform_uninstall_store, InstallCtx, InstallLog, InstallOptions,
};
use crimsoninstall::{pack_archive, parse_config, InstallerConfig, MemoryRegistry, Scope};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

struct Fixture {
    base: PathBuf,
    target: PathBuf,
    cfg: InstallerConfig,
}

impl Fixture {
    fn new() -> Self {
        static COUNT: AtomicU64 = AtomicU64::new(0);
        let id = COUNT.fetch_add(1, Ordering::Relaxed);
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let base =
            std::env::temp_dir().join(format!("crimson-owned-{}-{now}-{id}", std::process::id()));
        fs::create_dir(&base).unwrap();
        let base = fs::canonicalize(base).unwrap();
        Self {
            target: base.join("Setup copy"),
            base,
            cfg: parse_config("program_name = \"Crimson Ownership Fixture\"\nexe_name = \"Fixture.exe\"\nversion = \"1.2.3\"\n").unwrap(),
        }
    }

    fn install(&self, files: &[(&str, &[u8])]) {
        let archive = pack_archive(
            &files
                .iter()
                .map(|(name, data)| (name.to_string(), data.to_vec()))
                .collect::<Vec<_>>(),
        );
        let stub = self.base.join("stub.exe");
        fs::write(&stub, b"fixture stub").unwrap();
        let opts = InstallOptions {
            custom_dir: Some(self.target.clone()),
            desktop_shortcut: false,
            start_menu_shortcut: false,
            ..InstallOptions::default()
        };
        perform_install_full(
            &self.cfg,
            &opts,
            &archive,
            &self.base,
            &self.base,
            &stub,
            InstallCtx {
                registry: Some(&mut MemoryRegistry::new()),
                ..InstallCtx::default()
            },
            &mut InstallLog::new(None),
        )
        .unwrap();
    }

    fn uninstall(&self, selected: &Path) -> std::io::Result<PathBuf> {
        perform_uninstall_store(
            &self.cfg,
            Scope::User,
            &self.base,
            &self.base,
            Some(selected),
            false,
            &mut InstallLog::new(None),
            Some(&mut MemoryRegistry::new()),
        )
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.base);
    }
}

#[test]
fn untracked_files_in_the_root_and_shared_subdirectory_survive() {
    let f = Fixture::new();
    f.install(&[
        ("Fixture.exe", b"installed"),
        ("assets/example data.bin", b"installed"),
        ("owned/child/file.bin", b"installed"),
    ]);
    fs::write(f.target.join("User marker.txt"), b"keep root").unwrap();
    fs::write(f.target.join("assets/keep.txt"), b"keep nested").unwrap();
    fs::write(f.target.join("install.log"), b"untracked file").unwrap();
    fs::create_dir(f.target.join("unowned empty folder")).unwrap();
    // A genuine install may keep retry state after an interrupted removal.
    fs::remove_file(f.target.join("owned/child/file.bin")).unwrap();

    f.uninstall(&f.target).unwrap();
    for (path, data) in [
        ("User marker.txt", &b"keep root"[..]),
        ("assets/keep.txt", &b"keep nested"[..]),
        ("install.log", &b"untracked file"[..]),
    ] {
        assert_eq!(fs::read(f.target.join(path)).unwrap(), data);
    }
    for path in [
        "Fixture.exe",
        "install.json",
        "Uninstall.exe",
        ".crimson-lock",
        "assets/example data.bin",
        "owned",
    ] {
        assert!(!f.target.join(path).exists(), "still present: {path}");
    }
    assert!(f.target.join("unowned empty folder").is_dir());
}

#[test]
fn a_truncated_or_foreign_record_and_a_missing_record_all_refuse() {
    let f = Fixture::new();
    f.install(&[("Fixture.exe", b"installed")]);
    let record = f.target.join("install.json");
    let original = fs::read_to_string(&record).unwrap();
    for broken in [
        original.replace("\"Fixture.exe\"],", "\"Fixture.exe\",],"),
        original.replace("\"Fixture.exe\"],", "\"Fixture.exe\"] garbage,"),
        original.replace("Crimson Ownership Fixture", "Foreign"),
    ] {
        assert_ne!(original, broken);
        fs::write(&record, broken).unwrap();
        assert!(f.uninstall(&f.target).is_err());
        assert_eq!(
            fs::read(f.target.join("Fixture.exe")).unwrap(),
            b"installed"
        );
        assert!(!f.target.join(".crimson-lock").exists());
    }
    fs::remove_file(&record).unwrap();
    assert!(f.uninstall(&f.target).is_err());
    assert_eq!(
        fs::read(f.target.join("Fixture.exe")).unwrap(),
        b"installed"
    );
}

#[test]
fn a_record_copied_to_another_folder_does_not_claim_its_files() {
    let f = Fixture::new();
    f.install(&[("Fixture.exe", b"installed")]);
    let other = f.base.join("Unrelated");
    fs::create_dir(&other).unwrap();
    fs::write(other.join("Fixture.exe"), b"not owned").unwrap();
    fs::copy(f.target.join("install.json"), other.join("install.json")).unwrap();

    assert!(f.uninstall(&other).is_err());
    assert_eq!(fs::read(other.join("Fixture.exe")).unwrap(), b"not owned");
    assert_eq!(
        fs::read(f.target.join("Fixture.exe")).unwrap(),
        b"installed"
    );
}

#[cfg(windows)]
#[test]
fn locked_installed_file_does_not_report_success_or_discard_its_record() {
    use std::os::windows::fs::OpenOptionsExt;
    let f = Fixture::new();
    f.install(&[("Fixture.exe", b"installed")]);
    let exe = f.target.join("Fixture.exe");
    let file = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&exe)
        .unwrap();
    assert!(f.uninstall(&f.target).is_err());
    assert!(exe.is_file());
    assert!(f.target.join("install.json").is_file());
    assert!(!f.target.join(".crimson-lock").exists());
    drop(file);
    f.uninstall(&f.target).unwrap();
    assert!(!exe.exists());
    assert!(!f.target.exists());
}

#[test]
fn no_removal_through_a_link_or_junction_in_the_installed_tree() {
    let f = Fixture::new();
    f.install(&[
        ("Fixture.exe", b"installed"),
        ("assets/plugin.bin", b"installed"),
    ]);
    let original = f.target.join("assets");
    let moved = f.target.join("ordinary renamed folder");
    fs::rename(&original, &moved).unwrap();
    let separate = f.base.join("Unrelated");
    fs::create_dir(&separate).unwrap();
    fs::write(separate.join("plugin.bin"), b"not owned").unwrap();
    #[cfg(windows)]
    {
        let out = std::process::Command::new("cmd.exe")
            .args(["/d", "/c", "mklink", "/J"])
            .arg(&original)
            .arg(&separate)
            .output()
            .unwrap();
        assert!(out.status.success(), "the NTFS fixture needs a junction");
    }
    #[cfg(unix)]
    std::os::unix::fs::symlink(&separate, &original).unwrap();

    assert!(f.uninstall(&f.target).is_err());
    assert_eq!(fs::read(separate.join("plugin.bin")).unwrap(), b"not owned");
    assert_eq!(
        fs::read(f.target.join("Fixture.exe")).unwrap(),
        b"installed"
    );
    assert!(f.target.join("install.json").exists());
    assert!(!f.target.join(".crimson-lock").exists());
    #[cfg(windows)]
    fs::remove_dir(&original).unwrap();
    #[cfg(unix)]
    fs::remove_file(&original).unwrap();
}
