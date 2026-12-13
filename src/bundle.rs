//! Packager mode (v0.2.0): an installer exe can carry a project bundle
//! appended to its own tail, so one prebuilt stub packages any project
//! with a single `pack` command — no recompile per project.
//!
//! Layout: `[stub bytes][bundle section][32-byte footer]`.
//! The bundle section is the same length-prefixed archive used for the
//! embedded payload (`pack_archive`), with two virtual entries first:
//! `.crimson/config.toml` (the final, merged `installer.toml` text) and
//! `.crimson/license.txt`. Extraction skips `.crimson/` entries.
//!
//! Footer (32 bytes, at EOF): magic `CRIMSONBND1\0` (12 bytes),
//! bundle_len u64 LE, bundle_crc32 u32 LE, format_version u32 (= 1),
//! reserved u32 (= 0). Any mismatch at startup → the embedded
//! build-time config/payload is used instead (template mode).

use crate::{json_escape, parse_config, unpack_archive, InstallerConfig, Scope};
use std::fs;
use std::path::{Path, PathBuf};

pub const MAGIC: &[u8; 12] = b"CRIMSONBND1\0";
pub const FOOTER_LEN: usize = 32;
/// Written by this version; readers accept 1 and 2 (v2 = archive v2
/// payloads with optional DEFLATE entries, 0.3+).
pub const FORMAT_VERSION: u32 = 2;
pub const CONFIG_ENTRY: &str = ".crimson/config.toml";
pub const LICENSE_ENTRY: &str = ".crimson/license.txt";

// ------------------------------------------------------------------ hashes

/// Hand-rolled CRC-32 (IEEE, polynomial 0xEDB88320). No external crates.
pub fn crc32(data: &[u8]) -> u32 {
    let mut table = [0u32; 256];
    for (i, slot) in table.iter_mut().enumerate() {
        let mut c = i as u32;
        for _ in 0..8 {
            c = if c & 1 != 0 {
                0xEDB8_8320 ^ (c >> 1)
            } else {
                c >> 1
            };
        }
        *slot = c;
    }
    let mut crc = 0xFFFF_FFFFu32;
    for &b in data {
        crc = table[((crc ^ b as u32) & 0xFF) as usize] ^ (crc >> 8);
    }
    crc ^ 0xFFFF_FFFF
}

const SHA256_K: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
    0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
    0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
    0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
    0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
    0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

/// Hand-rolled SHA-256 (FIPS 180-4), hex digest. No external crates.
pub fn sha256_hex(data: &[u8]) -> String {
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];
    let bitlen = (data.len() as u64).wrapping_mul(8);
    let mut msg = data.to_vec();
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bitlen.to_be_bytes());
    for chunk in msg.as_chunks::<64>().0 {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                chunk[i * 4],
                chunk[i * 4 + 1],
                chunk[i * 4 + 2],
                chunk[i * 4 + 3],
            ]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let (mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh) =
            (h[0], h[1], h[2], h[3], h[4], h[5], h[6], h[7]);
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let t1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(SHA256_K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
        h[5] = h[5].wrapping_add(f);
        h[6] = h[6].wrapping_add(g);
        h[7] = h[7].wrapping_add(hh);
    }
    let mut out = String::with_capacity(64);
    for v in h {
        out.push_str(&format!("{v:08x}"));
    }
    out
}

// ------------------------------------------------------------------ config

