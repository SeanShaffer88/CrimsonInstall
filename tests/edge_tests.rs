//! Host-testable edge cases: long paths, Unicode filenames, and very
//! large file counts. The shipped sample payload stays tiny on purpose;
//! these tests build their payloads in memory (and in a temp dir for
//! the extraction cases) so the archive format, the path guard and the
//! extractor are exercised at shapes no demo payload would have.
//!
//! Honest scope: these tests prove the *format and host logic* handle
//! long/Unicode/many-file payloads. What Windows itself does with
//! paths over the 260-char MAX_PATH at install time is field behaviour
//! and stays Unverified — see QUALITY.md.

use crimsoninstall::install::{extract_payload, InstallOptions};
use crimsoninstall::{
    install_json, pack_archive, pack_archive_v2, unpack_archive, Compression, InstallerConfig,
};
use std::path::{Path, PathBuf};

fn round_trip_all(entries: &[(String, Vec<u8>)]) {
    // v1 (store-only).
    let blob = pack_archive(entries);
    assert_eq!(unpack_archive(&blob).expect("v1 unpack"), entries);
    // v2 stored.
    let blob = pack_archive_v2(entries, Compression::Store);
    assert_eq!(unpack_archive(&blob).expect("v2 store unpack"), entries);
    // v2 deflated.
    let blob = pack_archive_v2(entries, Compression::Deflate);
    assert_eq!(unpack_archive(&blob).expect("v2 deflate unpack"), entries);
}

