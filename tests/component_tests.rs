//! Component system ([[component]]) tests: parsing, glob matching,
//! validation, selection resolution, plan filtering, install.json
//! round-trip, and bundle serializer round-trip.

use crimsoninstall::install::InstallOptions;
use crimsoninstall::{
    build_install_plan, component_owner, glob_match, pack_archive, parse_config,
    parse_install_json, resolve_components, validate_components, Scope,
};
use std::path::Path;

fn cfg_with_components() -> crimsoninstall::InstallerConfig {
    parse_config(
        r#"
program_name = "CompApp"
version = "1.0"
exe_name = "app.exe"
publisher = "Sean Shaffer"
license_file = "license.txt"
default_scope = "user"

[[component]]
id = "docs"
label = "Documentation"
default = true
files = "docs/**"

[[component]]
id = "plugins"
default = false
files = "plugins/*;plugins/**"
depends = "docs"
"#,
    )
    .expect("parse")
}

#[test]
fn glob_matching() {
    assert!(glob_match("docs/**", "docs/a/b.txt"));
    assert!(glob_match("docs/**", "docs/a.txt"));
    assert!(!glob_match("docs/**", "src/docs/a.txt"));
    assert!(glob_match("plugins/*", "plugins/x.dll"));
    assert!(!glob_match("plugins/*", "plugins/sub/x.dll"));
    assert!(glob_match("plugins/**", "plugins/sub/x.dll"));
    assert!(glob_match("*.txt", "a.txt"));
    assert!(!glob_match("*.txt", "a/b.txt"));
    assert!(glob_match("a?c", "abc"));
    assert!(!glob_match("a?c", "ac"));
}

#[test]
fn components_parse_with_defaults() {
    let cfg = cfg_with_components();
    assert_eq!(cfg.components.len(), 2);
    assert_eq!(cfg.components[0].id, "docs");
    assert_eq!(cfg.components[0].label, "Documentation");
    assert!(cfg.components[0].default);
    assert_eq!(cfg.components[1].depends, vec!["docs".to_string()]);
    assert!(!cfg.components[1].default);
}

#[test]
fn validation_rejects_bad_components() {
    let files = vec!["docs/a.txt".to_string(), "app.exe".to_string()];
    // double claim
    let mut cfg = cfg_with_components();
    cfg.components[1].files = vec!["docs/**".to_string()];
    assert!(validate_components(&cfg, &files).is_err());
    // unknown depends
    let mut cfg = cfg_with_components();
    cfg.components[1].depends = vec!["nope".to_string()];
    assert!(validate_components(&cfg, &files).is_err());
    // ok case
    let cfg = cfg_with_components();
    assert!(validate_components(&cfg, &files).is_ok());
    assert_eq!(component_owner(&cfg, "docs/a.txt"), Some("docs"));
    assert_eq!(component_owner(&cfg, "app.exe"), None);
}

#[test]
fn resolve_components_defaults_and_depends() {
    let cfg = cfg_with_components();
    // defaults: docs on, plugins off
    assert_eq!(resolve_components(&cfg, None).unwrap(), vec!["docs"]);
    // explicit selection pulls in depends
    let sel = vec!["plugins".to_string()];
    assert_eq!(
        resolve_components(&cfg, Some(&sel)).unwrap(),
        vec!["docs", "plugins"]
    );
    // unknown id errors
    assert!(resolve_components(&cfg, Some(&["nope".to_string()])).is_err());
}

#[test]
fn plan_filters_files_by_component_selection() {
    let cfg = cfg_with_components();
    let entries = vec![
        ("app.exe".to_string(), b"MZ".to_vec()),
        ("docs/a.txt".to_string(), b"doc".to_vec()),
        ("plugins/x.dll".to_string(), b"dll".to_vec()),
    ];
    let blob = pack_archive(&entries);
    let tmp = std::env::temp_dir();
    let pf = Path::new("C:\\Program Files");

    let mut opts = InstallOptions::from_config(&cfg);
    opts.scope = Scope::User;
    let plan = build_install_plan(&cfg, &opts, &blob, &tmp, pf).expect("plan");
    let rels: Vec<&str> = plan.files.iter().map(|f| f.rel.as_str()).collect();
    assert!(rels.contains(&"app.exe"));
    assert!(
        rels.contains(&"docs/a.txt"),
        "default-on component installs"
    );
    assert!(
        !rels.contains(&"plugins/x.dll"),
        "default-off component skipped"
    );
    assert_eq!(plan.components, vec!["docs".to_string()]);

    opts.components = Some(vec!["plugins".to_string()]);
    let plan = build_install_plan(&cfg, &opts, &blob, &tmp, pf).expect("plan2");
    let rels: Vec<&str> = plan.files.iter().map(|f| f.rel.as_str()).collect();
    assert!(rels.contains(&"plugins/x.dll"));
    assert!(rels.contains(&"docs/a.txt"), "depends pulls docs in");
    assert_eq!(plan.components, vec!["docs", "plugins"]);

    opts.components = Some(vec![]);
    let plan = build_install_plan(&cfg, &opts, &blob, &tmp, pf).expect("plan3");
    let rels: Vec<&str> = plan.files.iter().map(|f| f.rel.as_str()).collect();
    assert_eq!(rels, vec!["app.exe"], "only core remains");
}