fn toml_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Serialize a config back to `installer.toml` text. The hand-written
/// parser reads this format; the round-trip is tested (all fields,
/// including `[[extra_shortcut]]`, `[[file_association]]` and
/// `[[context_verb]]` blocks).
pub fn serialize_config(cfg: &InstallerConfig) -> String {
    let mut s = format!(
        "# Serialized by `crimsoninstall pack` — final merged configuration.\nprogram_name = {}\nversion = {}\ntagline = {}\nexe_name = {}\npublisher = {}\nlicense_file = {}\ndefault_scope = {}\nshow_autostart = {}\nshow_tray = {}\nshow_minimized = {}\nbuilt_by = {}\nwindow_title = {}\nicon_file = {}\ninstall_dir_name = {}\ndefault_desktop = {}\ndefault_start_menu = {}\ndefault_associate = {}\ndefault_autostart = {}\ndefault_tray = {}\ndefault_minimized = {}\nmin_windows_build = {}\nsuccess_message = {}\nfailure_message = {}\ncompression = {}\n",
        toml_string(&cfg.program_name),
        toml_string(&cfg.version),
        toml_string(&cfg.tagline),
        toml_string(&cfg.exe_name),
        toml_string(&cfg.publisher),
        toml_string(&cfg.license_file),
        toml_string(cfg.default_scope.as_str()),
        cfg.show_autostart,
        cfg.show_tray,
        cfg.show_minimized,
        toml_string(&cfg.built_by),
        toml_string(&cfg.window_title),
        toml_string(&cfg.icon_file),
        toml_string(&cfg.install_dir_name),
        cfg.default_desktop,
        cfg.default_start_menu,
        cfg.default_associate,
        cfg.default_autostart,
        cfg.default_tray,
        cfg.default_minimized,
        cfg.min_windows_build,
        toml_string(&cfg.success_message),
        toml_string(&cfg.failure_message),
        toml_string(cfg.compression.as_str()),
    );
    if cfg.close_running {
        s.push_str("close_running = true\n");
    }
    if !cfg.data_dirs.is_empty() {
        s.push_str(&format!("data_dirs = {}\n", toml_string(&cfg.data_dirs)));
    }
    if !cfg.uninstall_remove.is_empty() {
        s.push_str(&format!(
            "uninstall_remove = {}\n",
            toml_string(&cfg.uninstall_remove)
        ));
    }
    if !cfg.legacy_uninstall_keys.is_empty() {
        s.push_str(&format!(
            "legacy_uninstall_keys = {}\n",
            toml_string(&cfg.legacy_uninstall_keys)
        ));
    }
    if !cfg.languages.is_empty() {
        s.push_str(&format!(
            "languages = {}
",
            toml_string(&cfg.languages.join(","))
        ));
    }
    for ((key, lang), v) in &cfg.localized {
        s.push_str(&format!(
            "{key}.{lang} = {}
",
            toml_string(v)
        ));
    }
    for e in &cfg.extra_shortcuts {
        s.push_str(&format!(
            "[[extra_shortcut]]\nexe = {}\nname = {}\ndesktop = {}\nstart_menu = {}\n",
            toml_string(&e.exe),
            toml_string(&e.name),
            e.desktop,
            e.start_menu,
        ));
    }
    for a in &cfg.file_associations {
        s.push_str(&format!(
            "[[file_association]]\nextension = {}\nprog_id = {}\ndescription = {}\ntarget = {}\nicon = {}\ncommand_args = {}\n",
            toml_string(&a.extension),
            toml_string(&a.prog_id),
            toml_string(&a.description),
            toml_string(&a.target),
            toml_string(&a.icon),
            toml_string(&a.command_args),
        ));
    }
    for p in &cfg.post_install {
        let header = if p.phase == crate::TaskPhase::PostInstall {
            "[[post_install]]"
        } else {
            "[[task]]"
        };
        s.push_str(&format!(
            "{header}
phase = {}
run = {}
args = {}
label = {}
found_label = {}
detect_paths = {}
detect_on_path = {}
default = {}
wait = {}
verb = {}\n",
            p.phase.as_str(),
            toml_string(&p.run),
            toml_string(&p.args),
            toml_string(&p.label),
            toml_string(&p.found_label),
            toml_string(&p.detect_paths),
            toml_string(&p.detect_on_path),
            p.default,
            p.wait,
            p.verb.clone().unwrap_or_default(),
        ));
        for (pk, pv) in &p.params {
            s.push_str(&format!("{pk} = {}\n", toml_string(pv)));
        }
        for ((key, lang), v) in &p.localized {
            s.push_str(&format!(
                "{key}.{lang} = {}
",
                toml_string(v)
            ));
        }
    }
    for c in &cfg.components {
        s.push_str(&format!(
            "[[component]]\nid = {}\nlabel = {}\ndefault = {}\nfiles = {}\ndepends = {}\n",
            toml_string(&c.id),
            toml_string(&c.label),
            c.default,
            toml_string(&c.files.join(";")),
            toml_string(&c.depends.join(";")),
        ));
        for ((key, lang), v) in &c.localized {
            s.push_str(&format!("{key}.{lang} = {}\n", toml_string(v)));
        }
    }
    for v in &cfg.context_verbs {
        s.push_str(&format!(
            "[[context_verb]]\nextension = {}\nname = {}\nlabel = {}\ntarget = {}\nicon = {}\ncommand_args = {}\ndefault = {}\n",
            toml_string(&v.extension),
            toml_string(&v.name),
            toml_string(&v.label),
            toml_string(&v.target),
            toml_string(&v.icon),
            toml_string(&v.command_args),
            v.is_default,
        ));
    }
    s
}

// ------------------------------------------------------------------ footer

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FoundBundle {
    /// Length of the stub (everything before the bundle section).
    pub stub_len: usize,
    /// The bundle section bytes (a payload archive).
    pub bundle: Vec<u8>,
}

/// Locate and validate an appended bundle. Returns `None` on any
/// mismatch — wrong magic, implausible length, bad format version, or
/// CRC failure — so callers fall back to the embedded source.
pub fn find_bundle(bytes: &[u8]) -> Option<FoundBundle> {
    if bytes.len() < FOOTER_LEN {
        return None;
    }
    let footer = &bytes[bytes.len() - FOOTER_LEN..];
    if &footer[0..12] != MAGIC.as_slice() {
        return None;
    }
    let bundle_len = u64::from_le_bytes(footer[12..20].try_into().ok()?) as usize;
    let crc = u32::from_le_bytes(footer[20..24].try_into().ok()?);
    let version = u32::from_le_bytes(footer[24..28].try_into().ok()?);
    if !(1..=FORMAT_VERSION).contains(&version) || bundle_len == 0 {
        return None;
    }
    let stub_len = bytes
        .len()
        .checked_sub(FOOTER_LEN)?
        .checked_sub(bundle_len)?;
    let bundle = bytes.get(stub_len..stub_len + bundle_len)?.to_vec();
    if crc32(&bundle) != crc {
        return None;
    }
    Some(FoundBundle { stub_len, bundle })
}

