//! Packager-mode tests (v0.2.0): hashes, bundle round-trips, and the
//! end-to-end proof that packed bundles install different projects
//! through the existing operations.

use crimsoninstall::bundle::{
    build_packed, crc32, find_bundle, run_bundle_cli, serialize_config, sha256_hex,
    source_from_bytes, EXIT_OK, EXIT_USAGE,
};
use crimsoninstall::install::{perform_install, InstallLog, InstallOptions};
use crimsoninstall::{pack_archive, parse_config};
use std::path::{Path, PathBuf};

fn fake_stub() -> Vec<u8> {
    // Arbitrary bytes — pack must not care the stub is not a real PE.
    let mut v = b"MZ-fake-stub-for-tests".to_vec();
    v.extend((0u8..=255).cycle().take(4096));
    v
}

fn sample_cfg() -> crimsoninstall::InstallerConfig {
    parse_config(
        "program_name = \"Gamma\"\nversion = \"3.1\"\ntagline = \"G app\"\nexe_name = \"Gamma.exe\"\npublisher = \"Sean Shaffer\"\ndefault_scope = \"system\"\nshow_autostart = true\nshow_tray = true\nshow_minimized = false\n",
    )
    .expect("cfg")
}

#[test]
fn sha256_known_vectors() {
    assert_eq!(
        sha256_hex(b"abc"),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    assert_eq!(
        sha256_hex(b""),
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    );
    assert_eq!(
        sha256_hex(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"),
        "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
    );
}

#[test]
fn crc32_known_vector() {
    assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
    assert_eq!(crc32(b""), 0);
}

#[test]
fn config_serialize_round_trip() {
    let cfg = sample_cfg();
    let text = serialize_config(&cfg);
    assert_eq!(parse_config(&text).expect("reparse"), cfg);
}

#[test]
fn pack_inspect_round_trip_on_fake_stub() {
    let stub = fake_stub();
    let cfg = sample_cfg();
    let entries = vec![
        ("Gamma.exe".to_string(), b"gamma-bytes".to_vec()),
        ("data/x.txt".to_string(), b"x".to_vec()),
    ];
    let packed = build_packed(&stub, &cfg, "MIT License\n", &entries).expect("pack");
    let found = find_bundle(&packed).expect("footer found");
    assert_eq!(found.stub_len, stub.len());
    assert_eq!(&packed[..stub.len()], stub.as_slice());
    let (cfg2, blob, lic) = source_from_bytes(&packed).expect("source");
    assert_eq!(cfg2, cfg);
    assert_eq!(lic.as_deref(), Some("MIT License\n"));
    let entries2 = crimsoninstall::unpack_archive(&blob).expect("unpack");
    assert!(entries2.iter().any(|(p, _)| p == "Gamma.exe"));
    assert!(entries2.iter().any(|(p, _)| p == ".crimson/config.toml"));
}

#[test]
fn pack_refuses_bundled_stub() {
    let stub = fake_stub();
    let cfg = sample_cfg();
    let packed = build_packed(&stub, &cfg, "L", &[]).expect("pack");
    assert!(build_packed(&packed, &cfg, "L", &[]).is_err());
}

#[test]
fn corrupt_crc_is_rejected() {
    let stub = fake_stub();
    let cfg = sample_cfg();
    let mut packed =
        build_packed(&stub, &cfg, "L", &[("a.txt".into(), b"1".to_vec())]).expect("pack");
    // Flip a byte inside the bundle section (after the stub, before footer).
    let idx = stub.len() + 6;
    packed[idx] ^= 0xFF;
    assert!(find_bundle(&packed).is_none());
    assert!(source_from_bytes(&packed).is_none());
}

#[test]
fn pack_strip_byte_identity_via_cli() {
    let dir = std::env::temp_dir().join(format!("ci-packcli-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("payload")).expect("mkdir");
    std::fs::write(dir.join("payload/Gamma.exe"), b"gamma").expect("payload");
    std::fs::write(
        dir.join("installer.toml"),
        "program_name = \"Gamma\"\nversion = \"3.1\"\nexe_name = \"Gamma.exe\"\nlicense_file = \"license.txt\"\n",
    )
    .expect("manifest");
    std::fs::write(dir.join("license.txt"), "MIT License\n").expect("license");
    let stub = fake_stub();
    std::fs::write(dir.join("stub.exe"), &stub).expect("stub");
    let out = dir.join("Gamma-v3.1-x64-Setup.exe");
    // --no-stamp: this test's fake stub is not a PE, and its subject is
    // the pack -> strip byte identity, which since v0.6.0 is the
    // --no-stamp contract (default pack stamps PE resources first).
    let (code, text) = run_bundle_cli(&[
        "pack".into(),
        "--manifest".into(),
        dir.join("installer.toml").to_string_lossy().into(),
        "--payload".into(),
        dir.join("payload").to_string_lossy().into(),
        "--stub".into(),
        dir.join("stub.exe").to_string_lossy().into(),
        "--out".into(),
        out.to_string_lossy().into(),
        "--no-stamp".into(),
        "--json".into(),
    ]);
    assert_eq!(code, EXIT_OK, "pack output: {text}");
    assert!(text.contains("\"program_name\":\"Gamma\""), "json: {text}");

    let (code, text) = run_bundle_cli(&[
        "inspect".into(),
        out.to_string_lossy().into(),
        "--json".into(),
    ]);
    assert_eq!(code, EXIT_OK);
    assert!(text.contains("\"bundle\":true"), "inspect: {text}");
    assert!(text.contains("Gamma.exe"), "inspect: {text}");

    let stripped = dir.join("stub-again.exe");
    let (code, _) = run_bundle_cli(&[
        "strip".into(),
        out.to_string_lossy().into(),
        "--out".into(),
        stripped.to_string_lossy().into(),
    ]);
    assert_eq!(code, EXIT_OK);
    assert_eq!(std::fs::read(&stripped).expect("stripped"), stub);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn cli_usage_errors_exit_2() {
    let (code, _) = run_bundle_cli(&["bogus".into()]);
    assert_eq!(code, EXIT_USAGE);
    let (code, _) = run_bundle_cli(&["pack".into(), "--manifest".into()]);
    assert_eq!(code, EXIT_USAGE);
    let (code, _) = run_bundle_cli(&["inspect".into()]);
    assert_eq!(code, EXIT_USAGE);
}

/// End-to-end: pack two different projects onto fake stubs, then run the
/// existing install operation from each packed bundle's bytes.
#[test]
fn packed_bundles_install_two_projects() {
    let root = std::env::temp_dir().join(format!("ci-packed-e2e-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let stub = fake_stub();
    type Case<'a> = (&'a str, &'a str, &'a str, &'a [(&'a str, &'a [u8])]);
    let cases: [Case<'_>; 2] = [
        (
            "Delta",
            "1.0",
            "Delta.exe",
            &[("Delta.exe", b"delta"), ("readme.txt", b"d")],
        ),
        (
            "Echo",
            "2.0",
            "Echo.exe",
            &[("Echo.exe", b"echo"), ("lib/e.dll", b"e")],
        ),
    ];
    for (name, ver, exe, files) in cases {
        let cfg = parse_config(&format!(
            "program_name = \"{name}\"\nversion = \"{ver}\"\nexe_name = \"{exe}\"\n"
        ))
        .expect("cfg");
        let entries: Vec<(String, Vec<u8>)> = files
            .iter()
            .map(|(p, d)| (p.to_string(), d.to_vec()))
            .collect();
        let packed = build_packed(&stub, &cfg, "MIT License\n", &entries).expect("pack");
        let (cfg2, blob, _) = source_from_bytes(&packed).expect("source");
        assert_eq!(cfg2.program_name, name);

        let target = root.join(name);
        let opts = InstallOptions {
            custom_dir: Some(target.clone()),
            ..InstallOptions::default()
        };
        let mut log = InstallLog::new(None);
        let rep = perform_install(
            &cfg2,
            &opts,
            &blob,
            Path::new("/unused/local"),
            Path::new("/unused/pf"),
            Path::new("/nonexistent/installer.exe"),
            false,
            &mut log,
        )
        .expect("install from packed bundle");
        assert!(rep.install_dir.join(exe).exists());
        // The virtual .crimson entries must NOT be extracted as files.
        assert!(!rep.install_dir.join(".crimson").exists());
        let json = std::fs::read_to_string(rep.install_dir.join("install.json")).expect("json");
        assert!(json.contains(&format!("\"program_name\": \"{name}\"")));
        assert!(json.contains(&format!("\"version\": \"{ver}\"")));
    }
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn embedded_archive_still_packable() {
    // pack_archive/unpack_archive unchanged behaviour with crimson entries.
    let blob = pack_archive(&[(".crimson/config.toml".to_string(), b"x".to_vec())]);
    assert_eq!(crimsoninstall::unpack_archive(&blob).expect("u").len(), 1);
    let _ = PathBuf::new();
}
