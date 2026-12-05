//! v0.10.0: closing running copies (`close_running`), program data
//! folders (`data_dirs`), the recorded install language and the quiet
//! uninstall command.

use crimsoninstall::bundle::serialize_config;
use crimsoninstall::install::{data_size, remove_data_dirs, InstallLog, InstallOptions};
use crimsoninstall::{
    build_install_plan, install_json_lang, pack_archive, parse_config, parse_install_json,
    path_is_inside, RegValue,
};
use std::path::{Path, PathBuf};

const CFG: &str = r#"
program_name = "CtxDrop"
version = "0.3.0"
exe_name = "CtxDrop.exe"
close_running = true
data_dirs = "%LOCALAPPDATA%\\CtxDrop; %APPDATA%\\CtxDrop; %NOPE%\\x; relative\\dir; C:\\; C:\\ProgramData"
uninstall_remove = "%APPDATA%\\Microsoft\\Windows\\SendTo\\CtxDrop.lnk"
"#;

fn env(name: &str) -> Option<String> {
    match name {
        "LOCALAPPDATA" => Some(r"C:\Users\A\AppData\Local".to_string()),
        "APPDATA" => Some(r"C:\Users\A\AppData\Roaming".to_string()),
        _ => None,
    }
}

#[test]
fn keys_parse_and_round_trip() {
    let c = parse_config(CFG).expect("parse");
    assert!(c.close_running);
    assert_eq!(parse_config(&serialize_config(&c)).expect("reparse"), c);
    assert!(
        !parse_config("program_name = \"A\"\nexe_name = \"a.exe\"\n")
            .expect("parse")
            .close_running
    );
}

#[test]
fn data_dirs_expand_and_unsafe_entries_are_dropped() {
    let c = parse_config(CFG).expect("parse");
    assert_eq!(
        c.data_dir_paths(&env),
        vec![
            PathBuf::from(r"C:\Users\A\AppData\Local\CtxDrop"),
            PathBuf::from(r"C:\Users\A\AppData\Roaming\CtxDrop"),
        ],
        "unknown variables, relative paths and top-level folders must never be deleted"
    );
    assert_eq!(
        c.uninstall_remove_paths(&env),
        vec![PathBuf::from(
            r"C:\Users\A\AppData\Roaming\Microsoft\Windows\SendTo\CtxDrop.lnk"
        )]
    );
}

#[test]
fn inside_check_is_case_and_separator_insensitive() {
    let dir = Path::new(r"C:\Users\A\AppData\Local\Programs\CtxDrop");
    assert!(path_is_inside(
        dir,
        Path::new(r"c:\users\a\appdata\local\programs\ctxdrop\CtxDrop.exe")
    ));
    assert!(path_is_inside(
        dir,
        Path::new("C:/Users/A/AppData/Local/Programs/CtxDrop/sub/x.exe")
    ));
    assert!(!path_is_inside(
        dir,
        Path::new(r"C:\Users\A\AppData\Local\Programs\CtxDropOld\CtxDrop.exe")
    ));
    assert!(!path_is_inside(Path::new(""), Path::new(r"C:\x.exe")));
}

#[test]
fn install_json_records_language() {
    let c = parse_config(CFG).expect("parse");
    let j = install_json_lang(
        &c,
        &InstallOptions::default(),
        Path::new("C:/x"),
        &[],
        &[],
        Some("de"),
    );
    assert_eq!(
        parse_install_json(&j).expect("parse").language.as_deref(),
        Some("de")
    );
    let old = install_json_lang(
        &c,
        &InstallOptions::default(),
        Path::new("C:/x"),
        &[],
        &[],
        None,
    );
    assert_eq!(parse_install_json(&old).expect("parse").language, None);
}

#[test]
fn apps_and_features_gets_a_quiet_uninstall_command() {
    let c = parse_config(CFG).expect("parse");
    let blob = pack_archive(&[("CtxDrop.exe".to_string(), b"x".to_vec())]);
    let plan = build_install_plan(
        &c,
        &InstallOptions::default(),
        &blob,
        Path::new(r"C:\L"),
        Path::new(r"C:\PF"),
    )
    .expect("plan");
    let quiet = plan
        .registry
        .iter()
        .find(|w| w.name == "QuietUninstallString")
        .expect("QuietUninstallString");
    match &quiet.value {
        RegValue::Sz(v) => assert!(v.ends_with("Uninstall.exe\" --uninstall --silent"), "{v}"),
        other => panic!("unexpected value {other:?}"),
    }
}

#[test]
fn data_folders_are_measured_and_removed() {
    let root = std::env::temp_dir().join(format!("ci-v10-data-{}", std::process::id()));
    let a = root.join("a");
    std::fs::create_dir_all(a.join("tools")).expect("mkdir");
    std::fs::write(a.join("tools").join("big.bin"), vec![0u8; 3000]).expect("write");
    std::fs::write(a.join("config.json"), b"{}").expect("write");
    let missing = root.join("missing");
    let dirs = vec![a.clone(), missing];
    assert_eq!(data_size(&dirs), 3002);
    let mut log = InstallLog::new(None);
    assert!(remove_data_dirs(&dirs, &mut log).is_empty());
    assert!(!a.exists());
    let _ = std::fs::remove_dir_all(&root);
}

#[cfg(windows)]
#[test]
fn running_copies_are_found_and_stopped() {
    use crimsoninstall::win::{close_processes, processes_in_dir};
    let dir = std::env::temp_dir().join(format!("ci-v10-run-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("mkdir");
    let sys = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".to_string());
    let exe = dir.join("PING.EXE");
    std::fs::copy(Path::new(&sys).join("System32").join("PING.EXE"), &exe).expect("copy");
    let mut child = std::process::Command::new(&exe)
        .args(["-n", "60", "127.0.0.1"])
        .stdout(std::process::Stdio::null())
        .spawn()
        .expect("spawn");
    let mut found = Vec::new();
    for _ in 0..50 {
        found = processes_in_dir(&dir);
        if !found.is_empty() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    assert_eq!(found, vec![child.id()]);
    // No window to close: falls back to ending the process.
    assert!(close_processes(&found, 300).is_empty());
    assert!(child.wait().is_ok());
    assert!(processes_in_dir(&dir).is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}