pub fn has_bundle(bytes: &[u8]) -> bool {
    find_bundle(bytes).is_some()
}

/// The bytes to copy as `Uninstall.exe` for a running installer: when
/// the running exe is a PACKED installer (valid bundle footer), the
/// copy is the stub prefix plus a small bundle that carries only the
/// `.crimson/` entries (the project config and the license). The
/// payload entries stay out, so the copy stays small, but the
/// uninstaller still resolves the real project config at startup:
/// `[[task]]` steps (pre_uninstall / post_uninstall), `data_dirs` and
/// the rest of the config apply to uninstall and `--clean` exactly as
/// they do to install. Before v0.15.0 the copy was the bare stub; it
/// silently fell back to the template config, so uninstall tasks never
/// ran. A template-mode exe (no bundle) is copied whole. Any
/// footer/archive oddity falls back to the stub prefix alone: an
/// install must never fail over this.
pub fn uninstaller_bytes(self_bytes: &[u8]) -> Vec<u8> {
    let Some(found) = find_bundle(self_bytes) else {
        return self_bytes.to_vec();
    };
    let stub = &self_bytes[..found.stub_len];
    match config_only_bundle(&found.bundle) {
        Some(bundle) => {
            let mut out = Vec::with_capacity(stub.len() + bundle.len() + FOOTER_LEN);
            out.extend_from_slice(stub);
            out.extend_from_slice(&bundle);
            out.extend_from_slice(MAGIC.as_slice());
            out.extend_from_slice(&(bundle.len() as u64).to_le_bytes());
            out.extend_from_slice(&crc32(&bundle).to_le_bytes());
            out.extend_from_slice(&FORMAT_VERSION.to_le_bytes());
            out.extend_from_slice(&0u32.to_le_bytes());
            out
        }
        None => stub.to_vec(),
    }
}

/// The `.crimson/` entries of a bundle archive, repacked on their own:
/// the project config and license an uninstaller copy carries. `None`
/// when the archive does not unpack or holds no config entry.
fn config_only_bundle(bundle: &[u8]) -> Option<Vec<u8>> {
    let entries = unpack_archive(bundle).ok()?;
    let kept: Vec<(String, Vec<u8>)> = entries
        .into_iter()
        .filter(|(p, _)| p.starts_with(".crimson/"))
        .collect();
    if !kept.iter().any(|(p, _)| p == CONFIG_ENTRY) {
        return None;
    }
    Some(crate::pack_archive_v2(&kept, crate::Compression::Store))
}

/// Resolve an appended bundle into (config, payload archive blob,
/// license text). The returned blob is the whole bundle archive;
/// extraction skips the `.crimson/` entries.
pub fn source_from_bytes(bytes: &[u8]) -> Option<(InstallerConfig, Vec<u8>, Option<String>)> {
    let found = find_bundle(bytes)?;
    let entries = unpack_archive(&found.bundle).ok()?;
    let mut cfg_text: Option<String> = None;
    let mut license: Option<String> = None;
    for (path, data) in &entries {
        if path == CONFIG_ENTRY {
            cfg_text = String::from_utf8(data.clone()).ok();
        } else if path == LICENSE_ENTRY {
            license = String::from_utf8(data.clone()).ok();
        }
    }
    let cfg = parse_config(&cfg_text?).ok()?;
    Some((cfg, found.bundle, license))
}

/// PE resource stamping options for pack (v0.6.0).
#[derive(Debug, Clone, Default)]
pub struct StampOptions {
    /// Stamp VERSIONINFO (always when enabled). `--no-stamp` disables
    /// stamping entirely (pristine-stub pack/strip identity).
    pub enabled: bool,
    /// Parsed project icon images; `Some` replaces the stub's icon.
    pub icon: Option<Vec<crate::peres::IcoImage>>,
}

/// The identity `pack` stamps into the stub, mirroring `build.rs`'s
/// template-mode VERSIONINFO (see `src/peres.rs`).
pub fn stamp_identity(
    cfg: &InstallerConfig,
    original_filename: &str,
) -> crate::peres::StampIdentity {
    crate::peres::StampIdentity {
        file_description: format!("{} Setup", cfg.program_name),
        product_name: cfg.program_name.clone(),
        file_version: cfg.version.clone(),
        product_version: cfg.version.clone(),
        company_name: cfg.publisher.clone(),
        original_filename: original_filename.to_string(),
    }
}

/// Stamp a stub's PE resources (VERSIONINFO always, icon when given).
/// With stamping disabled the stub is returned unchanged.
pub fn stamp_stub(
    stub: &[u8],
    cfg: &InstallerConfig,
    original_filename: &str,
    opts: &StampOptions,
) -> Result<Vec<u8>, String> {
    if !opts.enabled {
        return Ok(stub.to_vec());
    }
    crate::peres::stamp_pe(
        stub,
        &stamp_identity(cfg, original_filename),
        opts.icon.as_deref(),
    )
}

