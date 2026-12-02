//! v0.4.0 file-association tests: parser + defaults + validation,
//! plan registry writes for both scopes, install/uninstall
//! post-conditions against the in-memory registry model (previous
//! default captured + restored, ProgId care rules, upgrade
//! carry-forward), and pack-mode coverage with an inline fixture.

use crimsoninstall::bundle::{build_packed, run_bundle_cli, source_from_bytes, EXIT_OK};
use crimsoninstall::install::{
    perform_install_full, perform_uninstall_store, InstallCtx, InstallLog, InstallOptions,
};
use crimsoninstall::{
    build_install_plan, classes_ext_key, classes_progid_key, install_plan_json, pack_archive,
    parse_config, parse_install_json, MemoryRegistry, RegValue, RegistryStore, Scope,
};
use std::path::{Path, PathBuf};

fn tmp(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("ci-v04-{tag}-{}", std::process::id()));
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
    pack_archive(&[
        ("SecondApp.bat".to_string(), b"@echo second".to_vec()),
        ("data/note.txt".to_string(), b"note".to_vec()),
    ])
}

// ---------------------------------------------------------------- parser

#[test]
fn assoc_parser_defaults_and_normalization() {
    let cfg = parse_config(ASSOC_CFG).expect("parse");
    assert_eq!(cfg.file_associations.len(), 1);
    let a = &cfg.file_associations[0];
    assert_eq!(a.extension, ".sax");
    assert_eq!(a.prog_id, "SecondApp.Sax");
    assert_eq!(a.description, "SecondApp File");
    assert_eq!(a.target, "SecondApp.bat");
    assert_eq!(a.icon, "SecondApp.bat,0");
    assert_eq!(a.command_args, "\"%1\"");

    // Normalization: missing dot added, case folded.
    let cfg = parse_config(
        "program_name = \"P\"\nexe_name = \"p.exe\"\n[[file_association]]\nextension = \"SAX\"\n",
    )
    .expect("parse");
    assert_eq!(cfg.file_associations[0].extension, ".sax");
    let cfg = parse_config(
        "program_name = \"P\"\nexe_name = \"p.exe\"\n[[file_association]]\nextension = \".Md\"\n",
    )
    .expect("parse");
    assert_eq!(cfg.file_associations[0].extension, ".md");
    assert_eq!(cfg.file_associations[0].prog_id, "P.Md");
}

#[test]
fn assoc_parser_explicit_fields() {
    let cfg = parse_config(
        r#"
program_name = "Doc Tool"
exe_name = "DocTool.exe"
[[file_association]]
extension = ".docx2"
prog_id = "Acme.Doc"
description = "Acme Document"
target = "tools/DocOpen.exe"
icon = "icons/doc.ico,2"
command_args = "--open \"%1\""
"#,
    )
    .expect("parse");
    let a = &cfg.file_associations[0];
    assert_eq!(a.extension, ".docx2");
    assert_eq!(a.prog_id, "Acme.Doc");
    assert_eq!(a.description, "Acme Document");
    assert_eq!(a.target, "tools/DocOpen.exe");
    assert_eq!(a.icon, "icons/doc.ico,2");
    assert_eq!(a.command_args, "--open \"%1\"");
}

#[test]
fn assoc_parser_rejects_bad_input() {
    let base = |ext: &str| {
        format!(
            "program_name = \"P\"\nexe_name = \"p.exe\"\n[[file_association]]\nextension = \"{ext}\"\n"
        )
    };
    for bad in ["", ".", ".a b", ".a/b", ".tar.gz", ".sax!"] {
        assert!(parse_config(&base(bad)).is_err(), "ext {bad:?} must fail");
    }
    // Missing extension entirely.
    assert!(parse_config(
        "program_name = \"P\"\nexe_name = \"p.exe\"\n[[file_association]]\nprog_id = \"X.Y\"\n"
    )
    .is_err());
    // Duplicate extension (after normalization) is an error.
    let dup = "program_name = \"P\"\nexe_name = \"p.exe\"\n[[file_association]]\nextension = \".sax\"\n[[file_association]]\nextension = \"SAX\"\n";
    let err = parse_config(dup).expect_err("duplicate must fail");
    assert!(err.to_string().contains("duplicate"), "got: {err}");
}

#[test]
fn assoc_serialize_round_trip() {
    let cfg = parse_config(ASSOC_CFG).expect("parse");
    let text = crimsoninstall::bundle::serialize_config(&cfg);
    assert!(text.contains("[[file_association]]"));
    let cfg2 = parse_config(&text).expect("reparse");
    assert_eq!(cfg, cfg2);
}

// ---------------------------------------------------------------- plan

