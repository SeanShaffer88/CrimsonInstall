//! PAF tree mode tests (v0.7.0): `[paf]` section parsing, appinfo.ini
//! generation, the on-disk tree, and the `paf-tree` CLI end-to-end.

use crimsoninstall::paf::{
    appinfo_ini, help_html, installer_ini, package_version_from, parse_paf_section,
    png_frames_from_ico, run_paf_cli, write_paf_tree, PafOptions,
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

/// A stand-in for the official PortableApps.com Installer: on success
/// it drops a `*.paf.exe` next to the tree (as the real one does),
/// honouring the directory argument it is passed.
fn write_fake_installer(dir: &Path, name: &str, succeed: bool) -> std::path::PathBuf {
    #[cfg(unix)]
    {
        let p = dir.join(name);
        let body = if succeed {
            "#!/bin/sh\ntouch \"$1_1.0.0.0.paf.exe\"\n".to_string()
        } else {
            "#!/bin/sh\nexit 3\n".to_string()
        };
        std::fs::write(&p, body).expect("installer");
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).expect("chmod");
        p
    }
    #[cfg(windows)]
    {
        let p = dir.join(format!("{name}.cmd"));
        let body = if succeed {
            "@echo off\r\ntype NUL > \"%~1_1.0.0.0.paf.exe\"\r\nexit /b 0\r\n".to_string()
        } else {
            "@echo off\r\nexit /b 3\r\n".to_string()
        };
        std::fs::write(&p, body).expect("installer");
        p
    }
}

fn paf_tree_cmd(dir: &Path, out: &Path, payload: &Path) -> Vec<String> {
    vec![
        "paf-tree".into(),
        "--manifest".into(),
        dir.join("installer.toml").to_string_lossy().into(),
        "--payload".into(),
        payload.to_string_lossy().into(),
        "--out".into(),
        out.to_string_lossy().into(),
    ]
}