/// Build a packed installer with PE resource stamping applied to the
/// stub first (the `pack` default). Footer offsets are computed
/// against the STAMPED stub, so `strip` returns the stamped stub.
pub fn build_packed_stamped(
    stub: &[u8],
    cfg: &InstallerConfig,
    license: &str,
    payload_entries: &[(String, Vec<u8>)],
    original_filename: &str,
    stamp: &StampOptions,
) -> Result<Vec<u8>, String> {
    let stamped = stamp_stub(stub, cfg, original_filename, stamp)?;
    build_packed(&stamped, cfg, license, payload_entries)
}

/// Build a packed installer: stub bytes + bundle + footer.
pub fn build_packed(
    stub: &[u8],
    cfg: &InstallerConfig,
    license: &str,
    payload_entries: &[(String, Vec<u8>)],
) -> Result<Vec<u8>, String> {
    if has_bundle(stub) {
        return Err("stub already carries a bundle; strip it first".to_string());
    }
    // Association targets must name payload files (pack-time check,
    // mirroring the install-plan check).
    let names: Vec<String> = payload_entries.iter().map(|(p, _)| p.clone()).collect();
    crate::validate_association_targets(cfg, &names)?;
    let mut entries: Vec<(String, Vec<u8>)> = Vec::with_capacity(payload_entries.len() + 2);
    entries.push((CONFIG_ENTRY.to_string(), serialize_config(cfg).into_bytes()));
    entries.push((LICENSE_ENTRY.to_string(), license.as_bytes().to_vec()));
    entries.extend(payload_entries.iter().cloned());
    let bundle = crate::pack_archive_v2(&entries, cfg.compression);
    let mut out = Vec::with_capacity(stub.len() + bundle.len() + FOOTER_LEN);
    out.extend_from_slice(stub);
    out.extend_from_slice(&bundle);
    out.extend_from_slice(MAGIC.as_slice());
    out.extend_from_slice(&(bundle.len() as u64).to_le_bytes());
    out.extend_from_slice(&crc32(&bundle).to_le_bytes());
    out.extend_from_slice(&FORMAT_VERSION.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    Ok(out)
}

/// Walk a payload directory into sorted archive entries with
/// '/'-separated relative paths. Rejects non-UTF-8 paths.
pub fn walk_payload(dir: &Path) -> std::io::Result<Vec<(String, Vec<u8>)>> {
    fn rec(dir: &Path, base: &Path, out: &mut Vec<(String, Vec<u8>)>) -> std::io::Result<()> {
        let mut paths: Vec<PathBuf> = Vec::new();
        for e in fs::read_dir(dir)? {
            paths.push(e?.path());
        }
        paths.sort();
        for p in paths {
            if p.is_dir() {
                rec(&p, base, out)?;
            } else {
                let rel = p.strip_prefix(base).map_err(|_| {
                    std::io::Error::new(std::io::ErrorKind::InvalidInput, "payload walk escaped")
                })?;
                let rel_str = rel
                    .to_str()
                    .ok_or_else(|| {
                        std::io::Error::new(
                            std::io::ErrorKind::InvalidInput,
                            "payload path is not UTF-8",
                        )
                    })?
                    .replace('\\', "/");
                if rel_str.contains("..") {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::InvalidInput,
                        "unsafe payload path",
                    ));
                }
                out.push((rel_str, fs::read(&p)?));
            }
        }
        Ok(())
    }
    let mut out = Vec::new();
    rec(dir, dir, &mut out)?;
    out.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(out)
}

// ------------------------------------------------------------------ CLI

pub const EXIT_OK: u8 = 0;
pub const EXIT_USAGE: u8 = 2;
pub const EXIT_VERIFY: u8 = 3;
pub const EXIT_IO: u8 = 4;

pub fn bundle_usage() -> &'static str {
    "CrimsonInstall packager mode\n\
Usage:\n\
  crimsoninstall pack --manifest <installer.toml> --payload <dir> --stub <exe> --out <Setup.exe> [overrides] [--no-stamp] [--json]\n\
    overrides: --name X --version Y --exe Z --tagline T --license <file>\n\
               --scope user|system --autostart --no-autostart --tray --minimized\n\
    by default the stub's PE resources are stamped with the project's\n\
    VERSIONINFO (and its icon_file icon); --no-stamp packs the pristine stub\n\
  crimsoninstall inspect <Setup.exe> [--json]\n\
  crimsoninstall strip <Setup.exe> --out <stub.exe> [--json]\n\
  crimsoninstall extract <Setup.exe> --to <dir> [--json]   Portable mode: payload only, no install\n\
Exit codes: 0 ok, 2 usage, 3 verification failed, 4 io error\n"
}

struct ArgScan<'a> {
    args: &'a [String],
    pos: usize,
}
impl<'a> ArgScan<'a> {
    fn next_flag(&mut self) -> Option<&'a str> {
        let a = self.args.get(self.pos)?;
        self.pos += 1;
        Some(a.as_str())
    }
    fn value(&mut self, flag: &str) -> Result<String, String> {
        let v = self
            .args
            .get(self.pos)
            .ok_or_else(|| format!("{flag} needs a value"))?;
        self.pos += 1;
        Ok(v.clone())
    }
    fn done(&self) -> bool {
        self.pos >= self.args.len()
    }
}

