//! DEFLATE cross-verification fixtures.
//!
//! The compressed byte strings below were generated with Python's zlib
//! (raw DEFLATE, `zlib.compressobj(level, zlib.DEFLATED, -15)`) on
//! 2026-12-01 during the v0.3.0 work — provenance: this file's git
//! history and docs/PARITY.md. They prove the hand-rolled Rust inflate
//! decodes real-world zlib output (dynamic Huffman, fixed Huffman, and
//! stored blocks). The reverse direction (Rust deflate → Python zlib
//! decompress) is verified in the release gate, not in-process.

use crimsoninstall::deflate::{deflate, inflate, inflate_limited};

fn hex(s: &str) -> Vec<u8> {
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).expect("hex"))
        .collect()
}

fn text_fixture_original() -> Vec<u8> {
    let mut v = b"The quick brown fox jumps over the lazy dog. "
        .repeat(40)
        .to_vec();
    v.extend_from_slice(b"Pack my box with five dozen liquor jugs! 0123456789");
    v
}

#[test]
fn inflate_python_zlib_dynamic_huffman() {
    // zlib level 6 on the text fixture (dynamic Huffman block).
    let deflated = hex("edcbdb1582301045d1562e0db84411b40b3f6880474882909184f0aa9ea98335df679fd2284cd1363fd49e56878e36f471fc07d0a23c66ce4375ec6849df500a162c58b060c1d7c2df8addb8a366b4dad9a0b38be2742887c14e913cbf3a24b8a78f67f6ca8bf7e704");
    assert_eq!(
        inflate(&deflated).expect("inflate"),
        text_fixture_original()
    );
}

#[test]
fn inflate_python_zlib_binary() {
    // zlib level 9 on bytes(range(256))*3 + zeros + reversed range.
    let deflated = hex("6360646266616563e7e0e4e2e6e1e5e3171014121611151397909492969195935750545256515553d7d0d4d2d6d1d5d33730343236313533b7b0b4b2b6b1b5b37770747276717573f7f0f4f2f6f1f5f30f080c0a0e090d0b8f888c8a8e898d8b4f484c4a4e494d4bcfc8cccacec9cdcb2f282c2a2e292d2bafa8acaaaea9adab6f686c6a6e696d6befe8eceaeee9edeb9f3071d2e42953a74d9f3173d6ec3973e7cd5fb070d1e2254b972d5fb172d5ea356bd7addfb071d3e62d5bb76ddfb173d7ee3d7bf7ed3f70f0d0e123478f1d3f71f2d4e93367cf9dbf70f1d2e52b57af5dbf71f3d6ed3b77efdd7ff0f0d1e3274f9f3d7ff1f2d5eb376fdfbdfff0f1d3e72f5fbf7dfff1f3d7ef3f7ffffd6718f5ffc8f63f1dc0ff7f7ffffcfef5f3c7f76f5fbf7cfef4f1c3fb776fdfbc7ef5f2c5f3674f9f3c7ef4f0c1fd7b77efdcbe75f3c6f56b57af5cbe74f1c2f97367cf9c3e75f2c4f163478f1c3e74f0c0fe7d7bf7ecdeb573c7f66d5bb76cdeb471c3fa756bd7ac5eb572c5f2654b972c5eb470c1fc7973e7cc9e3573c6f46953a74c9e3471427f5f6f4f775767477b5b6b4b735363437d5d6d4d7555654579596949715161417e5e6e4e765666467a5a6a4a725262427c5c6c4c745464447858684870506080bf9faf8fb797a787bb9bab8bb393a383bd9dad8db595a585b999a989b191a181be9eae8eb696a686ba9aaa8ab292a282bc9cac8cb494a484b898a888b090a0003f1f2f0f371727073b1b2b0b3313230300");
    let mut original: Vec<u8> = (0..=255u8).collect::<Vec<u8>>().repeat(3);
    original.extend(std::iter::repeat_n(0u8, 100));
    original.extend((0..=255u8).rev());
    assert_eq!(inflate(&deflated).expect("inflate"), original);
}

#[test]
fn inflate_python_zlib_stored_block() {
    // zlib level 0 (stored blocks) on a repeated line.
    let deflated = hex("01dc0023ff73746f72656420626c6f636b207061796c6f61642c20696e636f6d707265737369626c652d6973682001020373746f72656420626c6f636b207061796c6f61642c20696e636f6d707265737369626c652d6973682001020373746f72656420626c6f636b207061796c6f61642c20696e636f6d707265737369626c652d6973682001020373746f72656420626c6f636b207061796c6f61642c20696e636f6d707265737369626c652d6973682001020373746f72656420626c6f636b207061796c6f61642c20696e636f6d707265737369626c652d69736820010203");
    let original = b"stored block payload, incompressible-ish \x01\x02\x03"
        .repeat(5)
        .to_vec();
    assert_eq!(inflate(&deflated).expect("inflate"), original);
}

#[test]
fn deflate_round_trip_and_shrinks_text() {
    let original = text_fixture_original();
    let packed = deflate(&original);
    assert!(
        packed.len() < original.len() / 4,
        "text should shrink well: {} vs {}",
        packed.len(),
        original.len()
    );
    assert_eq!(inflate(&packed).expect("inflate own output"), original);
    // Edge cases.
    assert_eq!(inflate(&deflate(b"")).expect("empty"), Vec::<u8>::new());
    assert_eq!(inflate(&deflate(b"x")).expect("one"), b"x".to_vec());
    let big: Vec<u8> = (0..70_000).map(|i| (i % 251) as u8).collect();
    assert_eq!(inflate(&deflate(&big)).expect("big"), big);
}

