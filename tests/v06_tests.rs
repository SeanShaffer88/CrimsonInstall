//! v0.6.0 tests: PE resource stamping in pack mode (VERSIONINFO +
//! project icon), pack/strip semantics on stamped stubs, `--no-stamp`
//! pristine identity, and the slim Uninstall.exe for packed installs.
//!
//! The stub fixture is a synthetic PE built in this file with the
//! library's own resource writer: `.rsrc` (RT_ICON / RT_GROUP_ICON /
//! RT_VERSION / RT_MANIFEST) followed by a `.reloc` section, mirroring
//! the real stub's layout.

use crimsoninstall::bundle::{
    build_packed, build_packed_stamped, find_bundle, run_bundle_cli, source_from_bytes, stamp_stub,
    uninstaller_bytes, StampOptions, EXIT_OK,
};
use crimsoninstall::install::{perform_install, perform_uninstall, InstallLog, InstallOptions};
use crimsoninstall::peres::{
    group_icon_blob, ico_size_label, parse_ico, resource_data, resource_summary, stamp_pe,
    version_info_blob, IcoImage, ResKey, ResNode, StampIdentity, RT_GROUP_ICON, RT_ICON,
    RT_MANIFEST, RT_VERSION,
};
use crimsoninstall::{parse_config, InstallerConfig, Scope};
use std::path::{Path, PathBuf};

// ------------------------------------------------------------- fixtures

/// A BMP-format (DIB) icon image of `size`x`size`, 32 bpp, filled with
/// a recognizable seed byte. Structurally a BITMAPINFOHEADER + XOR
/// mask + AND mask, like a real .ico entry.
fn dib_image(size: u32, seed: u8) -> Vec<u8> {
    let xor_len = (size * size * 4) as usize;
    let and_row = (size.div_ceil(32) * 4) as usize;
    let and_len = and_row * size as usize;
    let mut v = Vec::with_capacity(40 + xor_len + and_len);
    v.extend_from_slice(&40u32.to_le_bytes()); // biSize
    v.extend_from_slice(&size.to_le_bytes()); // biWidth
    v.extend_from_slice(&(size * 2).to_le_bytes()); // biHeight (XOR + AND)
    v.extend_from_slice(&1u16.to_le_bytes()); // biPlanes
    v.extend_from_slice(&32u16.to_le_bytes()); // biBitCount
    v.extend_from_slice(&0u32.to_le_bytes()); // biCompression
    v.extend_from_slice(&((xor_len + and_len) as u32).to_le_bytes());
    v.extend_from_slice(&[0; 16]); // ppm + palette counts
    v.extend(std::iter::repeat_n(seed, xor_len));
    v.extend(std::iter::repeat_n(0, and_len));
    v
}

/// Serialize images into an `.ico` file.
fn ico_file(images: &[(u8, u8, Vec<u8>)]) -> Vec<u8> {
    // (width byte, height byte, data)
    let mut out = Vec::new();
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&(images.len() as u16).to_le_bytes());
    let mut offset = 6 + images.len() * 16;
    for (w, h, data) in images {
        out.push(*w);
        out.push(*h);
        out.push(0);
        out.push(0);
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&32u16.to_le_bytes());
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(&(offset as u32).to_le_bytes());
        offset += data.len();
    }
    for (_, _, data) in images {
        out.extend_from_slice(data);
    }
    out
}

fn leaf(data: Vec<u8>) -> ResNode {
    let mut lang = ResNode::Dir(Vec::new());
    lang_set(&mut lang, data);
    lang
}

fn lang_set(dir: &mut ResNode, data: Vec<u8>) {
    if let ResNode::Dir(entries) = dir {
        entries.push((ResKey::Id(1033), ResNode::Data(data, 0)));
    }
}