fn temp_dir(tag: &str) -> PathBuf {
    let dir =
        std::env::temp_dir().join(format!("crimsoninstall-edge-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

// ------------------------------------------------------------ long paths

#[test]
fn long_path_beyond_max_path_round_trips() {
    // 14 nested components of 24 chars + a file name: the relative path
    // alone is ~365 chars, well past the classic 260-char MAX_PATH.
    let component = "a".repeat(24);
    let mut rel = String::new();
    for _ in 0..14 {
        rel.push_str(&component);
        rel.push('/');
    }
    rel.push_str("leaf-file.txt");
    assert!(
        rel.len() > 260,
        "fixture must exceed MAX_PATH: {}",
        rel.len()
    );
    let entries = vec![(rel, b"deep content".to_vec())];
    round_trip_all(&entries);
}

#[test]
fn very_long_path_round_trips() {
    // ~2,000-byte relative path (the archive stores path length as u16,
    // so the format ceiling is 65,535 bytes; this stays far under it
    // while still being far beyond anything a real payload should use).
    let component = "d".repeat(100);
    let mut rel = String::new();
    for _ in 0..19 {
        rel.push_str(&component);
        rel.push('/');
    }
    rel.push_str("end.bin");
    assert!(rel.len() > 1_900 && rel.len() < 65_535);
    let entries = vec![(rel, vec![7u8; 64])];
    round_trip_all(&entries);
}

#[test]
fn single_component_at_255_bytes_round_trips() {
    // 255 bytes is the per-component limit of NTFS and most other
    // filesystems; the archive itself imposes no per-component limit,
    // so the name must survive the round-trip byte-for-byte.
    let name = format!("{}.txt", "n".repeat(251));
    assert_eq!(name.len(), 255);
    let entries = vec![(name, b"x".to_vec())];
    round_trip_all(&entries);
}

#[test]
fn extract_long_path_writes_the_file() {
    let root = temp_dir("longpath");
    let component = "segment-".to_string() + &"s".repeat(16);
    let mut rel = String::new();
    for _ in 0..12 {
        rel.push_str(&component);
        rel.push('/');
    }
    rel.push_str("leaf.txt");
    let entries = vec![(rel.clone(), b"leaf bytes".to_vec())];
    let blob = pack_archive_v2(&entries, Compression::Deflate);
    let written = extract_payload(&blob, &root, false).expect("extract");
    assert_eq!(written.len(), 1);
    let on_disk = root.join(rel.replace('/', std::path::MAIN_SEPARATOR_STR));
    assert_eq!(
        std::fs::read(&on_disk).expect("read extracted"),
        b"leaf bytes"
    );
    let _ = std::fs::remove_dir_all(&root);
}

// ------------------------------------------------------------ unicode names

fn unicode_names() -> Vec<String> {
    vec![
        "日本語ファイル.txt".to_string(),               // Japanese
        "中文文件名-简体与繁體.dat".to_string(),        // Chinese, simplified + traditional
        "한국어 파일 이름.bin".to_string(),             // Korean
        "café-résumé-über.txt".to_string(),             // composed accents
        "cafe\u{301}-combining-accent.txt".to_string(), // e + combining acute
        "emoji-🦀-rust-✨.txt".to_string(),             // emoji + symbol
        "ملف-عربي.txt".to_string(),                     // Arabic (RTL)
        "קובץ-עברית.txt".to_string(),                   // Hebrew (RTL)
        "ελληνικά-αρχείο.txt".to_string(),              // Greek
        "файл-на-русском.txt".to_string(),              // Cyrillic
        "mixed-日本語-and-🦀-and-é.txt".to_string(),    // mixed scripts in one name
        "sub/内部/ファイル-🦀.bin".to_string(),         // unicode directories too
    ]
}

#[test]
fn unicode_filenames_round_trip_byte_exact() {
    let entries: Vec<(String, Vec<u8>)> = unicode_names()
        .into_iter()
        .enumerate()
        .map(|(i, name)| (name, format!("payload-{i}").into_bytes()))
        .collect();
    round_trip_all(&entries);
}

#[test]
fn extract_unicode_filenames_to_disk() {
    let root = temp_dir("unicode");
    let names = unicode_names();
    let entries: Vec<(String, Vec<u8>)> = names
        .iter()
        .enumerate()
        .map(|(i, name)| (name.clone(), format!("data-{i}").into_bytes()))
        .collect();
    let blob = pack_archive_v2(&entries, Compression::Deflate);
    let written = extract_payload(&blob, &root, false).expect("extract");
    assert_eq!(written.len(), names.len());
    // Every expected name is on disk with its exact bytes and content.
    for (i, name) in names.iter().enumerate() {
        let p = root.join(name.replace('/', std::path::MAIN_SEPARATOR_STR));
        assert_eq!(
            std::fs::read(&p).unwrap_or_else(|_| panic!("missing extracted file: {name}")),
            format!("data-{i}").into_bytes(),
            "content mismatch for {name}"
        );
    }
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn install_json_keeps_unicode_verbatim() {
    // JSON escaping must escape quotes/backslashes/control chars but
    // leave non-ASCII text as-is (the file is UTF-8), so a Unicode
    // program name survives install.json un-mangled.
    let cfg = InstallerConfig {
        program_name: "Outil-日本語-🦀".to_string(),
        ..InstallerConfig::default()
    };
    let opts = InstallOptions::default();
    let j = install_json(&cfg, &opts, Path::new("C:/x"), &[], &[]);
    assert!(
        j.contains("\"program_name\": \"Outil-日本語-🦀\""),
        "unicode program name must appear verbatim in install.json: {j}"
    );
}

// ------------------------------------------------------------ many files

fn many_entries(n: usize) -> Vec<(String, Vec<u8>)> {
    (0..n)
        .map(|i| {
            (
                format!("bulk/dir-{:02}/file-{:05}.txt", i % 37, i),
                format!("content of file {i}").into_bytes(),
            )
        })
        .collect()
}

#[test]
fn many_files_round_trip_v1_and_v2() {
    let entries = many_entries(10_000);
    round_trip_all(&entries);
}

#[test]
fn many_files_extract_writes_every_one() {
    let root = temp_dir("many");
    let entries = many_entries(2_000);
    let blob = pack_archive_v2(&entries, Compression::Store);
    let written = extract_payload(&blob, &root, false).expect("extract");
    assert_eq!(written.len(), entries.len());
    // Spot-check the first, middle and last files on disk.
    for i in [0usize, 999, 1_999] {
        let (rel, data) = &entries[i];
        let p = root.join(rel.replace('/', std::path::MAIN_SEPARATOR_STR));
        assert_eq!(std::fs::read(&p).expect("read spot-check"), *data);
    }
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn empty_archive_round_trips() {
    let entries: Vec<(String, Vec<u8>)> = Vec::new();
    round_trip_all(&entries);
}

#[test]
fn incompressible_entry_round_trips_via_store_fallback() {
    // Deterministic pseudo-random data: DEFLATE cannot shrink it, so
    // the v2 writer must fall back to storing the entry — and the
    // unpacker must still return the exact bytes.
    let mut state: u32 = 0x1234_5678;
    let data: Vec<u8> = (0..8_192)
        .map(|_| {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (state >> 24) as u8
        })
        .collect();
    let entries = vec![("random.bin".to_string(), data)];
    let blob = pack_archive_v2(&entries, Compression::Deflate);
    assert_eq!(unpack_archive(&blob).expect("unpack"), entries);
}

#[test]
fn cancel_mid_file_removes_partial_and_written_files() {
    use crimsoninstall::install::extract_payload_ctx;
    use std::sync::atomic::{AtomicBool, Ordering};
    let root = std::env::temp_dir().join(format!(
        "crimson-midfile-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("time")
            .as_nanos()
    ));
    std::fs::create_dir_all(&root).expect("tmp");
    // Two files: a small one, then one over the 1 MiB chunk size. The
    // cancel flag flips after the first file completes, so the second
    // file is interrupted inside the chunk loop.
    let big: Vec<u8> = (0..1_500_000u32).map(|i| (i % 253) as u8).collect();
    let entries = vec![
        ("small.txt".to_string(), b"hello".to_vec()),
        ("big.bin".to_string(), big),
    ];
    let blob = pack_archive(&entries);
    let cancel = AtomicBool::new(false);
    let mut progress = |p: &crimsoninstall::install::ProgressInfo| {
        if p.files_done == 1 {
            cancel.store(true, Ordering::SeqCst);
        }
    };
    let err = extract_payload_ctx(
        &blob,
        &root,
        false,
        Some(&cancel),
        &mut progress,
        &|_| {},
        None,
        &mut Vec::new(),
    )
    .expect_err("should cancel");
    assert_eq!(err.to_string(), crimsoninstall::install::ERR_CANCELLED);
    assert!(!root.join("small.txt").exists(), "written file rolled back");
    assert!(!root.join("big.bin").exists(), "partial file rolled back");
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn delta_skip_leaves_identical_files_untouched() {
    use crimsoninstall::install::extract_payload_ctx;
    let root = std::env::temp_dir().join(format!(
        "crimson-delta-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("time")
            .as_nanos()
    ));
    std::fs::create_dir_all(&root).expect("tmp");
    let entries = vec![
        ("same.txt".to_string(), b"identical".to_vec()),
        ("changed.txt".to_string(), b"v1".to_vec()),
    ];
    let blob = pack_archive(&entries);
    let written = extract_payload_ctx(
        &blob,
        &root,
        false,
        None,
        &mut |_| {},
        &|_| {},
        None,
        &mut Vec::new(),
    )
    .expect("first extract");
    assert_eq!(written.len(), 2);
    // Mark the existing files, then "upgrade" with one changed payload.
    let same_path = root.join("same.txt");
    let before = std::fs::metadata(&same_path)
        .expect("meta")
        .modified()
        .expect("mtime");
    let new_entries = vec![
        ("same.txt".to_string(), b"identical".to_vec()),
        ("changed.txt".to_string(), b"v2-longer".to_vec()),
    ];
    let blob2 = pack_archive(&new_entries);
    let skip = |dest: &Path, data: &[u8]| -> bool {
        match std::fs::read(dest) {
            Ok(existing) => existing == data,
            Err(_) => false,
        }
    };
    let written2 = extract_payload_ctx(
        &blob2,
        &root,
        false,
        None,
        &mut |_| {},
        &|_| {},
        Some(&skip),
        &mut Vec::new(),
    )
    .expect("delta extract");
    assert_eq!(written2.len(), 1, "only the changed file is rewritten");
    assert_eq!(written2[0], root.join("changed.txt"));
    let after = std::fs::metadata(&same_path)
        .expect("meta")
        .modified()
        .expect("mtime");
    assert_eq!(before, after, "identical file was not rewritten");
    assert_eq!(
        std::fs::read(root.join("changed.txt")).expect("read"),
        b"v2-longer"
    );
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn cancel_during_upgrade_restores_overwritten_file() {
    use crimsoninstall::install::extract_payload_ctx;
    use std::sync::atomic::{AtomicBool, Ordering};
    let root = std::env::temp_dir().join(format!(
        "crimson-restore-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("time")
            .as_nanos()
    ));
    std::fs::create_dir_all(&root).expect("tmp");
    // Simulate an existing install: old content on disk.
    std::fs::write(root.join("app.exe"), b"OLD-BUILD").expect("seed old");
    std::fs::write(root.join("new.dll"), b"OLD-DLL").expect("seed old dll");
    // Upgrade payload overwrites app.exe and adds big.bin.
    let big: Vec<u8> = (0..1_500_000u32).map(|i| (i % 251) as u8).collect();
    let entries = vec![
        ("app.exe".to_string(), b"NEW-BUILD".to_vec()),
        ("big.bin".to_string(), big),
    ];
    let blob = pack_archive(&entries);
    let cancel = AtomicBool::new(false);
    let mut progress = |p: &crimsoninstall::install::ProgressInfo| {
        if p.files_done == 1 {
            cancel.store(true, Ordering::SeqCst);
        }
    };
    let mut prior: Vec<(std::path::PathBuf, Option<Vec<u8>>)> = Vec::new();
    let err = extract_payload_ctx(
        &blob,
        &root,
        false,
        Some(&cancel),
        &mut progress,
        &|_| {},
        None,
        &mut prior,
    )
    .expect_err("should cancel");
    assert_eq!(err.to_string(), crimsoninstall::install::ERR_CANCELLED);
    // The overwritten app.exe must hold the OLD bytes again, and the
    // new big.bin must not exist.
    assert_eq!(
        std::fs::read(root.join("app.exe")).expect("read"),
        b"OLD-BUILD"
    );
    assert!(!root.join("big.bin").exists());
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn write_error_during_extraction_restores_overwritten_files() {
    use crimsoninstall::install::extract_payload_ctx;
    let root = std::env::temp_dir().join(format!(
        "crimson-writeerr-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("time")
            .as_nanos()
    ));
    std::fs::create_dir_all(&root).expect("tmp");
    // Existing install: keep.txt has old content; "sub" is a directory,
    // so writing a payload FILE named "sub" will fail mid-extraction.
    std::fs::write(root.join("keep.txt"), b"OLD").expect("seed");
    std::fs::create_dir_all(root.join("sub")).expect("seed dir");
    let entries = vec![
        ("keep.txt".to_string(), b"NEW".to_vec()),
        ("sub".to_string(), b"payload".to_vec()),
    ];
    let blob = pack_archive(&entries);
    let mut prior: Vec<(std::path::PathBuf, Option<Vec<u8>>)> = Vec::new();
    let err = extract_payload_ctx(
        &blob,
        &root,
        false,
        None,
        &mut |_| {},
        &|_| {},
        None,
        &mut prior,
    )
    .expect_err("write to existing directory must fail");
    assert_ne!(err.to_string(), crimsoninstall::install::ERR_CANCELLED);
    // keep.txt must be back to the OLD bytes; the failed "sub" must not
    // exist as a file.
    assert_eq!(std::fs::read(root.join("keep.txt")).expect("read"), b"OLD");
    assert!(root.join("sub").is_dir(), "directory untouched");
    let _ = std::fs::remove_dir_all(&root);
}