fn plan_for(scope: Scope) -> crimsoninstall::InstallPlan {
    let cfg = parse_config(ASSOC_CFG).expect("parse");
    let opts = InstallOptions {
        scope,
        custom_dir: Some(PathBuf::from("C:/Apps/SecondApp")),
        ..InstallOptions::default()
    };
    build_install_plan(
        &cfg,
        &opts,
        &blob(),
        Path::new("C:/Local"),
        Path::new("C:/PF"),
    )
    .expect("plan")
}

#[test]
fn assoc_plan_writes_both_scopes() {
    for (scope, root) in [(Scope::User, "HKCU"), (Scope::System, "HKLM")] {
        let plan = plan_for(scope);
        assert_eq!(plan.associations.len(), 1);
        let a = &plan.associations[0];
        assert_eq!(a.target, "C:/Apps/SecondApp\\SecondApp.bat");
        assert_eq!(a.icon, "C:/Apps/SecondApp\\SecondApp.bat,0");
        assert_eq!(a.command, "\"C:/Apps/SecondApp\\SecondApp.bat\" \"%1\"");
        let find = |key: &str, name: &str| {
            plan.registry
                .iter()
                .find(|r| r.key == key && r.name == name)
                .unwrap_or_else(|| panic!("missing write {key} [{name}]"))
        };
        let ext = classes_ext_key(".sax");
        let pid = classes_progid_key("SecondApp.Sax");
        let w = find(&ext, "");
        assert_eq!(w.root, root);
        assert_eq!(w.value, RegValue::Sz("SecondApp.Sax".to_string()));
        let w = find(&format!("{ext}\\OpenWithProgids"), "SecondApp.Sax");
        assert_eq!(w.value, RegValue::Sz(String::new()));
        let w = find(&pid, "");
        assert_eq!(w.value, RegValue::Sz("SecondApp File".to_string()));
        let w = find(&format!("{pid}\\DefaultIcon"), "");
        assert_eq!(
            w.value,
            RegValue::Sz("C:/Apps/SecondApp\\SecondApp.bat,0".to_string())
        );
        let w = find(&format!("{pid}\\shell\\open\\command"), "");
        assert_eq!(
            w.value,
            RegValue::Sz("\"C:/Apps/SecondApp\\SecondApp.bat\" \"%1\"".to_string())
        );
        // The Apps & Features writes keep the same root.
        assert!(plan.registry.iter().all(|r| r.root == root));
        let json = install_plan_json(&plan);
        assert!(json.contains("\"associations\""));
        assert!(json.contains("SecondApp.Sax"));
    }
}

#[test]
fn assoc_plan_rejects_target_not_in_payload() {
    let cfg = parse_config(
        "program_name = \"P\"\nexe_name = \"p.exe\"\n[[file_association]]\nextension = \".sax\"\ntarget = \"Nope.exe\"\n",
    )
    .expect("parse");
    let opts = InstallOptions::default();
    let err = build_install_plan(&cfg, &opts, &blob(), Path::new("C:/L"), Path::new("C:/PF"))
        .expect_err("plan must fail");
    assert!(err.to_string().contains("not in the payload"), "got: {err}");
}

// ------------------------------------------------- install / uninstall

struct Rig {
    root: PathBuf,
    target: PathBuf,
    cfg: crimsoninstall::InstallerConfig,
    store: MemoryRegistry,
}

fn rig(tag: &str) -> Rig {
    let root = tmp(tag);
    let target = root.join("target");
    Rig {
        cfg: parse_config(ASSOC_CFG).expect("parse"),
        target,
        root,
        store: MemoryRegistry::new(),
    }
}

impl Rig {
    fn install(&mut self) {
        let opts = InstallOptions {
            custom_dir: Some(self.target.clone()),
            ..InstallOptions::default()
        };
        let mut log = InstallLog::new(None);
        perform_install_full(
            &self.cfg,
            &opts,
            &blob(),
            &self.root.join("local"),
            &self.root.join("pf"),
            Path::new("/nonexistent/stub.exe"),
            InstallCtx {
                registry: Some(&mut self.store),
                ..InstallCtx::default()
            },
            &mut log,
        )
        .expect("install");
    }
    fn uninstall(&mut self) {
        let mut log = InstallLog::new(None);
        perform_uninstall_store(
            &self.cfg,
            Scope::User,
            &self.root.join("local"),
            &self.root.join("pf"),
            Some(&self.target),
            false,
            &mut log,
            Some(&mut self.store),
        )
        .expect("uninstall");
    }
    fn ext_default(&self) -> Option<String> {
        self.store.get_sz("HKCU", &classes_ext_key(".sax"), "")
    }
    fn recorded(&self) -> crimsoninstall::AssociationRecord {
        let text = std::fs::read_to_string(self.target.join("install.json")).expect("json");
        let rec = parse_install_json(&text).expect("record");
        assert_eq!(rec.associations.len(), 1);
        rec.associations[0].clone()
    }
}