fn type_node(id: u16, children: Vec<(u16, ResNode)>) -> (ResKey, ResNode) {
    let mut by_id = ResNode::Dir(Vec::new());
    if let ResNode::Dir(entries) = &mut by_id {
        for (cid, node) in children {
            entries.push((ResKey::Id(cid), node));
        }
    }
    (ResKey::Id(id), by_id)
}

const MANIFEST: &[u8] = b"<?xml version=\"1.0\"?><assembly>fixture manifest</assembly>";

fn stub_icon_images() -> Vec<IcoImage> {
    vec![
        IcoImage {
            width: 16,
            height: 16,
            color_count: 0,
            planes: 1,
            bit_count: 32,
            data: dib_image(16, 0x11),
        },
        IcoImage {
            width: 32,
            height: 32,
            color_count: 0,
            planes: 1,
            bit_count: 32,
            data: dib_image(32, 0x22),
        },
    ]
}

fn project_icon_images() -> Vec<IcoImage> {
    vec![
        IcoImage {
            width: 16,
            height: 16,
            color_count: 0,
            planes: 1,
            bit_count: 32,
            data: dib_image(16, 0xA1),
        },
        IcoImage {
            width: 48,
            height: 48,
            color_count: 0,
            planes: 1,
            bit_count: 32,
            data: dib_image(48, 0xA2),
        },
        IcoImage {
            width: 0, // 256
            height: 0,
            color_count: 0,
            planes: 1,
            bit_count: 32,
            // PNG-stored entry: signature + filler, copied as stored.
            data: {
                let mut d = b"\x89PNG\r\n\x1a\n".to_vec();
                d.extend(std::iter::repeat_n(0x5A, 900));
                d
            },
        },
    ]
}

/// Build a minimal PE32+ with `.rsrc` at RVA 0x1000 and `.reloc` at
/// RVA 0x2000, like the real stub. `version`/`icon` seed the tree.
fn synthetic_stub(version_blob: &[u8], images: &[IcoImage]) -> Vec<u8> {
    let mut icon_children: Vec<(u16, ResNode)> = Vec::new();
    for (i, img) in images.iter().enumerate() {
        icon_children.push((1 + i as u16, leaf(img.data.clone())));
    }
    let root = ResNode::Dir(vec![
        type_node(RT_ICON, icon_children),
        type_node(RT_GROUP_ICON, vec![(1, leaf(group_icon_blob(images, 1)))]),
        type_node(RT_VERSION, vec![(1, leaf(version_blob.to_vec()))]),
        type_node(RT_MANIFEST, vec![(1, leaf(MANIFEST.to_vec()))]),
    ]);
    let rsrc = crimsoninstall::peres::build_resource_section(&root, 0x1000);

    let file_align = 0x200usize;
    let headers_len = 0x80 + 4 + 20 + 240 + 2 * 40;
    let rsrc_raw = 0x200usize;
    let rsrc_raw_size = rsrc.len().div_ceil(file_align) * file_align;
    let reloc_raw = rsrc_raw + rsrc_raw_size;
    let reloc_content: Vec<u8> = (0..0x10).map(|_| 0xABu8).collect();

    let mut pe = vec![0u8; reloc_raw + file_align];
    pe[0] = b'M';
    pe[1] = b'Z';
    pe[0x3C..0x40].copy_from_slice(&0x80u32.to_le_bytes());
    pe[0x80..0x84].copy_from_slice(b"PE\0\0");
    let coff = 0x84;
    pe[coff..coff + 2].copy_from_slice(&0x8664u16.to_le_bytes());
    pe[coff + 2..coff + 4].copy_from_slice(&2u16.to_le_bytes());
    pe[coff + 16..coff + 18].copy_from_slice(&240u16.to_le_bytes());
    let opt = coff + 20;
    pe[opt..opt + 2].copy_from_slice(&0x20Bu16.to_le_bytes());
    pe[opt + 32..opt + 36].copy_from_slice(&0x1000u32.to_le_bytes()); // SectionAlignment
    pe[opt + 36..opt + 40].copy_from_slice(&(file_align as u32).to_le_bytes());
    pe[opt + 56..opt + 60].copy_from_slice(&0x3000u32.to_le_bytes()); // SizeOfImage
    pe[opt + 60..opt + 64].copy_from_slice(&0x200u32.to_le_bytes()); // SizeOfHeaders
    pe[opt + 64..opt + 68].copy_from_slice(&0xDEAD_BEEFu32.to_le_bytes()); // CheckSum
    pe[opt + 108..opt + 112].copy_from_slice(&16u32.to_le_bytes()); // NumberOfRvaAndSizes
    let dd = opt + 112 + 2 * 8; // resource directory entry
    pe[dd..dd + 4].copy_from_slice(&0x1000u32.to_le_bytes());
    pe[dd + 4..dd + 8].copy_from_slice(&(rsrc.len() as u32).to_le_bytes());
    let sec = opt + 240;
    let write_section =
        |pe: &mut [u8], at: usize, name: &[u8; 8], va: u32, vs: u32, raw: u32, raw_size: u32| {
            pe[at..at + 8].copy_from_slice(name);
            pe[at + 8..at + 12].copy_from_slice(&vs.to_le_bytes());
            pe[at + 12..at + 16].copy_from_slice(&va.to_le_bytes());
            pe[at + 16..at + 20].copy_from_slice(&raw_size.to_le_bytes());
            pe[at + 20..at + 24].copy_from_slice(&raw.to_le_bytes());
        };
    write_section(
        &mut pe,
        sec,
        b".rsrc\0\0\0",
        0x1000,
        rsrc.len() as u32,
        rsrc_raw as u32,
        rsrc_raw_size as u32,
    );
    write_section(
        &mut pe,
        sec + 40,
        b".reloc\0\0",
        0x2000,
        reloc_content.len() as u32,
        reloc_raw as u32,
        file_align as u32,
    );
    assert!(headers_len <= rsrc_raw);
    pe[rsrc_raw..rsrc_raw + rsrc.len()].copy_from_slice(&rsrc);
    pe[reloc_raw..reloc_raw + reloc_content.len()].copy_from_slice(&reloc_content);
    pe
}