fn payload_listing(entries: &[(String, Vec<u8>)]) -> Vec<(String, u64)> {
    entries
        .iter()
        .filter(|(p, _)| !p.starts_with(".crimson/"))
        .map(|(p, d)| (p.clone(), d.len() as u64))
        .collect()
}

/// The running binary's own RT_GROUP_ICON blob — the reference for
/// "is this file's icon the stub default?". `None` when the running
/// binary is not a PE with a group icon (e.g. a host-built CLI).
fn self_group_icon() -> Option<Vec<u8>> {
    let exe = std::env::current_exe().ok()?;
    let bytes = fs::read(exe).ok()?;
    crate::peres::resource_summary(&bytes).ok()?.group_icon
}

/// (summary, custom_icon) for a PE's resources; custom_icon is `None`
/// when no reference stub icon is available to compare against.
fn stamped_summary(bytes: &[u8]) -> Option<(crate::peres::ResourceSummary, Option<bool>)> {
    let summary = crate::peres::resource_summary(bytes).ok()?;
    if summary.version_strings.is_empty() && summary.group_icon.is_none() {
        return None;
    }
    let custom = match (&summary.group_icon, self_group_icon()) {
        (Some(g), Some(reference)) => Some(*g != reference),
        (Some(_), None) => None,
        (None, _) => Some(false),
    };
    Some((summary, custom))
}

fn version_string<'a>(summary: &'a crate::peres::ResourceSummary, key: &str) -> Option<&'a str> {
    summary
        .version_strings
        .iter()
        .find(|(k, _)| k == key)
        .map(|(_, v)| v.as_str())
}

fn inspect_report(bytes: &[u8]) -> String {
    let sha = sha256_hex(bytes);
    let mut stamped = String::new();
    if let Some((summary, custom)) = stamped_summary(bytes) {
        if !summary.version_strings.is_empty() {
            stamped.push_str("version info:\n");
            for (k, v) in &summary.version_strings {
                stamped.push_str(&format!("  {k}: {v}\n"));
            }
        }
        let icon_desc = match custom {
            Some(true) => "custom (stamped)",
            Some(false) => "stub default",
            None => "present (no stub reference to compare)",
        };
        if summary.group_icon.is_some() {
            stamped.push_str(&format!(
                "icon: {icon_desc} (sizes: {})\n",
                summary.icon_sizes.join(", ")
            ));
        }
    }
    match source_from_bytes(bytes) {
        Some((cfg, blob, _lic)) => {
            let entries = unpack_archive(&blob).unwrap_or_default();
            let listing = payload_listing(&entries);
            let mut s = format!(
                "bundle: yes\nprogram: {} {}\nexe: {}\nsha256: {}\npayload files: {}\n",
                cfg.program_name,
                cfg.version,
                cfg.exe_name,
                sha,
                listing.len()
            );
            for (p, n) in &listing {
                s.push_str(&format!("  {p} ({n} bytes)\n"));
            }
            s.push_str(&stamped);
            s
        }
        None => format!("bundle: no\nsha256: {sha}\n{stamped}"),
    }
}

/// JSON fragment describing the stamped identity: the VERSIONINFO
/// strings read back from the PE + icon state. Empty when the file is
/// not a PE with resources.
fn stamped_json(bytes: &[u8]) -> String {
    let Some((summary, custom)) = stamped_summary(bytes) else {
        return String::new();
    };
    let fields: Vec<String> = [
        "FileDescription",
        "ProductName",
        "FileVersion",
        "ProductVersion",
        "CompanyName",
        "OriginalFilename",
    ]
    .iter()
    .filter_map(|k| version_string(&summary, k).map(|v| format!("\"{k}\":\"{}\"", json_escape(v))))
    .collect();
    let version = if fields.is_empty() {
        "null".to_string()
    } else {
        format!("{{{}}}", fields.join(","))
    };
    let sizes: Vec<String> = summary
        .icon_sizes
        .iter()
        .map(|s| format!("\"{}\"", json_escape(s)))
        .collect();
    let custom_s = match custom {
        Some(true) => "true",
        Some(false) => "false",
        None => "null",
    };
    format!(
        ",\"version_info\":{},\"icon\":{{\"custom\":{},\"sizes\":[{}]}}",
        version,
        custom_s,
        sizes.join(",")
    )
}