#[test]
fn install_json_records_components_and_parses_back() {
    let cfg = cfg_with_components();
    let mut opts = InstallOptions::from_config(&cfg);
    opts.components = Some(vec!["docs".to_string(), "plugins".to_string()]);
    let json = crimsoninstall::install_json_lang(
        &cfg,
        &opts,
        Path::new("C:\\Apps\\CompApp"),
        &["app.exe".to_string()],
        &[],
        Some("en"),
    );
    assert!(
        json.contains("\"components\": [\"docs\", \"plugins\"]"),
        "json: {json}"
    );
    let rec = parse_install_json(&json).expect("parse");
    assert_eq!(
        rec.components,
        vec!["docs".to_string(), "plugins".to_string()]
    );
}

#[test]
fn bundle_serializer_round_trips_components() {
    let cfg = cfg_with_components();
    let toml = crimsoninstall::bundle::serialize_config(&cfg);
    let back = parse_config(&toml).expect("reparse");
    assert_eq!(back.components, cfg.components);
}

// ------------------------------------------------------------ task phases

#[test]
fn task_phases_parse_and_round_trip() {
    let cfg = parse_config(
        r#"
program_name = "T"
version = "1"
exe_name = "t.exe"

[[post_install]]
run = "a.exe"

[[task]]
phase = "pre_install"
run = "pre.exe"

[[task]]
phase = "pre_uninstall"
run = "preun.exe"

[[task]]
phase = "post_uninstall"
run = "postun.exe"
"#,
    )
    .expect("parse");
    use crimsoninstall::TaskPhase::*;
    let phases: Vec<_> = cfg.post_install.iter().map(|p| p.phase).collect();
    assert_eq!(
        phases,
        vec![PostInstall, PreInstall, PreUninstall, PostUninstall]
    );
    // serializer round-trip preserves phases
    let toml = crimsoninstall::bundle::serialize_config(&cfg);
    let back = parse_config(&toml).expect("reparse");
    let phases2: Vec<_> = back.post_install.iter().map(|p| p.phase).collect();
    assert_eq!(phases, phases2);
    // bad phase rejected
    assert!(parse_config(
        "program_name=\"T\"\nexe_name=\"t.exe\"\n[[task]]\nphase=\"nope\"\nrun=\"x.exe\"\n"
    )
    .is_err());
}

// ---------------------------------------------------------- update channel

