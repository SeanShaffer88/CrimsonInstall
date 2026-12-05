//! Transactional-uninstall journal tests: RegistryJournal records the
//! inverse of every registry mutation (set/delete/tree-delete) and
//! run_with_registry_rollback restores the prior state when the uninstall
//! steps fail midway.

use crimsoninstall::install::{
    perform_install_full, perform_uninstall_store, InstallCtx, InstallLog, InstallOptions,
};
use crimsoninstall::{
    pack_archive, parse_config, run_with_registry_rollback, MemoryRegistry, RegValue,
    RegistryJournal, RegistryStore, Scope,
};
use std::io;
use std::path::{Path, PathBuf};

fn tmp(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("ci-journal-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).expect("tmp");
    d
}

const ASSOC_CFG: &str = r#"
program_name = "SecondApp"
version = "2.5"
exe_name = "SecondApp.bat"
publisher = "Sean Shaffer"
[[file_association]]
extension = ".sax"
"#;

fn blob() -> Vec<u8> {
    pack_archive(&[("SecondApp.bat".to_string(), b"@echo second".to_vec())])
}

#[test]
fn journal_set_value_restores_old_and_absent() {
    let mut store = MemoryRegistry::new();
    store.set_value("HKCU", "K", "a", &RegValue::Sz("old".to_string()));
    {
        let mut j = RegistryJournal::new(&mut store);
        j.set_value("HKCU", "K", "a", &RegValue::Sz("new".to_string()));
        j.set_value("HKCU", "K", "b", &RegValue::Sz("fresh".to_string()));
        assert_eq!(j.get_sz("HKCU", "K", "a").as_deref(), Some("new"));
        j.restore();
    }
    assert_eq!(store.get_sz("HKCU", "K", "a").as_deref(), Some("old"));
    assert_eq!(store.get_sz("HKCU", "K", "b"), None);
}

#[test]
fn journal_delete_value_restores_old() {
    let mut store = MemoryRegistry::new();
    store.set_value("HKCU", "K", "a", &RegValue::Sz("keep".to_string()));
    {
        let mut j = RegistryJournal::new(&mut store);
        j.delete_value("HKCU", "K", "a");
        assert_eq!(j.get_sz("HKCU", "K", "a"), None);
        j.restore();
    }
    assert_eq!(store.get_sz("HKCU", "K", "a").as_deref(), Some("keep"));
}

#[test]
fn journal_delete_tree_restores_nested_values() {
    let mut store = MemoryRegistry::new();
    store.set_value("HKCU", "Root\\Sub", "v1", &RegValue::Sz("one".to_string()));
    store.set_value("HKCU", "Root\\Sub\\Deep", "v2", &RegValue::Dword(7));
    store.set_value("HKCU", "Root", "top", &RegValue::Sz("t".to_string()));
    {
        let mut j = RegistryJournal::new(&mut store);
        j.delete_tree("HKCU", "Root");
        assert!(!j.key_exists("HKCU", "Root"));
        j.restore();
    }
    assert_eq!(store.get_sz("HKCU", "Root", "top").as_deref(), Some("t"));
    assert_eq!(
        store.get_sz("HKCU", "Root\\Sub", "v1").as_deref(),
        Some("one")
    );
    assert_eq!(
        store.get_value("HKCU", "Root\\Sub\\Deep", "v2"),
        Some(RegValue::Dword(7))
    );
}

#[test]
fn rollback_helper_restores_on_failure_and_passes_on_success() {
    // Failure: mutations are undone.
    let mut store = MemoryRegistry::new();
    store.set_value("HKCU", "K", "a", &RegValue::Sz("orig".to_string()));
    let r = run_with_registry_rollback(&mut store, |s| {
        s.set_value("HKCU", "K", "a", &RegValue::Sz("changed".to_string()));
        s.delete_tree("HKCU", "K");
        Err(io::Error::other("boom"))
    });
    assert!(r.is_err());
    assert_eq!(store.get_sz("HKCU", "K", "a").as_deref(), Some("orig"));
    // Success: mutations stand.
    let r = run_with_registry_rollback(&mut store, |s| {
        s.set_value("HKCU", "K", "a", &RegValue::Sz("changed".to_string()));
        Ok(())
    });
    assert!(r.is_ok());
    assert_eq!(store.get_sz("HKCU", "K", "a").as_deref(), Some("changed"));
}

#[test]
fn uninstall_through_journal_removes_associations() {
    // End-to-end: install with associations against the memory registry,
    // then uninstall (the uninstall path journals the store internally)
    // and confirm the association registry writes are gone.
    let root = tmp("e2e");
    let target = root.join("target");
    let cfg = parse_config(ASSOC_CFG).expect("parse");
    let mut store = MemoryRegistry::new();
    let opts = InstallOptions {
        custom_dir: Some(target.clone()),
        ..InstallOptions::default()
    };
    {
        let mut log = InstallLog::new(None);
        perform_install_full(
            &cfg,
            &opts,
            &blob(),
            &root.join("local"),
            &root.join("pf"),
            Path::new("/nonexistent/stub.exe"),
            InstallCtx {
                registry: Some(&mut store),
                ..InstallCtx::default()
            },
            &mut log,
        )
        .expect("install");
    }
    let pid_key = "Software\\Classes\\SecondApp.Sax";
    assert!(store.key_exists("HKCU", pid_key));
    {
        let mut log = InstallLog::new(None);
        perform_uninstall_store(
            &cfg,
            Scope::User,
            &root.join("local"),
            &root.join("pf"),
            Some(&target),
            false,
            &mut log,
            Some(&mut store),
        )
        .expect("uninstall");
    }
    assert!(!store.key_exists("HKCU", pid_key));
    assert!(!target.join("install.json").exists(), "install dir swept");
}