fn stub_pe() -> Vec<u8> {
    let blob = version_info_blob(
        "StubApp Setup",
        "StubApp",
        "0.1",
        "0.1",
        "Stub Co",
        "stub.exe",
    );
    synthetic_stub(&blob, &stub_icon_images())
}

fn project_cfg() -> InstallerConfig {
    parse_config(
        "program_name = \"FixApp\"\nversion = \"1.2\"\nexe_name = \"FixApp.exe\"\npublisher = \"Fix Publisher\"\nicon_file = \"icon.ico\"\n",
    )
    .expect("cfg")
}

fn identity() -> StampIdentity {
    StampIdentity {
        file_description: "FixApp Setup".to_string(),
        product_name: "FixApp".to_string(),
        file_version: "1.2".to_string(),
        product_version: "1.2".to_string(),
        company_name: "Fix Publisher".to_string(),
        original_filename: "FixApp-v1.2-x64-Setup.exe".to_string(),
    }
}

fn version_map(pe: &[u8]) -> Vec<(String, String)> {
    resource_summary(pe).expect("summary").version_strings
}

fn get<'a>(m: &'a [(String, String)], k: &str) -> Option<&'a str> {
    m.iter().find(|(key, _)| key == k).map(|(_, v)| v.as_str())
}

// ------------------------------------------------------------- stamping

