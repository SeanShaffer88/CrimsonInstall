//! v0.9.0: installer languages (`languages`, `key.<lang>` overrides, the
//! built-in string table) and `[[post_install]]` steps (detection,
//! selection, running).

use crimsoninstall::bundle::serialize_config;
use crimsoninstall::cli::parse_args;
use crimsoninstall::i18n;
use crimsoninstall::install::{
    post_install_selection, post_install_spec, run_post_install, InstallLog,
};
use crimsoninstall::{expand_env_vars, parse_config};
use std::cell::RefCell;
use std::path::{Path, PathBuf};

const CFG: &str = r#"
program_name = "CtxDrop"
version = "0.2.0"
exe_name = "CtxDrop.exe"
tagline = "Drop files, pick an action"
tagline.de = "Dateien ablegen, Aktion wählen"
languages = "en, de, ja, pt"

[[post_install]]
run = "CtxDrop.exe"
args = "language {lang}"
wait = true

[[post_install]]
run = "CtxDrop.exe"
args = "ffmpeg install --gui --language {lang}"
label = "Download and install FFmpeg"
label.de = "FFmpeg herunterladen und installieren"
found_label = "FFmpeg found"
detect_paths = "%LOCALAPPDATA%\\CtxDrop\\tools\\ffmpeg.exe; C:\\ProgramData\\chocolatey\\bin\\ffmpeg.exe"
detect_on_path = "ffmpeg.exe"
default = true
"#;

fn cfg() -> crimsoninstall::InstallerConfig {
    parse_config(CFG).expect("parse")
}

fn env(name: &str) -> Option<String> {
    match name {
        "LOCALAPPDATA" => Some(r"C:\Users\A\AppData\Local".to_string()),
        "PATH" => Some(r"C:\Windows;C:\tools\bin".to_string()),
        _ => None,
    }
}

#[test]
fn languages_and_overrides_parse() {
    let c = cfg();
    assert_eq!(c.languages, vec!["en", "de", "ja", "pt-BR"]);
    assert_eq!(c.text("tagline", "de"), "Dateien ablegen, Aktion wählen");
    assert_eq!(c.text("tagline", "ja"), "Drop files, pick an action");
    assert_eq!(c.post_install.len(), 2);
    assert!(!c.post_install[0].is_optional());
    assert!(c.post_install[1].is_optional());
    assert_eq!(
        c.post_install[1].text("label", "de"),
        "FFmpeg herunterladen und installieren"
    );
    assert_eq!(
        c.post_install[1].text("label", "ja"),
        "Download and install FFmpeg"
    );
}

#[test]
fn bad_languages_and_steps_are_config_errors() {
    assert!(
        parse_config("program_name = \"A\"\nexe_name = \"a.exe\"\nlanguages = \"en,xx\"\n")
            .is_err()
    );
    assert!(
        parse_config("program_name = \"A\"\nexe_name = \"a.exe\"\ntagline.xx = \"t\"\n").is_err()
    );
    for run in ["", "..\\\\evil.exe", "C:/x.exe", "/abs.exe"] {
        let text = format!(
            "program_name = \"A\"\nexe_name = \"a.exe\"\n[[post_install]]\nrun = \"{run}\"\n"
        );
        assert!(parse_config(&text).is_err(), "run {run:?} must be rejected");
    }
}

#[test]
fn serialized_config_round_trips() {
    let c = cfg();
    let back = parse_config(&serialize_config(&c)).expect("reparse");
    assert_eq!(back, c);
}

#[test]
fn env_vars_expand_and_unknown_ones_stay() {
    assert_eq!(
        expand_env_vars(r"%LOCALAPPDATA%\x\%NOPE%\y%", &env),
        r"C:\Users\A\AppData\Local\x\%NOPE%\y%"
    );
}

#[test]
fn detection_checks_paths_then_path_dirs() {
    let c = cfg();
    let step = &c.post_install[1];
    let nothing = |_: &Path| false;
    assert_eq!(step.detect(&env, &nothing), None);

    let local = |p: &Path| p == Path::new(r"C:\Users\A\AppData\Local\CtxDrop\tools\ffmpeg.exe");
    assert_eq!(
        step.detect(&env, &local),
        Some(PathBuf::from(
            r"C:\Users\A\AppData\Local\CtxDrop\tools\ffmpeg.exe"
        ))
    );

    let on_path = |p: &Path| p == Path::new(r"C:\tools\bin").join("ffmpeg.exe");
    assert_eq!(
        step.detect(&env, &on_path),
        Some(Path::new(r"C:\tools\bin").join("ffmpeg.exe"))
    );
    // A step without detect keys is never "found".
    assert_eq!(c.post_install[0].detect(&env, &|_: &Path| true), None);
}