#[test]
fn paf_tree_invoke_installer_end_to_end() {
    let dir = std::env::temp_dir().join(format!("ci-paf-invoke-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("mkdir");
    let payload = payload_dir("invoke");
    std::fs::write(
        dir.join("installer.toml"),
        "program_name = \"Gamma\"\nversion = \"1.0\"\nexe_name = \"Gamma.exe\"\n",
    )
    .expect("manifest");
    let out = dir.join("GammaPortable");
    let installer = write_fake_installer(&dir, "fake-installer", true);

    // A .paf.exe that predates the invocation must not be reported.
    std::fs::write(dir.join("OldPortable_0.1.0.0.paf.exe"), b"old").expect("old paf");

    let mut args = paf_tree_cmd(&dir, &out, &payload);
    args.push("--invoke-installer".into());
    args.push(installer.to_string_lossy().into());
    args.push("--json".into());
    let (code, text) = run_paf_cli(&args);
    assert_eq!(code, crimsoninstall::bundle::EXIT_OK, "output: {text}");
    assert!(text.contains("\"invoked\":true"), "json: {text}");
    assert!(
        text.contains("GammaPortable_1.0.0.0.paf.exe"),
        "json: {text}"
    );
    assert!(
        !text.contains("OldPortable_0.1.0.0.paf.exe"),
        "json: {text}"
    );
    assert!(out.join("App/AppInfo/appinfo.ini").is_file());

    // Text mode reports the package and drops the "Next:" line.
    let out2 = dir.join("GammaPortable2");
    let mut args = paf_tree_cmd(&dir, &out2, &payload);
    args.push("--invoke-installer".into());
    args.push(installer.to_string_lossy().into());
    let (code, text) = run_paf_cli(&args);
    assert_eq!(code, crimsoninstall::bundle::EXIT_OK, "output: {text}");
    assert!(text.contains("PAF packages:"), "text: {text}");
    assert!(
        text.contains("GammaPortable2_1.0.0.0.paf.exe"),
        "text: {text}"
    );
    assert!(!text.contains("Next:"), "text: {text}");

    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&payload);
}

#[test]
fn paf_tree_invoke_installer_failures() {
    let dir = std::env::temp_dir().join(format!("ci-paf-invoke-err-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("mkdir");
    let payload = payload_dir("invokeerr");
    std::fs::write(
        dir.join("installer.toml"),
        "program_name = \"Gamma\"\nversion = \"1.0\"\nexe_name = \"Gamma.exe\"\n",
    )
    .expect("manifest");
    let out = dir.join("GammaPortable");

    // Installer exits non-zero: io error, but the tree stays valid.
    let failing = write_fake_installer(&dir, "failing-installer", false);
    let mut args = paf_tree_cmd(&dir, &out, &payload);
    args.push("--invoke-installer".into());
    args.push(failing.to_string_lossy().into());
    let (code, text) = run_paf_cli(&args);
    assert_eq!(code, crimsoninstall::bundle::EXIT_IO, "output: {text}");
    assert!(text.contains("still valid"), "text: {text}");
    assert!(out.join("App/AppInfo/appinfo.ini").is_file());

    // Installer path does not exist: io error, same tree guarantee.
    let out2 = dir.join("GammaPortable2");
    let missing = dir.join("no-such-installer");
    let mut args = paf_tree_cmd(&dir, &out2, &payload);
    args.push("--invoke-installer".into());
    args.push(missing.to_string_lossy().into());
    let (code, text) = run_paf_cli(&args);
    assert_eq!(code, crimsoninstall::bundle::EXIT_IO, "output: {text}");
    assert!(text.contains("cannot run installer"), "text: {text}");
    assert!(out2.join("App/AppInfo/appinfo.ini").is_file());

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

// ------------------------------------------------- v0.7.0: paf additions

fn png_blob(width: u32, seed: u8) -> Vec<u8> {
    // A structurally-plausible PNG stub: signature + IHDR length/type
    // + width/height + filler. The extractor only checks the signature.
    let mut v = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    v.extend_from_slice(&13u32.to_be_bytes());
    v.extend_from_slice(b"IHDR");
    v.extend_from_slice(&width.to_be_bytes());
    v.extend_from_slice(&64u32.to_be_bytes());
    v.push(seed);
    v
}

fn ico_file(images: &[(u8, Vec<u8>)]) -> Vec<u8> {
    // (width byte, data); height mirrors width (0 => 256).
    let mut out = Vec::new();
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&(images.len() as u16).to_le_bytes());
    let mut offset = 6 + images.len() * 16;
    for (w, data) in images {
        out.push(*w);
        out.push(*w);
        out.push(0);
        out.push(0);
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&32u16.to_le_bytes());
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(&(offset as u32).to_le_bytes());
        offset += data.len();
    }
    for (_, data) in images {
        out.extend_from_slice(data);
    }
    out
}

#[test]
fn installer_ini_from_close_exe_and_name() {
    let cfg = sample_cfg();
    let mut paf = PafOptions::from_config(&cfg).expect("paf");
    assert_eq!(installer_ini(&paf), None, "no close_exe -> no file");

    paf.close_exe = paf.start.clone();
    assert_eq!(
        installer_ini(&paf),
        None,
        "close_exe == Start -> the installer checks it anyway"
    );

    paf.close_exe = "App\\Gamma\\helper.exe".to_string();
    assert_eq!(
        installer_ini(&paf),
        Some("[CheckRunning]\r\nCloseEXE=App\\Gamma\\helper.exe\r\n".to_string())
    );
    paf.close_name = "Gamma Helper".to_string();
    assert_eq!(
        installer_ini(&paf),
        Some(
            "[CheckRunning]\r\nCloseEXE=App\\Gamma\\helper.exe\r\nCloseName=Gamma Helper\r\n"
                .to_string()
        )
    );

    // Parsing: keys land in PafOptions, unknown keys still error.
    let parsed = parse_paf_section(
        "program_name = \"Gamma\"\nversion = \"3.1\"\nexe_name = \"Gamma.exe\"\n[paf]\nclose_exe = \"App\\\\Gamma\\\\helper.exe\"\nclose_name = \"Gamma Helper\"\n",
        &cfg,
    )
    .expect("paf");
    assert_eq!(parsed.close_exe, "App\\Gamma\\helper.exe");
    assert_eq!(parsed.close_name, "Gamma Helper");
    let err = parse_paf_section("[paf]\nclose_exe2 = 1\n", &cfg).expect_err("unknown key");
    assert!(err.contains("unknown [paf] key: close_exe2"), "err: {err}");
}

#[test]
fn png_frames_extracted_from_ico() {
    let png128 = png_blob(128, 1);
    let png256 = png_blob(0, 2);
    let dib = b"not a png at all".to_vec();
    let images = crimsoninstall::peres::parse_ico(&ico_file(&[
        (128, png128.clone()),
        (0, png256.clone()),
        (128, png_blob(128, 3)), // duplicate width -> first wins
        (64, dib),               // BMP/DIB frame -> skipped
    ]))
    .expect("ico");
    let frames = png_frames_from_ico(&images);
    assert_eq!(
        frames,
        vec![
            ("appicon_128.png".to_string(), png128),
            ("appicon_256.png".to_string(), png256),
        ]
    );
}

#[test]
fn paf_tree_writes_png_frames_and_installer_ini() {
    let dir = std::env::temp_dir().join(format!("ci-paf-tree-v07-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("mkdir");
    let payload = payload_dir("v07payload");
    std::fs::write(
        dir.join("installer.toml"),
        "program_name = \"Gamma\"\nversion = \"3.1\"\nexe_name = \"Gamma.exe\"\nicon_file = \"icon.ico\"\n[paf]\nclose_exe = \"App\\\\Gamma\\\\Gamma.exe\"\nclose_name = \"Gamma\"\n",
    )
    .expect("manifest");
    // close_exe == Start here, so no installer.ini; use a helper exe
    // instead.
    std::fs::write(
        dir.join("installer.toml"),
        "program_name = \"Gamma\"\nversion = \"3.1\"\nexe_name = \"Gamma.exe\"\nicon_file = \"icon.ico\"\n[paf]\nclose_exe = \"App\\\\Gamma\\\\helper.exe\"\nclose_name = \"Gamma Helper\"\n",
    )
    .expect("manifest");
    let icon = ico_file(&[(128, png_blob(128, 7)), (0, png_blob(0, 8))]);
    std::fs::write(dir.join("icon.ico"), &icon).expect("icon");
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

    let ini =
        std::fs::read_to_string(out.join("App/AppInfo/installer.ini")).expect("installer.ini");
    assert_eq!(
        ini,
        "[CheckRunning]\r\nCloseEXE=App\\Gamma\\helper.exe\r\nCloseName=Gamma Helper\r\n"
    );
    let png128 = std::fs::read(out.join("App/AppInfo/appicon_128.png")).expect("png 128");
    assert!(png128.starts_with(&[0x89, b'P', b'N', b'G']));
    assert_eq!(
        std::fs::read(out.join("App/AppInfo/appicon_256.png"))
            .expect("png 256")
            .len(),
        png_blob(0, 8).len()
    );
    assert!(out.join("App/AppInfo/appicon.ico").is_file());

    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&payload);
}