#[test]
fn stamp_replaces_version_and_icon_preserves_manifest() {
    let stub = stub_pe();
    let images = project_icon_images();
    let stamped = stamp_pe(&stub, &identity(), Some(&images)).expect("stamp");
    let m = version_map(&stamped);
    assert_eq!(get(&m, "FileDescription"), Some("FixApp Setup"));
    assert_eq!(get(&m, "ProductName"), Some("FixApp"));
    assert_eq!(get(&m, "FileVersion"), Some("1.2"));
    assert_eq!(get(&m, "ProductVersion"), Some("1.2"));
    assert_eq!(get(&m, "CompanyName"), Some("Fix Publisher"));
    assert_eq!(
        get(&m, "OriginalFilename"),
        Some("FixApp-v1.2-x64-Setup.exe")
    );
    // Icon bytes match the fixture per size, ids in entry order.
    for (i, img) in images.iter().enumerate() {
        let data = resource_data(&stamped, RT_ICON, 1 + i as u16).expect("icon leaf");
        assert_eq!(data, img.data, "icon image {i}");
    }
    // The stub's second icon (32x32) is gone: no id beyond the fixture's.
    assert!(resource_data(&stamped, RT_ICON, 4).is_none());
    let group = resource_data(&stamped, RT_GROUP_ICON, 1).expect("group");
    assert_eq!(group, group_icon_blob(&images, 1));
    let summary = resource_summary(&stamped).expect("summary");
    assert_eq!(
        summary.icon_sizes,
        vec![
            ico_size_label(16, 16),
            ico_size_label(48, 48),
            ico_size_label(0, 0)
        ]
    );
    // Manifest preserved byte-for-byte.
    let manifest = resource_data(&stamped, RT_MANIFEST, 1).expect("manifest");
    assert_eq!(manifest, MANIFEST);
    // Checksum zeroed.
    let opt = 0x84 + 20;
    assert_eq!(&stamped[opt + 64..opt + 68], &[0, 0, 0, 0]);
}

#[test]
fn stamp_without_icon_keeps_stub_icon() {
    let stub = stub_pe();
    let stamped = stamp_pe(&stub, &identity(), None).expect("stamp");
    let before = resource_summary(&stub).expect("s");
    let after = resource_summary(&stamped).expect("s");
    assert_eq!(after.group_icon, before.group_icon);
    assert_eq!(get(&version_map(&stamped), "ProductName"), Some("FixApp"));
}

#[test]
fn stamp_is_idempotent() {
    let stub = stub_pe();
    let images = project_icon_images();
    let once = stamp_pe(&stub, &identity(), Some(&images)).expect("stamp 1");
    let twice = stamp_pe(&once, &identity(), Some(&images)).expect("stamp 2");
    assert_eq!(once, twice, "re-stamping must not grow or drift");
}

#[test]
fn stamp_growth_shifts_following_section() {
    // Stub icon: one tiny image. Project icon: much larger -> .rsrc
    // outgrows its raw size and .reloc must shift, staying parseable.
    let small = vec![IcoImage {
        width: 16,
        height: 16,
        color_count: 0,
        planes: 1,
        bit_count: 32,
        data: dib_image(16, 0x07),
    }];
    let blob = version_info_blob(
        "StubApp Setup",
        "StubApp",
        "0.1",
        "0.1",
        "Stub Co",
        "stub.exe",
    );
    let stub = synthetic_stub(&blob, &small);
    let images = project_icon_images();
    let stamped = stamp_pe(&stub, &identity(), Some(&images)).expect("stamp");
    assert!(
        stamped.len() > stub.len(),
        "growth expected: {} vs {}",
        stamped.len(),
        stub.len()
    );
    // Everything still reads back through the shifted layout.
    let manifest = resource_data(&stamped, RT_MANIFEST, 1).expect("manifest");
    assert_eq!(manifest, MANIFEST);
    assert_eq!(
        resource_data(&stamped, RT_ICON, 3).expect("big icon"),
        images[2].data
    );
    assert_eq!(get(&version_map(&stamped), "FileVersion"), Some("1.2"));
    // The .reloc content survived the shift (16 bytes of 0xAB).
    assert!(
        stamped.windows(16).any(|w| w.iter().all(|b| *b == 0xAB)),
        "reloc content lost in shift"
    );
    // And re-stamping the grown PE is stable.
    let twice = stamp_pe(&stamped, &identity(), Some(&images)).expect("stamp 2");
    assert_eq!(twice, stamped);
}