#[test]
fn assoc_install_uninstall_restores_previous_default() {
    let mut r = rig("restore");
    // A previous handler exists; the ProgId key does not.
    r.store.set_value(
        "HKCU",
        &classes_ext_key(".sax"),
        "",
        &RegValue::Sz("Other.Prog".to_string()),
    );
    r.install();
    // Registry model now carries the registration.
    assert_eq!(r.ext_default().as_deref(), Some("SecondApp.Sax"));
    assert_eq!(
        r.store.get_sz(
            "HKCU",
            &format!("{}\\OpenWithProgids", classes_ext_key(".sax")),
            "SecondApp.Sax"
        ),
        Some(String::new())
    );
    let pid = classes_progid_key("SecondApp.Sax");
    assert_eq!(
        r.store.get_sz("HKCU", &pid, "").as_deref(),
        Some("SecondApp File")
    );
    assert!(r
        .store
        .get_sz("HKCU", &format!("{pid}\\shell\\open\\command"), "")
        .map(|c| c.contains("SecondApp.bat"))
        .unwrap_or(false));
    // install.json captured the pre-install state.
    let rec = r.recorded();
    assert_eq!(rec.previous_default.as_deref(), Some("Other.Prog"));
    assert!(rec.created_progid);
    // Uninstall restores + removes.
    r.uninstall();
    assert_eq!(r.ext_default().as_deref(), Some("Other.Prog"));
    assert!(!r.store.key_exists("HKCU", &pid));
    assert!(!r.store.has_values_under("HKCU", &pid));
    assert_eq!(
        r.store.get_sz(
            "HKCU",
            &format!("{}\\OpenWithProgids", classes_ext_key(".sax")),
            "SecondApp.Sax"
        ),
        None
    );
}

#[test]
fn assoc_uninstall_without_previous_default_removes_ours() {
    let mut r = rig("noprev");
    r.install();
    let rec = r.recorded();
    assert_eq!(rec.previous_default, None);
    assert!(rec.created_progid);
    r.uninstall();
    assert_eq!(r.ext_default(), None);
    assert!(!r
        .store
        .key_exists("HKCU", &classes_progid_key("SecondApp.Sax")));
}

#[test]
fn assoc_uninstall_leaves_third_party_default_alone() {
    let mut r = rig("thirdparty");
    r.store.set_value(
        "HKCU",
        &classes_ext_key(".sax"),
        "",
        &RegValue::Sz("Other.Prog".to_string()),
    );
    r.install();
    // Another program claims the default after our install.
    r.store.set_value(
        "HKCU",
        &classes_ext_key(".sax"),
        "",
        &RegValue::Sz("Third.Party".to_string()),
    );
    r.uninstall();
    assert_eq!(r.ext_default().as_deref(), Some("Third.Party"));
    // The ProgId was ours (created by us), so its tree still goes.
    assert!(!r
        .store
        .key_exists("HKCU", &classes_progid_key("SecondApp.Sax")));
}

#[test]
fn assoc_uninstall_keeps_changed_preexisting_progid() {
    let mut r = rig("preprogid");
    let pid = classes_progid_key("SecondApp.Sax");
    // ProgId key pre-exists (another app's), so we did not create it.
    r.store.set_value(
        "HKCU",
        &pid,
        "",
        &RegValue::Sz("Someone Elses File".to_string()),
    );
    r.install();
    let rec = r.recorded();
    assert!(!rec.created_progid);
    // Its content changes after install (someone edits the command).
    r.store.set_value(
        "HKCU",
        &format!("{pid}\\shell\\open\\command"),
        "",
        &RegValue::Sz("\"C:\\Other\\open.exe\" \"%1\"".to_string()),
    );
    r.uninstall();
    // Tree left in place; the OpenWithProgids value is still removed.
    assert!(r.store.key_exists("HKCU", &pid));
    assert_eq!(
        r.store.get_sz(
            "HKCU",
            &format!("{}\\OpenWithProgids", classes_ext_key(".sax")),
            "SecondApp.Sax"
        ),
        None
    );
}

#[test]
fn assoc_upgrade_carries_original_previous_default() {
    let mut r = rig("upgrade");
    r.store.set_value(
        "HKCU",
        &classes_ext_key(".sax"),
        "",
        &RegValue::Sz("Other.Prog".to_string()),
    );
    r.install();
    // Upgrade in place: current default is now OUR ProgId, so the
    // recorded previous default must stay the original one.
    r.install();
    let rec = r.recorded();
    assert_eq!(rec.previous_default.as_deref(), Some("Other.Prog"));
    assert!(rec.created_progid);
    r.uninstall();
    assert_eq!(r.ext_default().as_deref(), Some("Other.Prog"));
}

