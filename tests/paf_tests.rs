//! PAF tree mode tests (v0.7.0): `[paf]` section parsing, appinfo.ini
//! generation, the on-disk tree, and the `paf-tree` CLI end-to-end.

use crimsoninstall::paf::{
    appinfo_ini, help_html, package_version_from, parse_paf_section, run_paf_cli, write_paf_tree,
    PafOptions,
};
use crimsoninstall::parse_config;
use std::path::Path;

fn sample_cfg() -> crimsoninstall::InstallerConfig {
    parse_config(
        "program_name = \"Gamma\"\nversion = \"3.1\"\ntagline = \"G app\"\nexe_name = \"Gamma.exe\"\npublisher = \"Sean Shaffer\"\n",
    )
    .expect("cfg")
}

fn payload_dir(tag: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("ci-paf-{tag}-x-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("data")).expect("mkdir");
    std::fs::write(dir.join("Gamma.exe"), b"gamma").expect("payload");
    std::fs::write(dir.join("data/note.txt"), b"note").expect("payload");
    dir
}

#[test]
fn package_version_padding() {
    assert_eq!(package_version_from("1.0.0").expect("pad"), "1.0.0.0");
    assert_eq!(package_version_from("2.1").expect("pad"), "2.1.0.0");
    assert_eq!(package_version_from("3.0.0.0").expect("exact"), "3.0.0.0");
    assert!(package_version_from("").is_err());
    assert!(package_version_from("1.2.beta").is_err());
    assert!(package_version_from("1.2.3.4.5").is_err());
}

#[test]
fn paf_section_defaults_without_section() {
    let cfg = sample_cfg();
    let paf = parse_paf_section(
        "program_name = \"Gamma\"\nversion = \"3.1\"\nexe_name = \"Gamma.exe\"\n",
        &cfg,
    )
    .expect("paf");
    assert_eq!(paf.name, "Gamma Portable");
    assert_eq!(paf.appid, "GammaPortable");
    assert_eq!(paf.base_app_name, "Gamma");
    assert_eq!(paf.package_version, "3.1.0.0");
    assert_eq!(paf.start, "App\\Gamma\\Gamma.exe");
    assert_eq!(paf.language, "Multilingual");
    assert!(!paf.shareable);
    assert!(!paf.freeware);
}

#[test]
fn paf_section_overrides_and_unknown_key() {
    let cfg = sample_cfg();
    let paf = parse_paf_section(
        "program_name = \"Gamma\"\nversion = \"3.1\"\nexe_name = \"Gamma.exe\"\n[paf]\nappid = \"Gamma_Portable\"\nname = \"Gamma Portable Edition\"\ncategory = \"Utilities\"\ndescription = \"Does things\"\nhomepage = \"https://example.com\"\nlanguage = \"English\"\nshareable = true\nopen_source = true\nfreeware = true\ncommercial_use = true\npackage_version = \"3.1.0.1\"\nstart = \"App\\Gamma\\Gamma.exe\"\n",
        &cfg,
    )
    .expect("paf");
    assert_eq!(paf.appid, "Gamma_Portable");
    assert_eq!(paf.name, "Gamma Portable Edition");
    assert_eq!(paf.category, "Utilities");
    assert_eq!(paf.description, "Does things");
    assert_eq!(paf.homepage, "https://example.com");
    assert_eq!(paf.language, "English");
    assert!(paf.shareable && paf.open_source && paf.freeware && paf.commercial_use);
    assert_eq!(paf.package_version, "3.1.0.1");

    let err = parse_paf_section("[paf]\nbogus = 1\n", &cfg).expect_err("unknown key");
    assert!(err.contains("unknown [paf] key: bogus"), "err: {err}");
    let err = parse_paf_section("[paf]\nshareable = yes\n", &cfg).expect_err("bad bool");
    assert!(
        err.contains("bad boolean for [paf] shareable"),
        "err: {err}"
    );
    let err = parse_paf_section("[paf]\nappid = \"bad id!\"\n", &cfg).expect_err("bad appid");
    assert!(err.contains("AppID"), "err: {err}");
}

#[test]
fn appinfo_ini_content_and_crlf() {
    let cfg = sample_cfg();
    let paf = PafOptions::from_config(&cfg).expect("paf");
    let text = appinfo_ini(&cfg, &paf);
    assert!(text.contains("[Format]\r\n"), "text: {text}");
    assert!(text.contains("Type=PortableApps.comFormat\r\n"));
    assert!(text.contains("Name=Gamma Portable\r\n"));
    assert!(text.contains("AppID=GammaPortable\r\n"));
    assert!(text.contains("BaseAppName=Gamma\r\n"));
    assert!(text.contains("Publisher=Sean Shaffer\r\n"));
    assert!(text.contains("[License]\r\nShareable=false\r\n"));
    assert!(text.contains("[Version]\r\nPackageVersion=3.1.0.0\r\nDisplayVersion=3.1\r\n"));
    assert!(text.contains("[Control]\r\nIcons=1\r\nStart=App\\Gamma\\Gamma.exe\r\n"));
    assert!(!text.contains("Homepage="));
    assert!(!text.contains("Category="));
    assert!(!text.contains('\n') || text.contains("\r\n"));
    let help = help_html(&cfg, &paf);
    assert!(
        help.contains("<title>Gamma Portable Help</title>"),
        "help: {help}"
    );
    assert!(help.contains("Version 3.1."));
}

#[test]
fn paf_tree_end_to_end_via_cli() {
    let dir = std::env::temp_dir().join(format!("ci-paf-tree-e2e-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("mkdir");
    let payload = payload_dir("treepayload");
    std::fs::write(
        dir.join("installer.toml"),
        "program_name = \"Gamma\"\nversion = \"3.1\"\ntagline = \"G app\"\nexe_name = \"Gamma.exe\"\nlicense_file = \"license.txt\"\n[paf]\ncategory = \"Utilities\"\nshareable = true\n",
    )
    .expect("manifest");
    std::fs::write(dir.join("license.txt"), "MIT License\n").expect("license");
    let out = dir.join("GammaPortable");
    let (code, text) = run_paf_cli(&[
        "paf-tree".into(),
        "--manifest".into(),
        dir.join("installer.toml").to_string_lossy().into(),
        "--payload".into(),
        payload.to_string_lossy().into(),
        "--out".into(),
        out.to_string_lossy().into(),
        "--json".into(),
    ]);
    assert_eq!(code, crimsoninstall::bundle::EXIT_OK, "output: {text}");
    assert!(text.contains("\"appid\":\"GammaPortable\""), "json: {text}");
    assert!(
        text.contains("\"package_version\":\"3.1.0.0\""),
        "json: {text}"
    );
    assert!(text.contains("\"payload_files\":2"), "json: {text}");

    let appinfo = std::fs::read_to_string(out.join("App/AppInfo/appinfo.ini")).expect("appinfo");
    assert!(
        appinfo.contains("Category=Utilities\r\n"),
        "appinfo: {appinfo}"
    );
    assert!(appinfo.contains("Shareable=true\r\n"));
    assert!(appinfo.contains("Start=App\\Gamma\\Gamma.exe\r\n"));
    assert_eq!(
        std::fs::read(out.join("App/Gamma/Gamma.exe")).expect("payload exe"),
        b"gamma"
    );
    assert_eq!(
        std::fs::read(out.join("App/Gamma/data/note.txt")).expect("payload file"),
        b"note"
    );
    assert_eq!(
        std::fs::read(out.join("App/AppInfo/License.txt")).expect("license"),
        b"MIT License\n"
    );
    assert!(out.join("App/AppInfo").is_dir());
    assert!(out.join("Data").is_dir());
    assert!(out.join("help.html").is_file());

    // Existing directory refuses without --force, succeeds with it.
    let (code, text) = run_paf_cli(&[
        "paf-tree".into(),
        "--manifest".into(),
        dir.join("installer.toml").to_string_lossy().into(),
        "--payload".into(),
        payload.to_string_lossy().into(),
        "--out".into(),
        out.to_string_lossy().into(),
    ]);
    assert_eq!(code, crimsoninstall::bundle::EXIT_VERIFY, "output: {text}");
    assert!(text.contains("already exists"), "text: {text}");
    let (code, _) = run_paf_cli(&[
        "paf-tree".into(),
        "--manifest".into(),
        dir.join("installer.toml").to_string_lossy().into(),
        "--payload".into(),
        payload.to_string_lossy().into(),
        "--out".into(),
        out.to_string_lossy().into(),
        "--force".into(),
    ]);
    assert_eq!(code, crimsoninstall::bundle::EXIT_OK);

    // CLI overrides beat the manifest, mirroring pack.
    let out2 = dir.join("GammaP2");
    let (code, text) = run_paf_cli(&[
        "paf-tree".into(),
        "--manifest".into(),
        dir.join("installer.toml").to_string_lossy().into(),
        "--payload".into(),
        payload.to_string_lossy().into(),
        "--out".into(),
        out2.to_string_lossy().into(),
        "--name".into(),
        "Delta".into(),
        "--version".into(),
        "9.9".into(),
        "--exe".into(),
        "Delta.exe".into(),
        "--appid".into(),
        "DeltaPortable".into(),
        "--json".into(),
    ]);
    assert_eq!(code, crimsoninstall::bundle::EXIT_OK, "output: {text}");
    let appinfo = std::fs::read_to_string(out2.join("App/AppInfo/appinfo.ini")).expect("appinfo");
    assert!(
        appinfo.contains("Name=Delta Portable\r\n"),
        "appinfo: {appinfo}"
    );
    assert!(appinfo.contains("AppID=DeltaPortable\r\n"));
    assert!(appinfo.contains("BaseAppName=Delta\r\n"));
    assert!(appinfo.contains("PackageVersion=9.9.0.0\r\n"));
    assert!(appinfo.contains("Start=App\\Delta\\Delta.exe\r\n"));
    // Payload files keep their real names; --exe only changes the
    // config's exe_name (same override semantics as pack).
    assert!(out2.join("App/Delta/Gamma.exe").is_file());

    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&payload);
}

#[test]
fn paf_tree_usage_and_icon_errors() {
    // Missing required flags -> usage, exit 2.
    let (code, _) = run_paf_cli(&["paf-tree".into()]);
    assert_eq!(code, crimsoninstall::bundle::EXIT_USAGE);
    let (code, _) = run_paf_cli(&["bogus".into()]);
    assert_eq!(code, crimsoninstall::bundle::EXIT_USAGE);
    let (code, _) = run_paf_cli(&["paf-tree".into(), "--manifest".into()]);
    assert_eq!(code, crimsoninstall::bundle::EXIT_USAGE);

    // A manifest with an icon_file that doesn't exist must fail loudly.
    let dir = std::env::temp_dir().join(format!("ci-paf-tree-icon-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("mkdir");
    let payload = payload_dir("iconpayload");
    std::fs::write(
        dir.join("installer.toml"),
        "program_name = \"Gamma\"\nversion = \"3.1\"\nexe_name = \"Gamma.exe\"\nicon_file = \"missing.ico\"\n",
    )
    .expect("manifest");
    let out = dir.join("GammaPortable");
    let (code, text) = run_paf_cli(&[
        "paf-tree".into(),
        "--manifest".into(),
        dir.join("installer.toml").to_string_lossy().into(),
        "--payload".into(),
        payload.to_string_lossy().into(),
        "--out".into(),
        out.to_string_lossy().into(),
    ]);
    assert_eq!(code, crimsoninstall::bundle::EXIT_VERIFY, "output: {text}");
    assert!(text.contains("missing.ico"), "text: {text}");
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&payload);
}

/// write_paf_tree's force path must leave foreign files alone.
#[test]
fn paf_tree_force_preserves_foreign_files() {
    let dir = std::env::temp_dir().join(format!("ci-paf-tree-force-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let payload = payload_dir("forcepayload");
    let cfg = sample_cfg();
    let paf = PafOptions::from_config(&cfg).expect("paf");
    let out = dir.join("GammaPortable");
    let report = write_paf_tree(
        Path::new(&out),
        &cfg,
        &paf,
        Path::new(&payload),
        None,
        None,
        false,
    )
    .expect("tree");
    assert_eq!(report.payload_files, 2);
    assert_eq!(report.appid, "GammaPortable");
    std::fs::write(out.join("USER-FILE.txt"), b"keep").expect("foreign");
    write_paf_tree(
        Path::new(&out),
        &cfg,
        &paf,
        Path::new(&payload),
        None,
        None,
        true,
    )
    .expect("force rewrite");
    assert_eq!(
        std::fs::read(out.join("USER-FILE.txt")).expect("foreign file"),
        b"keep"
    );
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&payload);
}