#[test]
fn update_manifest_parsing_and_decisions() {
    use crimsoninstall::update::*;
    let good = r#"{"version": "0.12.0", "url": "https://example.com/Setup.exe", "sha256": "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"}"#;
    let m = parse_update_manifest(good).expect("manifest");
    assert_eq!(m.version, "0.12.0");
    assert_eq!(check_update("0.11.0", &m), UpdateDecision::UpdateAvailable);
    assert_eq!(check_update("0.12.0", &m), UpdateDecision::UpToDate);
    assert_eq!(check_update("0.13.0", &m), UpdateDecision::Downgrade);
    // http refused
    assert!(parse_update_manifest(r#"{"version":"1","url":"http://x/","sha256":"0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"}"#).is_err());
    // bad sha refused
    assert!(parse_update_manifest(r#"{"version":"1","url":"https://x/","sha256":"zz"}"#).is_err());
    // missing field refused
    assert!(parse_update_manifest(r#"{"version":"1"}"#).is_err());
}

#[test]
fn fetch_update_with_fake_fetcher_downloads_and_verifies() {
    use crimsoninstall::update::*;
    let payload = b"new setup bytes".to_vec();
    let sha = crimsoninstall::bundle::sha256_hex(&payload);
    let manifest =
        format!(r#"{{"version": "9.9.9", "url": "https://example.com/s.exe", "sha256": "{sha}"}}"#);
    let fetch = |url: &str| -> std::io::Result<Vec<u8>> {
        if url.contains("manifest") {
            Ok(manifest.clone().into_bytes())
        } else {
            Ok(payload.clone())
        }
    };
    let dir = std::env::temp_dir().join(format!("crimson-upd-{}", std::process::id()));
    let (d, path) = fetch_update("0.11.0", "https://example.com/manifest.json", &dir, &fetch)
        .expect("fetch_update");
    assert_eq!(d, UpdateDecision::UpdateAvailable);
    let p = path.expect("downloaded");
    assert_eq!(std::fs::read(&p).unwrap(), payload);
    // tampered payload fails verification
    let bad = fetch_update(
        "0.11.0",
        "https://example.com/manifest.json",
        &dir,
        &|url: &str| {
            if url.contains("manifest") {
                Ok(manifest.clone().into_bytes())
            } else {
                Ok(b"tampered".to_vec())
            }
        },
    );
    assert!(bad.is_err());
    // http manifest refused before any fetch
    assert!(fetch_update("0.11.0", "http://x/m.json", &dir, &fetch).is_err());
    let _ = std::fs::remove_dir_all(&dir);
}

// ---------------------------------------------------------- task verbs

#[test]
fn task_verbs_parse_and_round_trip() {
    let cfg = parse_config(
        r#"
program_name = "T"
version = "1"
exe_name = "t.exe"

[[task]]
phase = "post_install"
verb = "registry_set"
root = "HKCU"
key = "Software\\T"
name = "Setting"
value = "1"

[[task]]
phase = "post_install"
verb = "mkdir"
path = "data/cache"
"#,
    )
    .expect("parse");
    assert_eq!(cfg.post_install[0].verb.as_deref(), Some("registry_set"));
    assert_eq!(
        cfg.post_install[0].params.get("key").map(|s| s.as_str()),
        Some("Software\\T")
    );
    let toml = crimsoninstall::bundle::serialize_config(&cfg);
    let back = parse_config(&toml).expect("reparse");
    assert_eq!(back.post_install, cfg.post_install);
    // unknown verb is kept at parse time and fails at run time
    assert!(
        !parse_config("program_name=\"T\"\nexe_name=\"t.exe\"\n[[task]]\nverb=\"rm_rf\"\n")
            .is_err()
    );
}

#[test]
fn task_verbs_execute_sandboxed() {
    use crimsoninstall::install::{run_tasks, InstallLog};
    use crimsoninstall::{MemoryRegistry, RegistryStore, TaskPhase};
    let root = std::env::temp_dir().join(format!(
        "crimson-verbs-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("time")
            .as_nanos()
    ));
    std::fs::create_dir_all(&root).expect("tmp");
    std::fs::write(root.join("a.txt"), b"A").expect("seed");
    let cfg = parse_config(
        r#"
program_name = "T"
version = "1"
exe_name = "t.exe"

[[task]]
phase = "post_install"
verb = "mkdir"
path = "data"

[[task]]
phase = "post_install"
verb = "copy"
src = "a.txt"
dest = "data/b.txt"

[[task]]
phase = "post_install"
verb = "registry_set"
root = "HKCU"
key = "Software\\T"
name = "K"
value = "V"

[[task]]
phase = "post_install"
verb = "delete"
path = "a.txt"

[[task]]
phase = "post_install"
verb = "delete"
path = "../escape.txt"
"#,
    )
    .expect("parse");
    let mut store = MemoryRegistry::new();
    let mut log = InstallLog::new(None);
    let failures = run_tasks(
        &cfg,
        TaskPhase::PostInstall,
        &root,
        "en",
        &vec![true; cfg.post_install.len()],
        &|_| None,
        &|p| p.exists(),
        &mut |_, _, _| Ok(0),
        &mut log,
        Some(&mut store),
    );
    assert_eq!(
        failures.len(),
        1,
        "only the escape attempt fails: {failures:?}"
    );
    assert!(root.join("data").is_dir());
    assert_eq!(std::fs::read(root.join("data/b.txt")).unwrap(), b"A");
    assert!(!root.join("a.txt").exists());
    assert_eq!(
        store.get_sz("HKCU", "Software\\T", "K"),
        Some("V".to_string())
    );
    assert!(
        !root.join("../escape.txt").exists() || !std::path::Path::new("../escape.txt").exists()
    );
    let _ = std::fs::remove_dir_all(&root);
}

// ------------------------------------------------------- uninstaller config

#[test]
fn uninstaller_copy_keeps_the_project_config() {
    let cfg = parse_config(
        r#"
program_name = "T"
version = "1"
exe_name = "t.exe"

[[task]]
phase = "pre_uninstall"
run = "t.exe"
args = "--restore"
"#,
    )
    .expect("parse");
    let stub = b"MZ fake stub bytes".to_vec();
    let payload = vec![("t.exe".to_string(), b"payload".to_vec())];
    let packed =
        crimsoninstall::bundle::build_packed(&stub, &cfg, "license", &payload).expect("pack");
    let copy = crimsoninstall::bundle::uninstaller_bytes(&packed);
    // The copy resolves the real config, tasks included.
    let (back, blob, _) = crimsoninstall::bundle::source_from_bytes(&copy).expect("resolve copy");
    assert_eq!(back.program_name, "T");
    assert_eq!(back.post_install.len(), 1);
    assert_eq!(
        back.post_install[0].phase,
        crimsoninstall::TaskPhase::PreUninstall
    );
    assert_eq!(back.post_install[0].run, "t.exe");
    assert_eq!(back.post_install[0].args, "--restore");
    // The payload stays out of the copy.
    let entries = crimsoninstall::unpack_archive(&blob).expect("unpack copy bundle");
    assert!(entries.iter().all(|(p, _)| p.starts_with(".crimson/")));
    assert!(copy.len() < packed.len());
}