#[test]
fn assoc_uninstall_plan_lists_associations() {
    let mut r = rig("plantext");
    r.install();
    let plan = crimsoninstall::install::uninstall_plan(
        &r.cfg,
        Scope::User,
        &r.root.join("local"),
        &r.root.join("pf"),
        Some(&r.target),
    );
    assert_eq!(plan.associations.len(), 1);
    let text = crimsoninstall::uninstall_plan_text(&plan);
    assert!(
        text.contains("File association .sax (SecondApp.Sax)"),
        "{text}"
    );
    let json = crimsoninstall::uninstall_plan_json(&plan);
    assert!(json.contains("\"associations\""));
    assert!(json.contains("SecondApp.Sax"));
}

// ---------------------------------------------------------------- pack

#[test]
fn assoc_pack_mode_installs_identically() {
    let cfg = parse_config(ASSOC_CFG).expect("parse");
    let stub: Vec<u8> = (0..2048).map(|i| (i % 251) as u8).collect();
    let entries = vec![
        ("SecondApp.bat".to_string(), b"@echo second".to_vec()),
        ("data/note.txt".to_string(), b"note".to_vec()),
    ];
    let packed = build_packed(&stub, &cfg, "MIT\n", &entries).expect("pack");
    let (cfg2, blob2, _) = source_from_bytes(&packed).expect("source");
    assert_eq!(cfg2.file_associations.len(), 1);
    assert_eq!(cfg2.file_associations[0].prog_id, "SecondApp.Sax");

    // Install from the packed bytes through the normal operations.
    let root = tmp("packinstall");
    let target = root.join("target");
    let mut store = MemoryRegistry::new();
    let opts = InstallOptions {
        custom_dir: Some(target.clone()),
        ..InstallOptions::default()
    };
    let mut log = InstallLog::new(None);
    perform_install_full(
        &cfg2,
        &opts,
        &blob2,
        &root.join("local"),
        &root.join("pf"),
        Path::new("/nonexistent/stub.exe"),
        InstallCtx {
            registry: Some(&mut store),
            ..InstallCtx::default()
        },
        &mut log,
    )
    .expect("install from packed");
    assert_eq!(
        store
            .get_sz("HKCU", &classes_ext_key(".sax"), "")
            .as_deref(),
        Some("SecondApp.Sax")
    );
    let text = std::fs::read_to_string(target.join("install.json")).expect("json");
    assert!(text.contains("\"associations\""));
}

#[test]
fn assoc_pack_rejects_missing_target() {
    let cfg = parse_config(
        "program_name = \"P\"\nexe_name = \"p.exe\"\n[[file_association]]\nextension = \".sax\"\ntarget = \"Nope.exe\"\n",
    )
    .expect("parse");
    let stub: Vec<u8> = vec![7u8; 512];
    let entries = vec![("p.exe".to_string(), b"x".to_vec())];
    let err = build_packed(&stub, &cfg, "MIT\n", &entries).expect_err("pack must fail");
    assert!(err.contains("not in the payload"), "got: {err}");
}

#[test]
fn assoc_pack_cli_validates_against_payload_dir() {
    let root = tmp("packcli");
    let payload = root.join("payload");
    std::fs::create_dir_all(&payload).expect("mkdir");
    std::fs::write(payload.join("SecondApp.bat"), b"@echo second").expect("bat");
    let stub_path = root.join("stub.exe");
    std::fs::write(&stub_path, vec![3u8; 1024]).expect("stub");
    let manifest = root.join("installer.toml");
    let write_manifest = |target: &str| {
        std::fs::write(
            &manifest,
            format!(
                "program_name = \"SecondApp\"\nversion = \"2.5\"\nexe_name = \"SecondApp.bat\"\n[[file_association]]\nextension = \".sax\"\ntarget = \"{target}\"\n"
            ),
        )
        .expect("manifest");
    };
    let args = |out: &Path| {
        vec![
            "pack".to_string(),
            "--manifest".to_string(),
            manifest.to_string_lossy().to_string(),
            "--payload".to_string(),
            payload.to_string_lossy().to_string(),
            "--stub".to_string(),
            stub_path.to_string_lossy().to_string(),
            "--out".to_string(),
            out.to_string_lossy().to_string(),
            // The stub here is not a PE and this test's subject is
            // payload-target validation, not v0.6.0 resource stamping.
            "--no-stamp".to_string(),
        ]
    };
    // Target missing from the payload folder: pack refuses.
    write_manifest("Nope.exe");
    let (code, out_text) = run_bundle_cli(&args(&root.join("bad.exe")));
    assert_ne!(code, EXIT_OK);
    assert!(out_text.contains("not in the payload"), "got: {out_text}");
    // Valid target: pack succeeds.
    write_manifest("SecondApp.bat");
    let (code, _) = run_bundle_cli(&args(&root.join("good.exe")));
    assert_eq!(code, EXIT_OK);
}