#[test]
fn ico_parse_round_trip() {
    let images = project_icon_images();
    let bytes = ico_file(
        &images
            .iter()
            .map(|i| (i.width, i.height, i.data.clone()))
            .collect::<Vec<_>>(),
    );
    let parsed = parse_ico(&bytes).expect("parse ico");
    assert_eq!(parsed, images);
    assert!(parse_ico(b"MZ not an icon").is_err());
    assert!(parse_ico(&[]).is_err());
}

// ------------------------------------------------------------- pack flow

fn entries() -> Vec<(String, Vec<u8>)> {
    vec![
        ("FixApp.exe".to_string(), b"fix-bytes".to_vec()),
        ("data/note.txt".to_string(), b"note".to_vec()),
    ]
}

#[test]
fn packed_stamped_end_to_end_and_slim_uninstaller() {
    let stub = stub_pe();
    let cfg = project_cfg();
    let images = project_icon_images();
    let stamp = StampOptions {
        enabled: true,
        icon: Some(images.clone()),
    };
    let packed = build_packed_stamped(
        &stub,
        &cfg,
        "MIT License\n",
        &entries(),
        "FixApp-v1.2-x64-Setup.exe",
        &stamp,
    )
    .expect("pack stamped");
    // Bundle parses off the stamped stub.
    let found = find_bundle(&packed).expect("footer");
    let stamped_stub = stamp_stub(&stub, &cfg, "FixApp-v1.2-x64-Setup.exe", &stamp).expect("stamp");
    assert_eq!(found.stub_len, stamped_stub.len());
    assert_eq!(&packed[..found.stub_len], stamped_stub.as_slice());
    let (cfg2, blob, _) = source_from_bytes(&packed).expect("source");
    assert_eq!(cfg2, cfg);
    // Stamped identity reads back from the packed exe.
    let m = version_map(&packed);
    assert_eq!(get(&m, "ProductName"), Some("FixApp"));
    assert_eq!(
        get(&m, "OriginalFilename"),
        Some("FixApp-v1.2-x64-Setup.exe")
    );
    assert_eq!(
        resource_data(&packed, RT_ICON, 2).expect("icon"),
        images[1].data
    );

    // Install from the packed bytes, with the packed exe as self_exe:
    // Uninstall.exe must be the stamped stub plus a config-only bundle.
    let root = std::env::temp_dir().join(format!("ci-v06-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).expect("mkdir");
    let self_path = root.join("FixApp-v1.2-x64-Setup.exe");
    std::fs::write(&self_path, &packed).expect("write packed");
    let target = root.join("installed");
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
        &self_path,
        false,
        &mut log,
    )
    .expect("install from stamped packed bytes");
    assert!(rep.install_dir.join("FixApp.exe").exists());
    let uninst = std::fs::read(rep.install_dir.join("Uninstall.exe")).expect("uninstaller");
    assert_eq!(
        &uninst[..stamped_stub.len()],
        stamped_stub.as_slice(),
        "uninstaller copy starts with the stamped stub"
    );
    assert!(uninst.len() < packed.len());
    // The copy resolves the real project config (v0.15.0): uninstall
    // tasks and data folders apply from the copy exactly as from Setup.
    let (ucfg, _, _) = source_from_bytes(&uninst).expect("copy source");
    assert_eq!(ucfg, cfg);
    // The slim copy still carries the stamped identity.
    assert_eq!(get(&version_map(&uninst), "ProductName"), Some("FixApp"));

    // Uninstall completes (the slim copy is the same operations).
    let mut log = InstallLog::new(None);
    let dir = perform_uninstall(
        &cfg2,
        Scope::User,
        Path::new("/unused/local"),
        Path::new("/unused/pf"),
        Some(&target),
        false,
        &mut log,
    )
    .expect("uninstall");
    assert!(!dir.join("FixApp.exe").exists());
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn uninstaller_bytes_falls_back_to_full_copy() {
    let plain = stub_pe();
    assert_eq!(uninstaller_bytes(&plain), plain);
    let garbage = b"not a pe at all".to_vec();
    assert_eq!(uninstaller_bytes(&garbage), garbage);
}

#[test]
fn strip_returns_stamped_stub_and_repack_is_stable() {
    let stub = stub_pe();
    let cfg = project_cfg();
    let stamp = StampOptions {
        enabled: true,
        icon: Some(project_icon_images()),
    };
    let packed = build_packed_stamped(
        &stub,
        &cfg,
        "MIT\n",
        &entries(),
        "FixApp-v1.2-x64-Setup.exe",
        &stamp,
    )
    .expect("pack");
    let found = find_bundle(&packed).expect("footer");
    let stripped = &packed[..found.stub_len];
    let expected = stamp_stub(&stub, &cfg, "FixApp-v1.2-x64-Setup.exe", &stamp).expect("stamp");
    assert_eq!(
        stripped,
        expected.as_slice(),
        "strip returns the stamped stub"
    );
    // Re-packing the stripped (already stamped) stub: prefix identical.
    let repacked = build_packed_stamped(
        stripped,
        &cfg,
        "MIT\n",
        &entries(),
        "FixApp-v1.2-x64-Setup.exe",
        &stamp,
    )
    .expect("repack");
    let found2 = find_bundle(&repacked).expect("footer 2");
    assert_eq!(&repacked[..found2.stub_len], stripped);
    assert_eq!(repacked, packed, "strip -> pack is a byte identity");
}

#[test]
fn no_stamp_pack_strip_identity_via_cli() {
    let dir = std::env::temp_dir().join(format!("ci-v06-cli-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("payload")).expect("mkdir");
    std::fs::write(dir.join("payload/FixApp.exe"), b"fix").expect("payload");
    std::fs::write(
        dir.join("installer.toml"),
        "program_name = \"FixApp\"\nversion = \"1.2\"\nexe_name = \"FixApp.exe\"\npublisher = \"Fix Publisher\"\nicon_file = \"icon.ico\"\nlicense_file = \"license.txt\"\n",
    )
    .expect("manifest");
    std::fs::write(dir.join("license.txt"), "MIT License\n").expect("license");
    let images = project_icon_images();
    let ico = ico_file(
        &images
            .iter()
            .map(|i| (i.width, i.height, i.data.clone()))
            .collect::<Vec<_>>(),
    );
    std::fs::write(dir.join("icon.ico"), &ico).expect("icon");
    let stub = stub_pe();
    std::fs::write(dir.join("stub.exe"), &stub).expect("stub");
    let manifest = dir.join("installer.toml").to_string_lossy().to_string();
    let payload = dir.join("payload").to_string_lossy().to_string();
    let stubp = dir.join("stub.exe").to_string_lossy().to_string();

    // Default pack: stamped.
    let out = dir.join("FixApp-v1.2-x64-Setup.exe");
    let (code, text) = run_bundle_cli(&[
        "pack".into(),
        "--manifest".into(),
        manifest.clone(),
        "--payload".into(),
        payload.clone(),
        "--stub".into(),
        stubp.clone(),
        "--out".into(),
        out.to_string_lossy().into(),
        "--json".into(),
    ]);
    assert_eq!(code, EXIT_OK, "pack: {text}");
    assert!(
        text.contains("\"stamped\":{\"version\":true,\"icon\":true}"),
        "pack json: {text}"
    );
    let packed = std::fs::read(&out).expect("packed");
    assert_eq!(get(&version_map(&packed), "ProductName"), Some("FixApp"));
    // inspect reports the stamped identity.
    let (code, text) = run_bundle_cli(&[
        "inspect".into(),
        out.to_string_lossy().into(),
        "--json".into(),
    ]);
    assert_eq!(code, EXIT_OK);
    assert!(text.contains("\"version_info\""), "inspect json: {text}");
    assert!(
        text.contains("\"ProductName\":\"FixApp\""),
        "inspect json: {text}"
    );
    assert!(
        text.contains("\"FileVersion\":\"1.2\""),
        "inspect json: {text}"
    );
    assert!(
        text.contains("\"OriginalFilename\":\"FixApp-v1.2-x64-Setup.exe\""),
        "inspect json: {text}"
    );
    // strip returns the stamped stub, not the pristine one.
    let stripped_path = dir.join("stripped.exe");
    let (code, _) = run_bundle_cli(&[
        "strip".into(),
        out.to_string_lossy().into(),
        "--out".into(),
        stripped_path.to_string_lossy().into(),
    ]);
    assert_eq!(code, EXIT_OK);
    let stripped = std::fs::read(&stripped_path).expect("stripped");
    assert_ne!(stripped, stub);
    assert_eq!(get(&version_map(&stripped), "ProductName"), Some("FixApp"));

    // --no-stamp: pack/strip identity with the pristine stub holds.
    let out2 = dir.join("FixApp-nostamp.exe");
    let (code, text) = run_bundle_cli(&[
        "pack".into(),
        "--manifest".into(),
        manifest,
        "--payload".into(),
        payload,
        "--stub".into(),
        stubp,
        "--out".into(),
        out2.to_string_lossy().into(),
        "--no-stamp".into(),
        "--json".into(),
    ]);
    assert_eq!(code, EXIT_OK, "pack --no-stamp: {text}");
    assert!(
        text.contains("\"stamped\":{\"version\":false,\"icon\":false}"),
        "json: {text}"
    );
    let stripped2_path = dir.join("stripped2.exe");
    let (code, _) = run_bundle_cli(&[
        "strip".into(),
        out2.to_string_lossy().into(),
        "--out".into(),
        stripped2_path.to_string_lossy().into(),
    ]);
    assert_eq!(code, EXIT_OK);
    assert_eq!(std::fs::read(&stripped2_path).expect("stripped2"), stub);
    // And the plain library pack never stamps.
    let cfg = project_cfg();
    let plain = build_packed(&stub, &cfg, "MIT\n", &entries()).expect("plain pack");
    let f = find_bundle(&plain).expect("footer");
    assert_eq!(&plain[..f.stub_len], stub.as_slice());
    let _ = std::fs::remove_dir_all(&dir);
    let _ = PathBuf::new();
}

// ------------------------------------------------- directory order

/// One resource-directory entry key, as serialized in the raw bytes.
#[derive(Debug, PartialEq)]
enum RawEnt {
    Name(Vec<u16>),
    Id(u16),
}

/// Walk every resource directory of a PE in serialized order, reading
/// the raw .rsrc bytes (not the library's tree model), and return each
/// directory's entry keys in file order.
fn raw_resource_dirs(pe: &[u8]) -> Vec<Vec<RawEnt>> {
    let u16_at = |b: &[u8], off: usize| u16::from_le_bytes(b[off..off + 2].try_into().unwrap());
    let u32_at = |b: &[u8], off: usize| u32::from_le_bytes(b[off..off + 4].try_into().unwrap());
    let e_lfanew = u32_at(pe, 0x3C) as usize;
    let coff = e_lfanew + 4;
    let nsec = u16_at(pe, coff + 2) as usize;
    let opt_size = u16_at(pe, coff + 16) as usize;
    let opt = coff + 20;
    let dd = opt + 112 + 2 * 8; // resource data directory (index 2)
    let rsrc_rva = u32_at(pe, dd);
    let sec0 = opt + opt_size;
    let mut base = 0usize;
    for i in 0..nsec {
        let s = sec0 + i * 40;
        let vs = u32_at(pe, s + 8);
        let va = u32_at(pe, s + 12);
        let raw = u32_at(pe, s + 20);
        if rsrc_rva >= va && rsrc_rva < va + vs.max(1) {
            base = (raw + (rsrc_rva - va)) as usize;
            break;
        }
    }
    assert!(base > 0, "resource section located");
    fn walk(pe: &[u8], base: usize, off: usize, out: &mut Vec<Vec<RawEnt>>) {
        let u16_at = |b: &[u8], o: usize| u16::from_le_bytes(b[o..o + 2].try_into().unwrap());
        let u32_at = |b: &[u8], o: usize| u32::from_le_bytes(b[o..o + 4].try_into().unwrap());
        let named = u16_at(pe, base + off + 12) as usize;
        let ids = u16_at(pe, base + off + 14) as usize;
        let mut ents = Vec::new();
        let mut subdirs = Vec::new();
        for i in 0..named + ids {
            let e = base + off + 16 + i * 8;
            let name_field = u32_at(pe, e);
            let off_field = u32_at(pe, e + 4);
            if name_field & 0x8000_0000 != 0 {
                let so = base + (name_field & 0x7FFF_FFFF) as usize;
                let len = u16_at(pe, so) as usize;
                let units: Vec<u16> = (0..len).map(|j| u16_at(pe, so + 2 + j * 2)).collect();
                ents.push(RawEnt::Name(units));
            } else {
                ents.push(RawEnt::Id(name_field as u16));
            }
            if off_field & 0x8000_0000 != 0 {
                subdirs.push((off_field & 0x7FFF_FFFF) as usize);
            }
        }
        out.push(ents);
        for sd in subdirs {
            walk(pe, base, sd, out);
        }
    }
    let mut out = Vec::new();
    walk(pe, base, 0, &mut out);
    out
}

#[test]
fn stamped_resource_directories_are_in_loader_order() {
    // Regression (v0.6.1): stamp_pe removed and re-added RT_ICON, so
    // the rebuilt root directory came out 14, 16, 24, 3. The Windows
    // resource loader binary-searches ID entries, missed RT_ICON, and
    // the packed installer showed the generic icon even though the
    // icon bytes were stamped correctly. Every directory must
    // serialize named entries first (ordinal order), then ID entries
    // strictly ascending.
    let stub = stub_pe();
    let images = project_icon_images();
    let stamped = stamp_pe(&stub, &identity(), Some(&images)).expect("stamp");
    let dirs = raw_resource_dirs(&stamped);
    assert!(dirs.len() > 1, "fixture has nested directories");
    let root_ids: Vec<u16> = dirs[0]
        .iter()
        .map(|e| match e {
            RawEnt::Id(id) => *id,
            RawEnt::Name(_) => panic!("root entries are IDs in this fixture"),
        })
        .collect();
    assert_eq!(
        root_ids,
        vec![RT_ICON, RT_GROUP_ICON, RT_VERSION, RT_MANIFEST],
        "root directory in ascending type order"
    );
    for dir in &dirs {
        let mut seen_id = false;
        let mut prev_id: Option<u16> = None;
        let mut prev_name: Option<&Vec<u16>> = None;
        for ent in dir {
            match ent {
                RawEnt::Name(units) => {
                    assert!(!seen_id, "named entry after an ID entry");
                    if let Some(p) = prev_name {
                        assert!(p.as_slice() < units.as_slice(), "names in ordinal order");
                    }
                    prev_name = Some(units);
                }
                RawEnt::Id(id) => {
                    seen_id = true;
                    if let Some(p) = prev_id {
                        assert!(p < *id, "ID entries strictly ascending");
                    }
                    prev_id = Some(*id);
                }
            }
        }
    }
}
