//! v0.5.0 context-verb tests: parser + defaults + validation
//! (unknown extension, reserved "open", duplicates, two defaults),
//! serializer round-trip, plan registry writes for both scopes,
//! install/uninstall post-conditions against the in-memory registry
//! model (verb removal care rules, previous shell-default capture +
//! restore, upgrade carry-forward), and pack-mode coverage.

use crimsoninstall::bundle::{build_packed, source_from_bytes};
use crimsoninstall::install::{
    perform_install_full, perform_uninstall_store, InstallCtx, InstallLog, InstallOptions,
};
use crimsoninstall::{
    build_install_plan, classes_ext_key, classes_progid_key, install_plan_json, pack_archive,
    parse_config, parse_install_json, MemoryRegistry, RegValue, RegistryStore, Scope,
};
use std::path::{Path, PathBuf};

fn tmp(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("ci-v05-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).expect("tmp");
    d
}

const VERB_CFG: &str = r#"
program_name = "SecondApp"
version = "2.5"
exe_name = "SecondApp.bat"
publisher = "Sean Shaffer"
[[file_association]]
extension = ".sax"
[[context_verb]]
extension = ".sax"
name = "edit"
label = "Edit with SecondApp"
command_args = "--edit \"%1\""
"#;

const DEFAULT_VERB_CFG: &str = r#"
program_name = "SecondApp"
version = "2.5"
exe_name = "SecondApp.bat"
publisher = "Sean Shaffer"
[[file_association]]
extension = ".sax"
[[context_verb]]
extension = ".sax"
name = "edit"
label = "Edit with SecondApp"
default = true
"#;

fn blob() -> Vec<u8> {
    pack_archive(&[
        ("SecondApp.bat".to_string(), b"@echo second".to_vec()),
        ("data/note.txt".to_string(), b"note".to_vec()),
    ])
}

fn pid() -> String {
    classes_progid_key("SecondApp.Sax")
}
fn shell_key() -> String {
    format!("{}\\shell", pid())
}
fn verb_key() -> String {
    format!("{}\\edit", shell_key())
}

// ---------------------------------------------------------------- parser

#[test]
fn verb_parser_defaults() {
    let cfg = parse_config(
        "program_name = \"SecondApp\"\nexe_name = \"SecondApp.bat\"\n[[file_association]]\nextension = \".sax\"\n[[context_verb]]\nextension = \".sax\"\nname = \"edit\"\n",
    )
    .expect("parse");
    assert_eq!(cfg.context_verbs.len(), 1);
    let v = &cfg.context_verbs[0];
    assert_eq!(v.extension, ".sax");
    assert_eq!(v.name, "edit");
    assert_eq!(v.label, "Open with SecondApp");
    // Verb target defaults to the ASSOCIATION's target.
    assert_eq!(v.target, "SecondApp.bat");
    assert_eq!(v.icon, "SecondApp.bat,0");
    assert_eq!(v.command_args, "\"%1\"");
    assert!(!v.is_default);
}

#[test]
fn verb_parser_explicit_fields_and_order_independence() {
    // The verb section comes BEFORE the association it attaches to:
    // resolution must still succeed (associations collected first).
    let cfg = parse_config(
        r#"
program_name = "SecondApp"
exe_name = "SecondApp.bat"
[[context_verb]]
extension = "SAX"
name = "edit"
label = "&Edit with SecondApp"
target = "data/note.txt"
icon = "icons/edit.ico,1"
command_args = "--edit \"%1\""
default = true
[[file_association]]
extension = ".sax"
target = "SecondApp.bat"
"#,
    )
    .expect("parse");
    let v = &cfg.context_verbs[0];
    assert_eq!(v.extension, ".sax");
    assert_eq!(v.label, "&Edit with SecondApp"); // stored verbatim
    assert_eq!(v.target, "data/note.txt");
    assert_eq!(v.icon, "icons/edit.ico,1");
    assert_eq!(v.command_args, "--edit \"%1\"");
    assert!(v.is_default);
}

#[test]
fn verb_parser_rejects_bad_input() {
    let head =
        "program_name = \"P\"\nexe_name = \"p.exe\"\n[[file_association]]\nextension = \".sax\"\n";
    // Unknown extension.
    let err = parse_config(&format!(
        "{head}[[context_verb]]\nextension = \".nope\"\nname = \"edit\"\n"
    ))
    .expect_err("unknown extension must fail");
    assert!(err.to_string().contains("no matching"), "got: {err}");
    // Reserved "open", any case.
    for name in ["open", "Open", "OPEN"] {
        assert!(
            parse_config(&format!(
                "{head}[[context_verb]]\nextension = \".sax\"\nname = \"{name}\"\n"
            ))
            .is_err(),
            "reserved name {name} must fail"
        );
    }
    // Missing name / missing extension.
    assert!(parse_config(&format!("{head}[[context_verb]]\nextension = \".sax\"\n")).is_err());
    assert!(parse_config(&format!("{head}[[context_verb]]\nname = \"edit\"\n")).is_err());
    // Duplicate verb name for one extension, case-insensitive.
    let err = parse_config(&format!(
        "{head}[[context_verb]]\nextension = \".sax\"\nname = \"edit\"\n[[context_verb]]\nextension = \".sax\"\nname = \"EDIT\"\n"
    ))
    .expect_err("duplicate verb must fail");
    assert!(err.to_string().contains("duplicate"), "got: {err}");
    // Two defaults for one extension.
    let err = parse_config(&format!(
        "{head}[[context_verb]]\nextension = \".sax\"\nname = \"edit\"\ndefault = true\n[[context_verb]]\nextension = \".sax\"\nname = \"print\"\ndefault = true\n"
    ))
    .expect_err("two defaults must fail");
    assert!(err.to_string().contains("default"), "got: {err}");
    // Bad default boolean.
    assert!(parse_config(&format!(
        "{head}[[context_verb]]\nextension = \".sax\"\nname = \"edit\"\ndefault = \"yes\"\n"
    ))
    .is_err());
}

#[test]
fn verb_parser_two_extensions_ok() {
    let cfg = parse_config(
        r#"
program_name = "P"
exe_name = "p.exe"
[[file_association]]
extension = ".sax"
[[file_association]]
extension = ".md"
[[context_verb]]
extension = ".sax"
name = "edit"
default = true
[[context_verb]]
extension = ".md"
name = "edit"
default = true
"#,
    )
    .expect("parse");
    assert_eq!(cfg.context_verbs.len(), 2);
    assert!(cfg.context_verbs.iter().all(|v| v.is_default));
}

#[test]
fn verb_serialize_round_trip() {
    let cfg = parse_config(DEFAULT_VERB_CFG).expect("parse");
    let text = crimsoninstall::bundle::serialize_config(&cfg);
    assert!(text.contains("[[context_verb]]"));
    let cfg2 = parse_config(&text).expect("reparse");
    assert_eq!(cfg, cfg2);
}

// ---------------------------------------------------------------- plan

fn plan_for(cfg_text: &str, scope: Scope) -> crimsoninstall::InstallPlan {
    let cfg = parse_config(cfg_text).expect("parse");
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
fn verb_plan_writes_both_scopes() {
    for (scope, root) in [(Scope::User, "HKCU"), (Scope::System, "HKLM")] {
        let plan = plan_for(VERB_CFG, scope);
        assert_eq!(plan.associations.len(), 1);
        let a = &plan.associations[0];
        assert_eq!(a.verbs.len(), 1);
        let v = &a.verbs[0];
        assert_eq!(v.name, "edit");
        assert_eq!(v.label, "Edit with SecondApp");
        assert_eq!(v.icon, "C:/Apps/SecondApp\\SecondApp.bat,0");
        assert_eq!(
            v.command,
            "\"C:/Apps/SecondApp\\SecondApp.bat\" --edit \"%1\""
        );
        assert!(!v.is_default);
        let find = |key: &str, name: &str| {
            plan.registry
                .iter()
                .find(|r| r.key == key && r.name == name)
                .unwrap_or_else(|| panic!("missing write {key} [{name}]"))
        };
        let vk = verb_key();
        let w = find(&vk, "");
        assert_eq!(w.root, root);
        assert_eq!(w.value, RegValue::Sz("Edit with SecondApp".to_string()));
        let w = find(&vk, "Icon");
        assert_eq!(
            w.value,
            RegValue::Sz("C:/Apps/SecondApp\\SecondApp.bat,0".to_string())
        );
        let w = find(&format!("{vk}\\command"), "");
        assert_eq!(
            w.value,
            RegValue::Sz("\"C:/Apps/SecondApp\\SecondApp.bat\" --edit \"%1\"".to_string())
        );
        // Not a default verb: no shell default write.
        assert!(!plan
            .registry
            .iter()
            .any(|r| r.key == shell_key() && r.name.is_empty()));
        let json = install_plan_json(&plan);
        assert!(json.contains("\"verbs\""), "{json}");
        assert!(json.contains("\"edit\""));
    }
}

#[test]
fn verb_plan_default_writes_shell_default() {
    let plan = plan_for(DEFAULT_VERB_CFG, Scope::User);
    let w = plan
        .registry
        .iter()
        .find(|r| r.key == shell_key() && r.name.is_empty())
        .expect("shell default write");
    assert_eq!(w.value, RegValue::Sz("edit".to_string()));
    assert!(plan.associations[0].verbs[0].is_default);
    let json = install_plan_json(&plan);
    assert!(json.contains("\"default\":true"), "{json}");
}

#[test]
fn verb_plan_rejects_target_not_in_payload() {
    // The association's own target (the exe_name default) IS in the
    // blob; only the verb's target is missing.
    let cfg = parse_config(
        "program_name = \"P\"\nexe_name = \"SecondApp.bat\"\n[[file_association]]\nextension = \".sax\"\n[[context_verb]]\nextension = \".sax\"\nname = \"edit\"\ntarget = \"Nope.exe\"\n",
    )
    .expect("parse");
    let opts = InstallOptions::default();
    let err = build_install_plan(&cfg, &opts, &blob(), Path::new("C:/L"), Path::new("C:/PF"))
        .expect_err("plan must fail");
    assert!(
        err.to_string().contains("context_verb target"),
        "got: {err}"
    );
}

// ------------------------------------------------- install / uninstall

struct Rig {
    root: PathBuf,
    target: PathBuf,
    cfg: crimsoninstall::InstallerConfig,
    store: MemoryRegistry,
}

fn rig(tag: &str, cfg_text: &str) -> Rig {
    let root = tmp(tag);
    let target = root.join("target");
    Rig {
        cfg: parse_config(cfg_text).expect("parse"),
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
    fn shell_default(&self) -> Option<String> {
        self.store.get_sz("HKCU", &shell_key(), "")
    }
    fn verb_command(&self) -> Option<String> {
        self.store
            .get_sz("HKCU", &format!("{}\\command", verb_key()), "")
    }
    fn recorded(&self) -> crimsoninstall::AssociationRecord {
        let text = std::fs::read_to_string(self.target.join("install.json")).expect("json");
        let rec = parse_install_json(&text).expect("record");
        assert_eq!(rec.associations.len(), 1);
        rec.associations[0].clone()
    }
    /// Keep the ProgId tree alive across uninstall: pre-existing ProgId
    /// whose content no longer matches what install wrote.
    fn make_progid_survive(&mut self) {
        self.store.set_value(
            "HKCU",
            &format!("{}\\DefaultIcon", pid()),
            "",
            &RegValue::Sz("C:\\Other\\icon.ico,0".to_string()),
        );
    }
}

#[test]
fn verb_install_uninstall_round_trip() {
    let mut r = rig("roundtrip", DEFAULT_VERB_CFG);
    r.install();
    // Verb registered: label, Icon, command; shell default = edit.
    assert_eq!(
        r.store.get_sz("HKCU", &verb_key(), "").as_deref(),
        Some("Edit with SecondApp")
    );
    assert_eq!(
        r.store.get_sz("HKCU", &verb_key(), "Icon").as_deref(),
        Some(format!("{}\\SecondApp.bat,0", r.target.display()).as_str())
    );
    assert!(r
        .verb_command()
        .map(|c| c.contains("SecondApp.bat"))
        .unwrap_or(false));
    assert_eq!(r.shell_default().as_deref(), Some("edit"));
    // install.json records the verb.
    let rec = r.recorded();
    assert_eq!(rec.verbs.len(), 1);
    assert_eq!(rec.verbs[0].name, "edit");
    assert!(rec.verbs[0].created);
    assert!(rec.verbs[0].was_default);
    assert_eq!(rec.previous_shell_default, None);
    // Uninstall: ProgId was created by us, so the whole tree goes.
    r.uninstall();
    assert!(!r.store.key_exists("HKCU", &pid()));
    assert!(!r.store.has_values_under("HKCU", &pid()));
    assert_eq!(
        r.store
            .get_sz("HKCU", &classes_ext_key(".sax"), "")
            .as_deref(),
        None
    );
}

#[test]
fn verb_uninstall_restores_previous_shell_default() {
    let mut r = rig("restore", DEFAULT_VERB_CFG);
    // Pre-existing ProgId with shell default "open".
    r.store.set_value(
        "HKCU",
        &pid(),
        "",
        &RegValue::Sz("SecondApp File".to_string()),
    );
    r.store
        .set_value("HKCU", &shell_key(), "", &RegValue::Sz("open".to_string()));
    r.install();
    assert_eq!(r.shell_default().as_deref(), Some("edit"));
    let rec = r.recorded();
    assert_eq!(rec.previous_shell_default.as_deref(), Some("open"));
    assert!(!rec.created_progid);
    r.make_progid_survive();
    r.uninstall();
    // Verb gone, shell default restored, ProgId kept (content changed).
    assert!(!r.store.key_exists("HKCU", &verb_key()));
    assert_eq!(r.shell_default().as_deref(), Some("open"));
    assert!(r.store.key_exists("HKCU", &pid()));
}

#[test]
fn verb_uninstall_without_previous_shell_default_deletes_value() {
    let mut r = rig("noprev", DEFAULT_VERB_CFG);
    // Pre-existing ProgId, but no explicit shell default value.
    r.store.set_value(
        "HKCU",
        &pid(),
        "",
        &RegValue::Sz("SecondApp File".to_string()),
    );
    r.install();
    let rec = r.recorded();
    assert_eq!(rec.previous_shell_default, None);
    r.make_progid_survive();
    r.uninstall();
    assert_eq!(r.shell_default(), None);
    assert!(r.store.key_exists("HKCU", &pid()));
}

#[test]
fn verb_uninstall_leaves_preexisting_verb_with_foreign_command() {
    let mut r = rig("preexisting", VERB_CFG);
    // Another app's verb + ProgId exist before install.
    r.store.set_value(
        "HKCU",
        &format!("{}\\command", verb_key()),
        "",
        &RegValue::Sz("\"C:\\Other\\edit.exe\" \"%1\"".to_string()),
    );
    r.store.set_value(
        "HKCU",
        &pid(),
        "",
        &RegValue::Sz("SecondApp File".to_string()),
    );
    r.install();
    let rec = r.recorded();
    assert!(!rec.verbs[0].created);
    // The owning app re-registers its command after our install.
    r.store.set_value(
        "HKCU",
        &format!("{}\\command", verb_key()),
        "",
        &RegValue::Sz("\"C:\\Other\\edit.exe\" \"%1\"".to_string()),
    );
    r.make_progid_survive();
    r.uninstall();
    // Verb left alone, with the other app's command intact.
    assert!(r.store.key_exists("HKCU", &verb_key()));
    assert_eq!(
        r.verb_command().as_deref(),
        Some("\"C:\\Other\\edit.exe\" \"%1\"")
    );
}

#[test]
fn verb_uninstall_leaves_third_party_changed_verb_and_shell_default() {
    let mut r = rig("changed", DEFAULT_VERB_CFG);
    r.store.set_value(
        "HKCU",
        &pid(),
        "",
        &RegValue::Sz("SecondApp File".to_string()),
    );
    r.install();
    assert_eq!(r.shell_default().as_deref(), Some("edit"));
    // A third party rewrites our verb's command after install.
    r.store.set_value(
        "HKCU",
        &format!("{}\\command", verb_key()),
        "",
        &RegValue::Sz("\"C:\\Third\\edit.exe\" \"%1\"".to_string()),
    );
    r.make_progid_survive();
    r.uninstall();
    // Verb left alone; because the default verb was NOT removed, the
    // shell default is not restored either.
    assert!(r.store.key_exists("HKCU", &verb_key()));
    assert_eq!(r.shell_default().as_deref(), Some("edit"));
}

#[test]
fn verb_upgrade_carries_original_previous_shell_default() {
    let mut r = rig("upgrade", DEFAULT_VERB_CFG);
    r.store.set_value(
        "HKCU",
        &pid(),
        "",
        &RegValue::Sz("SecondApp File".to_string()),
    );
    r.store
        .set_value("HKCU", &shell_key(), "", &RegValue::Sz("open".to_string()));
    r.install();
    // Upgrade in place: the current shell default is now OUR verb, so
    // the recorded previous value must stay the original "open".
    r.install();
    let rec = r.recorded();
    assert_eq!(rec.previous_shell_default.as_deref(), Some("open"));
    assert!(rec.verbs[0].created);
    r.make_progid_survive();
    r.uninstall();
    assert_eq!(r.shell_default().as_deref(), Some("open"));
    assert!(!r.store.key_exists("HKCU", &verb_key()));
}

#[test]
fn verb_uninstall_plan_lists_verbs() {
    let mut r = rig("plantext", DEFAULT_VERB_CFG);
    r.store
        .set_value("HKCU", &shell_key(), "", &RegValue::Sz("open".to_string()));
    r.install();
    let plan = crimsoninstall::install::uninstall_plan(
        &r.cfg,
        Scope::User,
        &r.root.join("local"),
        &r.root.join("pf"),
        Some(&r.target),
    );
    assert_eq!(plan.associations[0].verbs.len(), 1);
    let text = crimsoninstall::uninstall_plan_text(&plan);
    assert!(text.contains("Right-click verb \"edit\" on .sax"), "{text}");
    assert!(
        text.contains("default verb for SecondApp.Sax will be restored"),
        "{text}"
    );
    let json = crimsoninstall::uninstall_plan_json(&plan);
    assert!(json.contains("\"verbs\""), "{json}");
    assert!(json.contains("\"was_default\": true"), "{json}");
}

// ---------------------------------------------------------------- pack

#[test]
fn verb_pack_mode_installs_identically() {
    let cfg = parse_config(DEFAULT_VERB_CFG).expect("parse");
    let stub: Vec<u8> = (0..2048).map(|i| (i % 251) as u8).collect();
    let entries = vec![
        ("SecondApp.bat".to_string(), b"@echo second".to_vec()),
        ("data/note.txt".to_string(), b"note".to_vec()),
    ];
    let packed = build_packed(&stub, &cfg, "MIT\n", &entries).expect("pack");
    let (cfg2, blob2, _) = source_from_bytes(&packed).expect("source");
    assert_eq!(cfg2.context_verbs, cfg.context_verbs);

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
        store.get_sz("HKCU", &verb_key(), "").as_deref(),
        Some("Edit with SecondApp")
    );
    assert_eq!(
        store.get_sz("HKCU", &shell_key(), "").as_deref(),
        Some("edit")
    );
    let text = std::fs::read_to_string(target.join("install.json")).expect("json");
    assert!(text.contains("\"verbs\""), "{text}");
    assert!(text.contains("\"previous_shell_default\""), "{text}");
}

#[test]
fn verb_pack_rejects_missing_target() {
    let cfg = parse_config(
        "program_name = \"P\"\nexe_name = \"p.exe\"\n[[file_association]]\nextension = \".sax\"\ntarget = \"p.exe\"\n[[context_verb]]\nextension = \".sax\"\nname = \"edit\"\ntarget = \"Nope.exe\"\n",
    )
    .expect("parse");
    let stub: Vec<u8> = vec![7u8; 512];
    let entries = vec![("p.exe".to_string(), b"x".to_vec())];
    let err = build_packed(&stub, &cfg, "MIT\n", &entries).expect_err("pack must fail");
    assert!(err.contains("context_verb target"), "got: {err}");
}