fn inspect_json(bytes: &[u8]) -> String {
    let sha = sha256_hex(bytes);
    let stamped = stamped_json(bytes);
    match source_from_bytes(bytes) {
        Some((cfg, blob, _lic)) => {
            let entries = unpack_archive(&blob).unwrap_or_default();
            let listing = payload_listing(&entries);
            let files: Vec<String> = listing
                .iter()
                .map(|(p, n)| format!("{{\"path\":\"{}\",\"size\":{}}}", json_escape(p), n))
                .collect();
            format!(
                "{{\"bundle\":true,\"program_name\":\"{}\",\"version\":\"{}\",\"exe_name\":\"{}\",\"compression\":\"{}\",\"crc_ok\":true,\"size\":{},\"sha256\":\"{}\",\"payload\":[{}]{}}}",
                json_escape(&cfg.program_name),
                json_escape(&cfg.version),
                json_escape(&cfg.exe_name),
                cfg.compression.as_str(),
                bytes.len(),
                sha,
                files.join(","),
                stamped
            )
        }
        None => format!(
            "{{\"bundle\":false,\"size\":{},\"sha256\":\"{}\"{}}}",
            bytes.len(),
            sha,
            stamped
        ),
    }
}

/// Entry point for `pack` / `inspect` / `strip`. `args[0]` is the
/// subcommand. Returns (exit code, text to print).
pub fn run_bundle_cli(args: &[String]) -> (u8, String) {
    let Some(cmd) = args.first().map(|s| s.as_str()) else {
        return (EXIT_USAGE, bundle_usage().to_string());
    };
    match cmd {
        "inspect" => run_inspect(&args[1..]),
        "pack" => run_pack(&args[1..]),
        "strip" => run_strip(&args[1..]),
        "extract" => run_extract(&args[1..]),
        _ => (EXIT_USAGE, bundle_usage().to_string()),
    }
}

/// Portable mode: extract a bundled file's payload into a directory.
/// No registry, no shortcuts, no uninstaller, no install.json.
fn run_extract(args: &[String]) -> (u8, String) {
    let mut scan = ArgScan { args, pos: 0 };
    let mut input: Option<String> = None;
    let mut to: Option<String> = None;
    let mut json = false;
    while !scan.done() {
        let Some(flag) = scan.next_flag() else { break };
        match flag {
            "--to" => match scan.value("--to") {
                Ok(v) => to = Some(v),
                Err(e) => return (EXIT_USAGE, e),
            },
            "--json" => json = true,
            s if !s.starts_with("--") && input.is_none() => input = Some(s.to_string()),
            _ => return (EXIT_USAGE, bundle_usage().to_string()),
        }
    }
    let (Some(input), Some(to)) = (input, to) else {
        return (EXIT_USAGE, bundle_usage().to_string());
    };
    let bytes = match fs::read(&input) {
        Ok(b) => b,
        Err(e) => return (EXIT_IO, format!("cannot read {input}: {e}")),
    };
    let Some((cfg, blob, _lic)) = source_from_bytes(&bytes) else {
        return (EXIT_VERIFY, format!("{input} carries no readable bundle"));
    };
    let target = Path::new(&to);
    match crate::install::extract_payload(&blob, target, false) {
        Ok(files) => {
            if json {
                (
                    EXIT_OK,
                    format!(
                        "{{\"ok\":true,\"program_name\":\"{}\",\"to\":\"{}\",\"files\":{}}}",
                        crate::json_escape(&cfg.program_name),
                        crate::json_escape(&to),
                        files.len()
                    ),
                )
            } else {
                (
                    EXIT_OK,
                    format!(
                        "Extracted {} files of {} to {to}",
                        files.len(),
                        cfg.program_name
                    ),
                )
            }
        }
        Err(e) => (EXIT_IO, format!("extract failed: {e}")),
    }
}

fn run_inspect(args: &[String]) -> (u8, String) {
    let mut json = false;
    let mut file: Option<String> = None;
    for a in args {
        match a.as_str() {
            "--json" => json = true,
            s if !s.starts_with("--") && file.is_none() => file = Some(s.to_string()),
            _ => return (EXIT_USAGE, bundle_usage().to_string()),
        }
    }
    let Some(file) = file else {
        return (EXIT_USAGE, bundle_usage().to_string());
    };
    match fs::read(&file) {
        Ok(bytes) => {
            if json {
                (EXIT_OK, inspect_json(&bytes))
            } else {
                (EXIT_OK, inspect_report(&bytes))
            }
        }
        Err(e) => (EXIT_IO, format!("cannot read {file}: {e}")),
    }
}

fn run_strip(args: &[String]) -> (u8, String) {
    let mut scan = ArgScan { args, pos: 0 };
    let mut input: Option<String> = None;
    let mut out_path: Option<String> = None;
    let mut json = false;
    while !scan.done() {
        let Some(flag) = scan.next_flag() else { break };
        match flag {
            "--out" => match scan.value("--out") {
                Ok(v) => out_path = Some(v),
                Err(e) => return (EXIT_USAGE, e),
            },
            "--json" => json = true,
            s if !s.starts_with("--") && input.is_none() => input = Some(s.to_string()),
            _ => return (EXIT_USAGE, bundle_usage().to_string()),
        }
    }
    let (Some(input), Some(out_path)) = (input, out_path) else {
        return (EXIT_USAGE, bundle_usage().to_string());
    };
    let bytes = match fs::read(&input) {
        Ok(b) => b,
        Err(e) => return (EXIT_IO, format!("cannot read {input}: {e}")),
    };
    let Some(found) = find_bundle(&bytes) else {
        return (EXIT_VERIFY, format!("{input} carries no bundle to strip"));
    };
    let stub = bytes[..found.stub_len].to_vec();
    if has_bundle(&stub) {
        return (EXIT_VERIFY, "strip verification failed".to_string());
    }
    if let Err(e) = fs::write(&out_path, &stub) {
        return (EXIT_IO, format!("cannot write {out_path}: {e}"));
    }
    let sha = sha256_hex(&stub);
    if json {
        (
            EXIT_OK,
            format!(
                "{{\"ok\":true,\"out\":\"{}\",\"size\":{},\"sha256\":\"{}\"}}",
                json_escape(&out_path),
                stub.len(),
                sha
            ),
        )
    } else {
        (
            EXIT_OK,
            format!("Stripped bundle -> {out_path} ({} bytes)", stub.len()),
        )
    }
}