#[test]
fn inflate_rejects_garbage() {
    assert!(inflate(&[0xFF, 0xFF, 0xFF]).is_err());
    assert!(inflate(&[]).is_err());
}

// --------------------------------------------------- dynamic-Huffman encoder
//
// The zlib cross-check for these fixtures ran in the sandbox during
// development (zlib.decompress wbits=-15 on every payload below); here
// the hand-rolled decoder round-trips them and the block-type bits are
// asserted so the dynamic path is actually exercised.

fn btype(packed: &[u8]) -> u32 {
    ((packed[0] >> 1) & 0b11) as u32
}

#[test]
fn deflate_dynamic_round_trip_skewed_text() {
    let mut original = Vec::new();
    for i in 0..40_000 {
        original.push(if i % 97 == 0 { b'b' } else { b'a' });
    }
    let packed = deflate(&original);
    assert_eq!(inflate(&packed).expect("inflate"), original);
    assert_eq!(btype(&packed), 2, "skewed frequencies should pick dynamic");
    assert!(
        packed.len() < original.len() / 20,
        "skewed text should compress below 5%: {} vs {}",
        packed.len(),
        original.len()
    );
}

#[test]
fn deflate_dynamic_round_trip_long_zero_runs() {
    let mut original = Vec::new();
    original.extend(std::iter::repeat_n(0u8, 5_000));
    original.extend_from_slice(b"marker");
    original.extend(std::iter::repeat_n(0u8, 10));
    original.extend(std::iter::repeat_n(0u8, 3));
    original.extend(std::iter::repeat_n(0u8, 140));
    original.extend(std::iter::repeat_n(0u8, 200));
    original.extend_from_slice(b"end");
    let packed = deflate(&original);
    assert_eq!(inflate(&packed).expect("inflate"), original);
    assert_eq!(btype(&packed), 2, "long zero runs should pick dynamic");
    assert!(
        packed.len() < original.len() / 50,
        "zero runs should compress below 2%: {} vs {}",
        packed.len(),
        original.len()
    );
}

#[test]
fn deflate_length_limited_tree_round_trip() {
    // Fibonacci frequencies over 30 symbols: the optimal Huffman tree
    // is deeper than 15 bits, so the encoder's frequency-halving retry
    // must kick in (verified against zlib during development).
    let mut original = Vec::new();
    let (mut a, mut b) = (1u64, 1u64);
    for sym in 0u8..30 {
        for _ in 0..a {
            original.push(sym);
        }
        let next = a + b;
        a = b;
        b = next;
    }
    let packed = deflate(&original);
    assert_eq!(inflate(&packed).expect("inflate"), original);
    assert_eq!(btype(&packed), 2);
}

#[test]
fn deflate_all_256_byte_values_round_trip() {
    let mut original = (0..=255u8).collect::<Vec<u8>>();
    let copy = original.clone();
    original.extend_from_slice(&copy);
    let packed = deflate(&original);
    assert_eq!(inflate(&packed).expect("inflate"), original);
}

#[test]
fn deflate_incompressible_random_round_trip() {
    let mut rng: u32 = 0x1234_5678;
    let mut original = Vec::with_capacity(100_000);
    for _ in 0..100_000 {
        rng = rng.wrapping_mul(1_103_515_245).wrapping_add(12_345);
        original.push((rng >> 16) as u8);
    }
    let packed = deflate(&original);
    assert_eq!(inflate(&packed).expect("inflate"), original);
}

#[test]
fn deflate_tiny_input_picks_fixed_block() {
    let packed = deflate(b"hi");
    assert_eq!(inflate(&packed).expect("inflate"), b"hi".to_vec());
    assert_eq!(btype(&packed), 1, "tiny input should keep the fixed block");
}

#[test]
fn inflate_output_cap() {
    // Highly compressible data: a small stream that inflates large is
    // exactly the decompression-bomb shape the cap exists for.
    let original = vec![7u8; 100_000];
    let packed = deflate(&original);
    assert!(packed.len() < original.len() / 10);
    assert_eq!(
        inflate_limited(&packed, original.len()).expect("exact cap fits"),
        original
    );
    assert!(inflate_limited(&packed, original.len() - 1).is_err());
    assert!(inflate_limited(&packed, 0).is_err());
}

// ------------------------------------------- CI cross-check vector emitter
//
// When CRIMSON_CROSSCHECK_DIR is set, writes <name>.orig / <name>.deflate
// pairs (Rust-encoded raw DEFLATE) for scripts/crosscheck-deflate.py to
// inflate with Python zlib. Without the variable this test is a no-op.

#[test]
fn emit_crosscheck_vectors() {
    let Ok(dir) = std::env::var("CRIMSON_CROSSCHECK_DIR") else {
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    std::fs::create_dir_all(&dir).expect("crosscheck dir");
    let skewed: Vec<u8> = (0..40_000)
        .map(|i| if i % 97 == 0 { b'b' } else { b'a' })
        .collect();
    let big: Vec<u8> = (0..70_000).map(|i| (i % 251) as u8).collect();
    let vectors: Vec<(&str, Vec<u8>)> = vec![
        ("text", text_fixture_original()),
        ("skewed", skewed),
        ("bytes", (0..=255u8).cycle().take(100_000).collect()),
        ("big", big),
        ("zeros", vec![0u8; 100_000]),
        ("empty", Vec::new()),
        ("tiny", b"hi".to_vec()),
    ];
    for (name, data) in vectors {
        std::fs::write(dir.join(format!("{name}.orig")), &data).expect("write orig");
        std::fs::write(dir.join(format!("{name}.deflate")), deflate(&data)).expect("write deflate");
    }
}