#[test]
fn selection_follows_defaults_flags_and_silence() {
    let c = cfg();
    assert_eq!(
        post_install_selection(&c, None, false),
        Ok(vec![true, true])
    );
    // Silent installs never start optional steps unless asked.
    assert_eq!(
        post_install_selection(&c, None, true),
        Ok(vec![true, false])
    );
    assert_eq!(
        post_install_selection(&c, Some("none"), false),
        Ok(vec![true, false])
    );
    assert_eq!(
        post_install_selection(&c, Some("all"), true),
        Ok(vec![true, true])
    );
    assert_eq!(
        post_install_selection(&c, Some("1"), true),
        Ok(vec![true, true])
    );
    assert!(post_install_selection(&c, Some("7"), false).is_err());
    assert!(post_install_selection(&c, Some("x"), false).is_err());
    assert_eq!(post_install_spec(&[true, false]), "0");
    assert_eq!(post_install_spec(&[false, false]), "none");
}

#[test]
fn steps_run_with_expanded_args_and_failures_are_reported() {
    let c = cfg();
    let dir = Path::new(r"C:\Apps\CtxDrop");
    let calls: RefCell<Vec<(PathBuf, String, bool)>> = RefCell::new(Vec::new());
    let mut runner = |exe: &Path, args: &str, wait: bool| -> std::io::Result<i32> {
        calls
            .borrow_mut()
            .push((exe.to_path_buf(), args.to_string(), wait));
        Ok(if args.starts_with("ffmpeg") { 1 } else { 0 })
    };
    let mut log = InstallLog::new(None);
    let failures = run_post_install(
        &c,
        dir,
        "de",
        &[true, true],
        &env,
        &|_: &Path| false,
        &mut runner,
        &mut log,
    );
    let calls = calls.into_inner();
    assert_eq!(calls.len(), 2);
    assert_eq!(calls[0].0, dir.join("CtxDrop.exe"));
    assert_eq!(calls[0].1, "language de");
    assert_eq!(calls[1].1, "ffmpeg install --gui --language de");
    assert_eq!(
        failures.len(),
        1,
        "the non-zero exit is reported: {failures:?}"
    );
}

#[test]
fn found_and_unselected_steps_do_not_run() {
    let c = cfg();
    let count = RefCell::new(0);
    let mut runner = |_: &Path, _: &str, _: bool| -> std::io::Result<i32> {
        *count.borrow_mut() += 1;
        Ok(0)
    };
    let mut log = InstallLog::new(None);
    // FFmpeg found: only the required language step runs.
    run_post_install(
        &c,
        Path::new("C:/x"),
        "en",
        &[true, true],
        &env,
        &|p: &Path| p.ends_with("ffmpeg.exe"),
        &mut runner,
        &mut log,
    );
    assert_eq!(*count.borrow(), 1);
    // Not selected: likewise.
    run_post_install(
        &c,
        Path::new("C:/x"),
        "en",
        &[true, false],
        &env,
        &|_: &Path| false,
        &mut runner,
        &mut log,
    );
    assert_eq!(*count.borrow(), 2);
    assert!(log.text().contains("skipped: found"));
}

#[test]
fn every_installer_string_is_translated_with_matching_placeholders() {
    for key in i18n::keys() {
        let row = i18n::row(key).expect("row");
        let holes = |s: &str| -> Vec<usize> {
            (0..6).filter(|i| s.contains(&format!("{{{i}}}"))).collect()
        };
        let en = holes(row[0]);
        for (i, (code, _)) in i18n::LANGUAGES.iter().enumerate() {
            assert!(!row[i].trim().is_empty(), "{key} missing in {code}");
            assert_eq!(holes(row[i]), en, "{key} placeholders differ in {code}");
        }
    }
    assert_eq!(i18n::t("de", "install"), "Installieren");
    assert_eq!(i18n::f("ja", "version", &["1.2"]), "バージョン 1.2");
}

#[test]
fn language_tags_normalize_and_pick() {
    assert_eq!(i18n::normalize("DE-at"), Some("de"));
    assert_eq!(i18n::normalize("pt"), Some("pt-BR"));
    assert_eq!(i18n::normalize("zh_CN"), Some("zh-Hans"));
    assert_eq!(i18n::normalize("ko-KR"), Some("ko"));
    assert_eq!(i18n::normalize("xx"), None);
    assert_eq!(i18n::from_langid(0x0407), Some("de"));
    assert_eq!(i18n::from_langid(0x0804), Some("zh-Hans"));
    assert_eq!(i18n::from_langid(0x0413), None);
    let offered = vec!["en".to_string(), "de".to_string()];
    assert_eq!(i18n::pick_initial(&offered, Some("de")), "de");
    assert_eq!(i18n::pick_initial(&offered, Some("fr")), "en");
    assert_eq!(i18n::pick_initial(&[], None), "en");
}

#[test]
fn cli_takes_lang_and_optional() {
    let args: Vec<String> = ["--install", "--silent", "--lang", "pt", "--optional", "all"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    let cli = parse_args(&args).expect("parse");
    assert_eq!(cli.lang.as_deref(), Some("pt-BR"));
    assert_eq!(cli.optional.as_deref(), Some("all"));
    let bad: Vec<String> = ["--install", "--lang", "klingon"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    assert!(parse_args(&bad).is_err());
}