fn run_pack(args: &[String]) -> (u8, String) {
    let mut scan = ArgScan { args, pos: 0 };
    let mut manifest: Option<String> = None;
    let mut payload_dir: Option<String> = None;
    let mut stub_path: Option<String> = None;
    let mut out_path: Option<String> = None;
    let mut json = false;
    let mut no_stamp = false;
    // Overrides; None = keep the manifest value.
    let mut o_name: Option<String> = None;
    let mut o_version: Option<String> = None;
    let mut o_exe: Option<String> = None;
    let mut o_tagline: Option<String> = None;
    let mut o_license: Option<String> = None;
    let mut o_scope: Option<Scope> = None;
    let mut o_autostart: Option<bool> = None;
    let mut o_tray = false;
    let mut o_minimized = false;
    while !scan.done() {
        let Some(flag) = scan.next_flag() else { break };
        let val = |scan: &mut ArgScan<'_>, f: &str| scan.value(f);
        match flag {
            "--manifest" => match val(&mut scan, flag) {
                Ok(v) => manifest = Some(v),
                Err(e) => return (EXIT_USAGE, e),
            },
            "--payload" => match val(&mut scan, flag) {
                Ok(v) => payload_dir = Some(v),
                Err(e) => return (EXIT_USAGE, e),
            },
            "--stub" => match val(&mut scan, flag) {
                Ok(v) => stub_path = Some(v),
                Err(e) => return (EXIT_USAGE, e),
            },
            "--out" => match val(&mut scan, flag) {
                Ok(v) => out_path = Some(v),
                Err(e) => return (EXIT_USAGE, e),
            },
            "--name" => match val(&mut scan, flag) {
                Ok(v) => o_name = Some(v),
                Err(e) => return (EXIT_USAGE, e),
            },
            "--version" => match val(&mut scan, flag) {
                Ok(v) => o_version = Some(v),
                Err(e) => return (EXIT_USAGE, e),
            },
            "--exe" => match val(&mut scan, flag) {
                Ok(v) => o_exe = Some(v),
                Err(e) => return (EXIT_USAGE, e),
            },
            "--tagline" => match val(&mut scan, flag) {
                Ok(v) => o_tagline = Some(v),
                Err(e) => return (EXIT_USAGE, e),
            },
            "--license" => match val(&mut scan, flag) {
                Ok(v) => o_license = Some(v),
                Err(e) => return (EXIT_USAGE, e),
            },
            "--scope" => match val(&mut scan, flag) {
                Ok(v) => match Scope::parse(&v) {
                    Some(s) => o_scope = Some(s),
                    None => return (EXIT_USAGE, format!("bad --scope value: {v}")),
                },
                Err(e) => return (EXIT_USAGE, e),
            },
            "--autostart" => o_autostart = Some(true),
            "--no-autostart" => o_autostart = Some(false),
            "--tray" => o_tray = true,
            "--minimized" => o_minimized = true,
            "--no-stamp" => no_stamp = true,
            "--json" => json = true,
            _ => return (EXIT_USAGE, bundle_usage().to_string()),
        }
    }
    let (Some(manifest), Some(payload_dir), Some(stub_path), Some(out_path)) =
        (manifest, payload_dir, stub_path, out_path)
    else {
        return (EXIT_USAGE, bundle_usage().to_string());
    };

    let manifest_path = PathBuf::from(&manifest);
    let manifest_text = match fs::read_to_string(&manifest_path) {
        Ok(t) => t,
        Err(e) => return (EXIT_IO, format!("cannot read manifest {manifest}: {e}")),
    };
    let mut cfg = match parse_config(&manifest_text) {
        Ok(c) => c,
        Err(e) => return (EXIT_IO, format!("manifest: {e}")),
    };
    if let Some(v) = o_name {
        cfg.program_name = v;
    }
    if let Some(v) = o_version {
        cfg.version = v;
    }
    if let Some(v) = o_exe {
        cfg.exe_name = v;
    }
    if let Some(v) = o_tagline {
        cfg.tagline = v;
    }
    if let Some(s) = o_scope {
        cfg.default_scope = s;
    }
    if let Some(b) = o_autostart {
        cfg.show_autostart = b;
    }
    if o_tray {
        cfg.show_tray = true;
    }
    if o_minimized {
        cfg.show_minimized = true;
    }

    // License: --license file, else the manifest's license_file resolved
    // relative to the manifest, else the stub's embedded license text.
    let license = if let Some(p) = &o_license {
        match fs::read_to_string(p) {
            Ok(t) => t,
            Err(e) => return (EXIT_IO, format!("cannot read license {p}: {e}")),
        }
    } else {
        let rel = manifest_path
            .parent()
            .map(|d| d.join(&cfg.license_file))
            .unwrap_or_else(|| PathBuf::from(&cfg.license_file));
        fs::read_to_string(&rel).unwrap_or_else(|_| crate::config::LICENSE_TEXT.to_string())
    };

    let stub = match fs::read(&stub_path) {
        Ok(b) => b,
        Err(e) => return (EXIT_IO, format!("cannot read stub {stub_path}: {e}")),
    };
    if has_bundle(&stub) {
        return (
            EXIT_IO,
            format!("stub {stub_path} already carries a bundle; strip it first"),
        );
    }
    let entries = match walk_payload(Path::new(&payload_dir)) {
        Ok(e) => e,
        Err(e) => return (EXIT_IO, format!("payload walk: {e}")),
    };
    // PE resource stamping (v0.6.0): VERSIONINFO always, plus the
    // project's icon when the manifest sets icon_file (resolved
    // relative to the manifest, as in template mode). --no-stamp
    // packs the pristine stub (strip then restores it byte-for-byte).
    let icon = if !no_stamp && !cfg.icon_file.is_empty() {
        let icon_path = manifest_path
            .parent()
            .map(|d| d.join(&cfg.icon_file))
            .unwrap_or_else(|| PathBuf::from(&cfg.icon_file));
        let raw = match fs::read(&icon_path) {
            Ok(b) => b,
            Err(e) => {
                return (
                    EXIT_IO,
                    format!("cannot read icon {}: {e}", icon_path.display()),
                )
            }
        };
        match crate::peres::parse_ico(&raw) {
            Ok(images) => Some(images),
            Err(e) => return (EXIT_IO, format!("icon {}: {e}", icon_path.display())),
        }
    } else {
        None
    };
    let stamp = StampOptions {
        enabled: !no_stamp,
        icon,
    };
    let out_name = Path::new(&out_path)
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "Setup.exe".to_string());
    let stamped_stub_len = match stamp_stub(&stub, &cfg, &out_name, &stamp) {
        Ok(s) => s.len(),
        Err(e) => return (EXIT_IO, format!("stamping stub: {e}")),
    };
    let packed = match build_packed_stamped(&stub, &cfg, &license, &entries, &out_name, &stamp) {
        Ok(p) => p,
        Err(e) => return (EXIT_IO, e),
    };
    if let Err(e) = fs::write(&out_path, &packed) {
        return (EXIT_IO, format!("cannot write {out_path}: {e}"));
    }
    // Verify by re-reading the written file: footer + CRC (inside
    // source_from_bytes), archive listing, and config round-trip.
    let verify = fs::read(&out_path).ok().and_then(|b| source_from_bytes(&b));
    let verified = match &verify {
        Some((vcfg, blob, _)) => {
            *vcfg == cfg
                && unpack_archive(blob)
                    .map(|es| {
                        payload_listing(&es) == payload_listing(&entries_to_archive(&entries))
                    })
                    .unwrap_or(false)
        }
        None => false,
    };
    if !verified {
        let _ = fs::remove_file(&out_path);
        return (
            EXIT_VERIFY,
            format!("pack verification failed for {out_path}; output removed"),
        );
    }
    let sha = sha256_hex(&packed);
    let stamped_icon = stamp.icon.is_some();
    if json {
        let files: Vec<String> = entries
            .iter()
            .map(|(p, d)| format!("{{\"path\":\"{}\",\"size\":{}}}", json_escape(p), d.len()))
            .collect();
        (
            EXIT_OK,
            format!(
                "{{\"ok\":true,\"out\":\"{}\",\"size\":{},\"sha256\":\"{}\",\"stub_size\":{},\"stamped_stub_size\":{},\"stamped\":{{\"version\":{},\"icon\":{}}},\"program_name\":\"{}\",\"version\":\"{}\",\"payload\":[{}]}}",
                json_escape(&out_path),
                packed.len(),
                sha,
                stub.len(),
                stamped_stub_len,
                stamp.enabled,
                stamped_icon,
                json_escape(&cfg.program_name),
                json_escape(&cfg.version),
                files.join(",")
            ),
        )
    } else {
        (
            EXIT_OK,
            format!(
                "Packed {} {} -> {out_path} ({} bytes, sha256 {sha}{})",
                cfg.program_name,
                cfg.version,
                packed.len(),
                if stamp.enabled {
                    if stamped_icon {
                        ", stamped: version info + project icon"
                    } else {
                        ", stamped: version info"
                    }
                } else {
                    ", not stamped (--no-stamp)"
                }
            ),
        )
    }
}

fn entries_to_archive(entries: &[(String, Vec<u8>)]) -> Vec<(String, Vec<u8>)> {
    entries.to_vec()
}
