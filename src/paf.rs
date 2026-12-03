//! PAF tree mode: generate a PortableApps.com Format directory tree
//! from a project's `installer.toml` + payload folder, ready for the
//! official PortableApps.com Installer to turn it into a `.paf.exe`.
//!
//! A PortableApps.com package is a directory-layout convention plus an
//! `App\AppInfo\appinfo.ini` manifest — the `.paf.exe` itself is an
//! NSIS installer produced by the official PA.c Installer. This module
//! therefore emits the TREE, not the exe: no NSIS dependency, and the
//! whole thing stays scriptable (`PortableApps.comInstaller.exe <dir>`
//! builds `<dir>_<PackageVersion>.paf.exe` from the command line).
//!
//! The `[paf]` section of `installer.toml` carries the PA.c-specific
//! fields; everything else (name, version, exe, publisher, icon,
//! license) is reused from the manifest as-is. Apps that already write
//! their settings next to their exe can point `[Control] Start`
//! directly at the payload exe (the default); apps that leak settings
//! into `%APPDATA%` need the official PortableApps.com Launcher, which
//! this module does not replace.
//!
//! ## The unattended contract
//!
//! Run with the tree directory as its only argument, the official
//! installer (3.9.22 is the tested version) builds without a GUI and
//! exits on success — but only when the tree is complete. Its builder
//! source (shipped inside its own package) shows why: every missing
//! piece is either an interactive prompt (MessageBox / input box) or
//! a logged error, and a logged error makes the wizard stop at its
//! finish page instead of exiting. On a headless runner either way
//! the process waits forever. The pieces it checks are:
//!
//! - an `.exe` at the tree root (the launcher slot; `paf-tree` fills
//!   it with a copy of the `Start` executable, named `<AppID>.exe`)
//! - `help.html` at the tree root
//! - `App\AppInfo\appicon.ico`, `appicon_16.png` and `appicon_32.png`
//!   (the PNGs are derived from the manifest icon when the `.ico` has
//!   no PNG frames at those sizes)
//! - the `[Details] Name` / `AppID` and `[Version] DisplayVersion` /
//!   `PackageVersion` entries in `appinfo.ini`
//! - a `[Control] Start` whose target file exists in the tree
//!
//! `write_paf_tree` therefore refuses to emit a tree that would send
//! the installer interactive: anything it cannot generate or verify
//! is a hard error naming the gap. `--invoke-installer` additionally
//! runs the installer under a timeout (default
//! [`DEFAULT_INSTALLER_TIMEOUT_SECS`] seconds) and kills it when the
//! deadline passes, so a tree that still slips through fails in
//! minutes, not at the CI job's six-hour limit.

use crate::bundle::{walk_payload, EXIT_IO, EXIT_OK, EXIT_USAGE, EXIT_VERIFY};
use crate::{json_escape, parse_config, strip_value, InstallerConfig};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

/// Version of the PortableApps.com Format spec this module emits.
pub const PAF_FORMAT_VERSION: &str = "3.9";

// ---------------------------------------------------------------- options

/// The PortableApps.com-specific identity of a project, resolved from
/// the `[paf]` section of `installer.toml` over per-project defaults.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PafOptions {
    /// Menu display name; default `<program_name> Portable`.
    pub name: String,
    /// PA.c AppID (also the conventional folder name); default
    /// `<program_name>Portable`.
    pub appid: String,
    /// Directory under `App\` holding the payload; default
    /// `<program_name>`.
    pub base_app_name: String,
    /// Platform category (Utilities, Education, ...); omitted when empty.
    pub category: String,
    /// Platform description; default `tagline`.
    pub description: String,
    /// Project homepage; omitted when empty.
    pub homepage: String,
    /// Language string; default `Multilingual`.
    pub language: String,
    /// `[License]` flags — all default to `false`; set them honestly.
    pub shareable: bool,
    pub open_source: bool,
    pub freeware: bool,
    pub commercial_use: bool,
    /// 4-part numeric package version; derived from `version` unless set.
    pub package_version: String,
    /// `[Control] Start` value, relative to the app folder; default
    /// `App\<base_app_name>\<exe_name>`.
    pub start: String,
    /// Executable the official installer's `[CheckRunning]` section
    /// should close before installing, relative to the package root
    /// (e.g. `App\Name\tool.exe`); empty = no installer.ini emitted.
    pub close_exe: String,
    /// Friendly name for that executable (`CloseName=`); empty = omitted.
    pub close_name: String,
}

/// Derive the 4-part numeric `PackageVersion` from a project version:
/// `1.0` -> `1.0.0.0`, `3.1.2` -> `3.1.2.0`. Errors name the escape
/// hatch (an explicit `[paf] package_version`) for non-numeric or
/// over-long versions.
pub fn package_version_from(version: &str) -> Result<String, String> {
    let version = version.trim();
    if version.is_empty() {
        return Err("version is empty; set version or [paf] package_version".to_string());
    }
    let mut parts: Vec<u32> = Vec::new();
    for part in version.split('.') {
        let n = part.trim().parse::<u32>().map_err(|_| {
            format!(
                "PackageVersion must be numeric x.x.x.x; version {version:?} needs an explicit [paf] package_version"
            )
        })?;
        parts.push(n);
    }
    if parts.len() > 4 {
        return Err(format!(
            "version {version:?} has more than 4 numeric parts; set [paf] package_version explicitly"
        ));
    }
    while parts.len() < 4 {
        parts.push(0);
    }
    Ok(parts
        .iter()
        .map(|p| p.to_string())
        .collect::<Vec<_>>()
        .join("."))
}

/// PA.c AppIDs are used as folder names, registry keys and installer
/// filenames: letters, digits, `-` and `_` only.
fn validate_appid(appid: &str) -> Result<(), String> {
    if appid.is_empty() {
        return Err("AppID must not be empty; set [paf] appid".to_string());
    }
    if !appid
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err(format!(
            "AppID {appid:?} must be letters, digits, '-' or '_' only; set [paf] appid"
        ));
    }
    Ok(())
}

/// The base_app_name becomes a path component (`App\<base>\`), so it
/// must be a plain single-component name.
fn validate_base_app_name(base: &str) -> Result<(), String> {
    if base.is_empty() || base == ".." || base.contains(['/', '\\', ':', '*']) {
        return Err(format!(
            "base_app_name {base:?} must be a single plain folder name; set [paf] base_app_name"
        ));
    }
    Ok(())
}

impl PafOptions {
    /// Defaults derived from the project config. Infallible apart from
    /// the `PackageVersion` derivation (see `package_version_from`).
    pub fn from_config(cfg: &InstallerConfig) -> Result<Self, String> {
        let package_version = package_version_from(&cfg.version)?;
        Ok(Self {
            name: format!("{} Portable", cfg.program_name),
            appid: format!("{}Portable", cfg.program_name),
            base_app_name: cfg.program_name.clone(),
            category: String::new(),
            description: cfg.tagline.clone(),
            homepage: String::new(),
            language: "Multilingual".to_string(),
            shareable: false,
            open_source: false,
            freeware: false,
            commercial_use: false,
            package_version,
            start: format!("App\\{}\\{}", cfg.program_name, cfg.exe_name),
            close_exe: String::new(),
            close_name: String::new(),
        })
    }
}

/// Parse the `[paf]` section of an `installer.toml` and resolve it over
/// the per-project defaults. Unknown keys are errors (typo protection);
/// a missing `[paf]` section yields pure defaults. The rest of the
/// manifest is ignored here — `parse_config` handles it.
pub fn parse_paf_section(manifest_text: &str, cfg: &InstallerConfig) -> Result<PafOptions, String> {
    let mut paf = PafOptions::from_config(cfg)?;
    let mut map: BTreeMap<String, String> = BTreeMap::new();
    let mut in_paf = false;
    for (lineno, raw_line) in manifest_text.lines().enumerate() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') {
            in_paf = line == "[paf]";
            continue;
        }
        if !in_paf {
            continue;
        }
        let Some(eq) = line.find('=') else {
            return Err(format!(
                "installer.toml [paf] line {}: expected key = value",
                lineno + 1
            ));
        };
        let key = line[..eq].trim().to_string();
        let raw = line[eq + 1..].trim();
        let value = if raw.starts_with('"') {
            strip_value(raw)
        } else {
            strip_value(raw.split('#').next().unwrap_or(""))
        };
        map.insert(key, value);
    }
    let get = |k: &str| map.get(k);
    let boolean = |k: &str| -> Result<Option<bool>, String> {
        match map.get(k) {
            None => Ok(None),
            Some(v) if v == "true" => Ok(Some(true)),
            Some(v) if v == "false" => Ok(Some(false)),
            Some(v) => Err(format!("bad boolean for [paf] {k}: {v}")),
        }
    };
    if let Some(v) = get("name") {
        paf.name = v.clone();
    }
    if let Some(v) = get("appid") {
        validate_appid(v)?;
        paf.appid = v.clone();
    }
    if let Some(v) = get("base_app_name") {
        validate_base_app_name(v)?;
        paf.base_app_name = v.clone();
    }
    if let Some(v) = get("category") {
        paf.category = v.clone();
    }
    if let Some(v) = get("description") {
        paf.description = v.clone();
    }
    if let Some(v) = get("homepage") {
        paf.homepage = v.clone();
    }
    if let Some(v) = get("language") {
        paf.language = v.clone();
    }
    if let Some(b) = boolean("shareable")? {
        paf.shareable = b;
    }
    if let Some(b) = boolean("open_source")? {
        paf.open_source = b;
    }
    if let Some(b) = boolean("freeware")? {
        paf.freeware = b;
    }
    if let Some(b) = boolean("commercial_use")? {
        paf.commercial_use = b;
    }
    if let Some(v) = get("package_version") {
        paf.package_version =
            package_version_from(v).map_err(|e| format!("[paf] package_version: {e}"))?;
    }
    if let Some(v) = get("start") {
        paf.start = v.clone();
    }
    if let Some(v) = get("close_exe") {
        paf.close_exe = v.clone();
    }
    if let Some(v) = get("close_name") {
        paf.close_name = v.clone();
    }
    for k in map.keys() {
        if ![
            "name",
            "appid",
            "base_app_name",
            "category",
            "description",
            "homepage",
            "language",
            "shareable",
            "open_source",
            "freeware",
            "commercial_use",
            "package_version",
            "start",
            "close_exe",
            "close_name",
        ]
        .contains(&k.as_str())
        {
            return Err(format!("unknown [paf] key: {k}"));
        }
    }
    validate_base_app_name(&paf.base_app_name)?;
    Ok(paf)
}

// ------------------------------------------------------------- generation

/// Generate `App\AppInfo\appinfo.ini` (CRLF line endings, as the PA.c
/// tools write them). Empty optional fields are omitted rather than
/// written as empty values.
pub fn appinfo_ini(cfg: &InstallerConfig, paf: &PafOptions) -> String {
    let mut lines: Vec<String> = vec![
        "[Format]".to_string(),
        "Type=PortableApps.comFormat".to_string(),
        format!("Version={PAF_FORMAT_VERSION}"),
        String::new(),
        "[Details]".to_string(),
        format!("Name={}", paf.name),
        format!("AppID={}", paf.appid),
        format!("BaseAppName={}", paf.base_app_name),
        format!("Publisher={}", cfg.publisher),
    ];
    if !paf.homepage.is_empty() {
        lines.push(format!("Homepage={}", paf.homepage));
    }
    if !paf.category.is_empty() {
        lines.push(format!("Category={}", paf.category));
    }
    if !paf.description.is_empty() {
        lines.push(format!("Description={}", paf.description));
    }
    lines.push(format!("Language={}", paf.language));
    lines.push(String::new());
    lines.push("[License]".to_string());
    lines.push(format!("Shareable={}", paf.shareable));
    lines.push(format!("OpenSource={}", paf.open_source));
    lines.push(format!("Freeware={}", paf.freeware));
    lines.push(format!("CommercialUse={}", paf.commercial_use));
    lines.push(String::new());
    lines.push("[Version]".to_string());
    lines.push(format!("PackageVersion={}", paf.package_version));
    lines.push(format!("DisplayVersion={}", cfg.version));
    lines.push(String::new());
    lines.push("[Control]".to_string());
    lines.push("Icons=1".to_string());
    lines.push(format!("Start={}", paf.start));
    lines.push(String::new());
    lines.join("\r\n")
}

/// Generate the optional `installer.ini` the official installer reads
/// (CRLF). Only emitted when `[paf] close_exe` is set, and omitted when
/// it names the same executable as `Start` — the installer already
/// checks that one. Returns `None` when there is nothing to write.
pub fn installer_ini(paf: &PafOptions) -> Option<String> {
    let close = paf.close_exe.trim();
    if close.is_empty() || close == paf.start.trim() {
        return None;
    }
    let mut lines = vec!["[CheckRunning]".to_string(), format!("CloseEXE={}", close)];
    if !paf.close_name.is_empty() {
        lines.push(format!("CloseName={}", paf.close_name));
    }
    Some(lines.join("\r\n") + "\r\n")
}

/// PNG magic: an `.ico` frame starting with these bytes is stored
/// as-is; anything else is a BMP/DIB frame and is skipped (the PA.c
/// Platform renders PNG frames directly, BMP frames stay in the .ico).
const PNG_MAGIC: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];

/// Extract the PNG frames of a parsed `.ico` as `(name, bytes)` pairs
/// named `appicon_<width>.png` (width 0 = 256, per the ICO directory
/// convention). BMP frames are skipped; frames of equal width keep the
/// first one.
pub fn png_frames_from_ico(images: &[crate::peres::IcoImage]) -> Vec<(String, Vec<u8>)> {
    let mut seen: Vec<u32> = Vec::new();
    let mut out = Vec::new();
    for img in images {
        if !img.data.starts_with(&PNG_MAGIC) {
            continue;
        }
        let w = if img.width == 0 {
            256
        } else {
            img.width as u32
        };
        if seen.contains(&w) {
            continue;
        }
        seen.push(w);
        out.push((format!("appicon_{w}.png"), img.data.clone()));
    }
    out
}

/// Icon sizes the PortableApps.com Installer refuses to build
/// without: it checks for `appicon.ico`, `appicon_16.png` and
/// `appicon_32.png` in `App\AppInfo` before compiling.
pub const REQUIRED_ICON_PNG_SIZES: [u32; 2] = [16, 32];

fn le_u16(data: &[u8], off: usize) -> Result<u16, String> {
    let b = data
        .get(off..off + 2)
        .ok_or("icon DIB frame runs past EOF")?;
    Ok(u16::from_le_bytes([b[0], b[1]]))
}

fn le_u32(data: &[u8], off: usize) -> Result<u32, String> {
    let b = data
        .get(off..off + 4)
        .ok_or("icon DIB frame runs past EOF")?;
    Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

fn le_i32(data: &[u8], off: usize) -> Result<i32, String> {
    Ok(le_u32(data, off)? as i32)
}

/// Decode a BMP/DIB `.ico` frame to `(width, height, RGBA)` with
/// top-down rows. Supports the uncompressed 8bpp (palette), 24bpp and
/// 32bpp frames real icon files use. The AND mask supplies the alpha
/// channel for frames that have none — and for 32bpp frames whose
/// alpha bytes are all zero, a widespread broken variant that stores
/// transparency only in the mask.
pub fn dib_to_rgba(img: &crate::peres::IcoImage) -> Result<(u32, u32, Vec<u8>), String> {
    let d = &img.data;
    if d.len() < 40 {
        return Err("icon DIB frame is too small for a BITMAPINFOHEADER".to_string());
    }
    let header_size = le_u32(d, 0)? as usize;
    if header_size < 40 {
        return Err(format!(
            "icon DIB frame has a {header_size}-byte header; expected BITMAPINFOHEADER"
        ));
    }
    let width = le_i32(d, 4)?;
    let height_raw = le_i32(d, 8)?;
    if width <= 0 || height_raw == 0 {
        return Err(format!(
            "icon DIB frame has invalid dimensions {width}x{height_raw}"
        ));
    }
    // ICO DIBs store XOR + AND bitmaps stacked, so a positive height
    // is twice the real height and rows are bottom-up.
    let (height, bottom_up) = if height_raw > 0 {
        (height_raw / 2, true)
    } else {
        (-height_raw, false)
    };
    if height <= 0 {
        return Err(format!("icon DIB frame has invalid height {height_raw}"));
    }
    let (width, height) = (width as u32, height as u32);
    let bit_count = le_u16(d, 14)?;
    let compression = le_u32(d, 16)?;
    if compression != 0 {
        return Err(format!(
            "icon DIB frame uses compression {compression}; only uncompressed (BI_RGB) frames can be converted"
        ));
    }
    let palette_entries = match bit_count {
        8 => {
            let used = le_u32(d, 32)? as usize;
            if used == 0 {
                256
            } else {
                used
            }
        }
        24 | 32 => 0,
        other => {
            return Err(format!(
                "icon DIB frame is {other}bpp; only 8, 24 or 32bpp frames can be converted to PNG — supply an icon with PNG frames or a 32bpp frame"
            ))
        }
    };
    let palette_off = header_size;
    let xor_off = palette_off + palette_entries * 4;
    let xor_stride = (width as usize * bit_count as usize).div_ceil(32) * 4;
    let and_stride = (width as usize).div_ceil(32) * 4;
    let and_off = xor_off + xor_stride * height as usize;
    if bit_count == 8 && d.len() < xor_off {
        return Err("icon DIB frame palette runs past EOF".to_string());
    }
    if d.len() < and_off {
        return Err("icon DIB frame pixel data runs past EOF".to_string());
    }
    let mask_alpha = |x: u32, y_from_bottom: usize| -> u8 {
        let byte = d
            .get(and_off + y_from_bottom * and_stride + (x as usize) / 8)
            .copied()
            .unwrap_or(0);
        if byte & (0x80 >> (x % 8)) != 0 {
            0
        } else {
            255
        }
    };
    let mut rgba = vec![0u8; (width * height * 4) as usize];
    let mut any_alpha = false;
    for y_top in 0..height {
        let y_src = if bottom_up {
            (height - 1 - y_top) as usize
        } else {
            y_top as usize
        };
        for x in 0..width {
            let out = ((y_top * width + x) * 4) as usize;
            let row = xor_off + y_src * xor_stride;
            match bit_count {
                32 => {
                    let p = row + (x as usize) * 4;
                    rgba[out] = d[p + 2];
                    rgba[out + 1] = d[p + 1];
                    rgba[out + 2] = d[p];
                    rgba[out + 3] = d[p + 3];
                    if d[p + 3] != 0 {
                        any_alpha = true;
                    }
                }
                24 => {
                    let p = row + (x as usize) * 3;
                    rgba[out] = d[p + 2];
                    rgba[out + 1] = d[p + 1];
                    rgba[out + 2] = d[p];
                    rgba[out + 3] = mask_alpha(x, y_src);
                }
                _ => {
                    // 8bpp palette index.
                    let idx = d[row + x as usize] as usize;
                    let p = palette_off + idx * 4;
                    let (b, g, r) = match d.get(p..p + 3) {
                        Some(px) => (px[0], px[1], px[2]),
                        None => return Err("icon DIB palette index out of range".to_string()),
                    };
                    rgba[out] = r;
                    rgba[out + 1] = g;
                    rgba[out + 2] = b;
                    rgba[out + 3] = mask_alpha(x, y_src);
                }
            }
        }
    }
    if bit_count == 32 && !any_alpha {
        // Alpha bytes all zero: the AND mask is the real transparency.
        for y_top in 0..height {
            let y_src = if bottom_up {
                (height - 1 - y_top) as usize
            } else {
                y_top as usize
            };
            for x in 0..width {
                let out = ((y_top * width + x) * 4) as usize;
                rgba[out + 3] = mask_alpha(x, y_src);
            }
        }
    }
    Ok((width, height, rgba))
}

/// Nearest-neighbour scale of an RGBA buffer. Crude, but icons are
/// small and the result only feeds the installer's header and the
/// platform menu.
fn scale_rgba(width: u32, height: u32, rgba: &[u8], target_w: u32, target_h: u32) -> Vec<u8> {
    let mut out = vec![0u8; (target_w * target_h * 4) as usize];
    for y in 0..target_h {
        let sy = (y * height / target_h) as usize;
        for x in 0..target_w {
            let sx = (x * width / target_w) as usize;
            let src = (sy * width as usize + sx) * 4;
            let dst = ((y * target_w + x) * 4) as usize;
            out[dst..dst + 4].copy_from_slice(&rgba[src..src + 4]);
        }
    }
    out
}

/// Adler-32, the zlib trailer checksum (hand-rolled, like the rest).
fn adler32(data: &[u8]) -> u32 {
    const MOD: u32 = 65_521;
    let (mut a, mut b) = (1u32, 0u32);
    for chunk in data.chunks(4096) {
        for &x in chunk {
            a += x as u32;
            b += a;
        }
        a %= MOD;
        b %= MOD;
    }
    (b << 16) | a
}

fn png_chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    let mut crc_data = Vec::with_capacity(4 + data.len());
    crc_data.extend_from_slice(kind);
    crc_data.extend_from_slice(data);
    out.extend_from_slice(&crate::bundle::crc32(&crc_data).to_be_bytes());
}

/// Encode an RGBA buffer (top-down rows, 4 bytes per pixel) as a PNG:
/// 8-bit RGBA, filter 0 per scanline, IDAT is a zlib stream around
/// this crate's own DEFLATE encoder.
pub fn png_encode(width: u32, height: u32, rgba: &[u8]) -> Result<Vec<u8>, String> {
    let stride = (width as usize).checked_mul(4).ok_or("icon too wide")?;
    let expected = stride
        .checked_mul(height as usize)
        .ok_or("icon too large")?;
    if width == 0 || height == 0 || rgba.len() != expected {
        return Err(format!(
            "PNG encode: {width}x{height} needs {expected} RGBA bytes, got {}",
            rgba.len()
        ));
    }
    let mut raw = Vec::with_capacity(expected + height as usize);
    for y in 0..height as usize {
        raw.push(0);
        raw.extend_from_slice(&rgba[y * stride..(y + 1) * stride]);
    }
    let mut idat = vec![0x78, 0x9C];
    idat.extend_from_slice(&crate::deflate::deflate(&raw));
    idat.extend_from_slice(&adler32(&raw).to_be_bytes());
    let mut png = Vec::with_capacity(idat.len() + 64);
    png.extend_from_slice(&PNG_MAGIC);
    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&width.to_be_bytes());
    ihdr.extend_from_slice(&height.to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]); // 8-bit RGBA, deflate, no interlace
    png_chunk(&mut png, b"IHDR", &ihdr);
    png_chunk(&mut png, b"IDAT", &idat);
    png_chunk(&mut png, b"IEND", &[]);
    Ok(png)
}

/// Decode a PNG (8-bit, colour types 0/2/3/4/6) to `(width, height,
/// RGBA)`. Used to derive the installer's required icon sizes from a
/// PNG frame at some other size. The IDAT zlib stream is unwrapped
/// and inflated with this crate's own decoder; all five PNG row
/// filters are reversed.
pub fn png_decode(data: &[u8]) -> Result<(u32, u32, Vec<u8>), String> {
    if !data.starts_with(&PNG_MAGIC) {
        return Err("not a PNG file".to_string());
    }
    let be_u32 = |b: &[u8]| -> u32 { u32::from_be_bytes([b[0], b[1], b[2], b[3]]) };
    let mut pos = 8usize;
    let (mut width, mut height, mut bit_depth, mut color_type) = (0u32, 0u32, 0u8, 0u8);
    let mut palette: Vec<u8> = Vec::new();
    let mut idat: Vec<u8> = Vec::new();
    while pos + 8 <= data.len() {
        let len = be_u32(&data[pos..pos + 4]) as usize;
        let kind = &data[pos + 4..pos + 8];
        let body = data
            .get(pos + 8..pos + 8 + len)
            .ok_or("PNG chunk runs past EOF")?;
        match kind {
            b"IHDR" => {
                if body.len() < 13 {
                    return Err("PNG IHDR is too small".to_string());
                }
                width = be_u32(&body[0..4]);
                height = be_u32(&body[4..8]);
                bit_depth = body[8];
                color_type = body[9];
            }
            b"PLTE" => palette = body.to_vec(),
            b"IDAT" => idat.extend_from_slice(body),
            b"IEND" => break,
            _ => {}
        }
        pos += 8 + len + 4;
    }
    if width == 0 || height == 0 || idat.is_empty() {
        return Err("PNG has no IHDR or no IDAT".to_string());
    }
    if bit_depth != 8 {
        return Err(format!(
            "PNG icon frame is {bit_depth}-bit; only 8-bit frames can be converted"
        ));
    }
    let channels: usize = match color_type {
        0 => 1,
        2 => 3,
        3 => 1,
        4 => 2,
        6 => 4,
        other => return Err(format!("PNG icon frame uses colour type {other}")),
    };
    // IDAT is a zlib stream: 2-byte header, raw DEFLATE, Adler-32.
    if idat.len() < 6 || idat[0] & 0x0F != 8 {
        return Err("PNG IDAT is not a zlib stream".to_string());
    }
    let raw = crate::deflate::inflate(&idat[2..idat.len() - 4])
        .map_err(|e| format!("PNG IDAT inflate failed: {e}"))?;
    let stride = width as usize * channels;
    if raw.len() < (stride + 1) * height as usize {
        return Err("PNG pixel data is truncated".to_string());
    }
    // Reverse the per-row filters (bpp = channels at 8-bit depth).
    let mut pixels = vec![0u8; stride * height as usize];
    for y in 0..height as usize {
        let filter = raw[y * (stride + 1)];
        let row = &raw[y * (stride + 1) + 1..y * (stride + 1) + 1 + stride];
        // Copy the previous row so the current row can be written
        // while it is being unfiltered (icons are tiny; this is the
        // simple shape).
        let prev: Option<Vec<u8>> = if y == 0 {
            None
        } else {
            Some(pixels[(y - 1) * stride..y * stride].to_vec())
        };
        let out_row = &mut pixels[y * stride..(y + 1) * stride];
        for x in 0..stride {
            let a = if x >= channels {
                out_row[x - channels]
            } else {
                0
            };
            let b = prev.as_ref().map_or(0, |p| p[x]);
            let c = if x >= channels {
                prev.as_ref().map_or(0, |p| p[x - channels])
            } else {
                0
            };
            let predictor = match filter {
                0 => 0,
                1 => a,
                2 => b,
                3 => ((a as u16 + b as u16) / 2) as u8,
                4 => {
                    let p = a as i32 + b as i32 - c as i32;
                    let (pa, pb, pc) = (
                        (p - a as i32).abs(),
                        (p - b as i32).abs(),
                        (p - c as i32).abs(),
                    );
                    if pa <= pb && pa <= pc {
                        a
                    } else if pb <= pc {
                        b
                    } else {
                        c
                    }
                }
                other => return Err(format!("PNG row uses unknown filter {other}")),
            };
            out_row[x] = row[x].wrapping_add(predictor);
        }
    }
    let mut rgba = vec![0u8; (width * height * 4) as usize];
    for i in 0..(width * height) as usize {
        let src = i * channels;
        let dst = i * 4;
        match color_type {
            0 => {
                rgba[dst] = pixels[src];
                rgba[dst + 1] = pixels[src];
                rgba[dst + 2] = pixels[src];
                rgba[dst + 3] = 255;
            }
            2 => {
                rgba[dst..dst + 3].copy_from_slice(&pixels[src..src + 3]);
                rgba[dst + 3] = 255;
            }
            3 => {
                let idx = pixels[src] as usize * 3;
                let px = palette
                    .get(idx..idx + 3)
                    .ok_or("PNG palette index out of range")?;
                rgba[dst..dst + 3].copy_from_slice(px);
                rgba[dst + 3] = 255;
            }
            4 => {
                rgba[dst] = pixels[src];
                rgba[dst + 1] = pixels[src];
                rgba[dst + 2] = pixels[src];
                rgba[dst + 3] = pixels[src + 1];
            }
            _ => {
                rgba[dst..dst + 4].copy_from_slice(&pixels[src..src + 4]);
            }
        }
    }
    Ok((width, height, rgba))
}

/// Decode one icon frame (PNG or DIB) to RGBA.
fn frame_to_rgba(img: &crate::peres::IcoImage) -> Result<(u32, u32, Vec<u8>), String> {
    if img.data.starts_with(&PNG_MAGIC) {
        png_decode(&img.data)
    } else {
        dib_to_rgba(img)
    }
}

/// Derive `appicon_<want>.png` from the icon's frames at other
/// sizes: an exact-size frame wins, then the smallest larger frame,
/// then the largest smaller one; the chosen frame is decoded and
/// scaled.
fn derive_icon_png(images: &[crate::peres::IcoImage], want: u32) -> Result<Vec<u8>, String> {
    let frame_width = |img: &crate::peres::IcoImage| -> u32 {
        if img.width == 0 {
            256
        } else {
            img.width as u32
        }
    };
    let mut frames: Vec<&crate::peres::IcoImage> = images.iter().collect();
    if frames.is_empty() {
        return Err(format!(
            "the icon has no frame that can supply appicon_{want}.png: the PortableApps.com Installer requires it, so the icon needs a PNG or BMP/DIB frame"
        ));
    }
    frames.sort_by_key(|i| {
        let w = frame_width(i);
        (
            std::cmp::Reverse(w == want),
            w < want,
            if w >= want { w } else { u32::MAX - w },
        )
    });
    let img = frames[0];
    let (w, h, rgba) = frame_to_rgba(img)
        .map_err(|e| format!("cannot derive appicon_{want}.png from the icon: {e}"))?;
    if w == want && h == want {
        png_encode(w, h, &rgba)
    } else {
        let scaled = scale_rgba(w, h, &rgba, want, want);
        png_encode(want, want, &scaled)
    }
}

/// The full PNG set for `App\AppInfo`: every PNG frame of the icon,
/// plus derived `appicon_16.png` / `appicon_32.png` when the icon has
/// no PNG frame at those sizes (the installer will not build without
/// them — see the module docs). Errors name the gap instead of
/// emitting an incomplete set.
pub fn appicon_png_set(
    images: &[crate::peres::IcoImage],
) -> Result<Vec<(String, Vec<u8>)>, String> {
    let mut out = png_frames_from_ico(images);
    for want in REQUIRED_ICON_PNG_SIZES {
        let name = format!("appicon_{want}.png");
        if out.iter().any(|(n, _)| n == &name) {
            continue;
        }
        let png = derive_icon_png(images, want)?;
        out.push((name, png));
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(out)
}

/// Generate the root `help.html` the PortableApps.com Installer expects
/// to find in the app folder. Minimal on purpose.
pub fn help_html(cfg: &InstallerConfig, paf: &PafOptions) -> String {
    let description = if paf.description.is_empty() {
        String::new()
    } else {
        format!("<p>{}</p>\n", json_escape(&paf.description))
    };
    format!(
        "<!DOCTYPE html>\n<html>\n<head>\n<meta charset=\"utf-8\">\n<title>{name} Help</title>\n</head>\n<body>\n<h1>{name}</h1>\n{description}<p>Version {version}. Publisher: {publisher}.</p>\n</body>\n</html>\n",
        name = json_escape(&paf.name),
        description = description,
        version = json_escape(&cfg.version),
        publisher = json_escape(&cfg.publisher),
    )
}

// ------------------------------------------------------------------- tree

/// What `write_paf_tree` produced, for reporting.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PafTreeReport {
    pub out: PathBuf,
    pub appid: String,
    pub name: String,
    pub package_version: String,
    pub payload_files: usize,
    pub appinfo: PathBuf,
}

/// Resolve `[Control] Start` to the payload-relative path it points
/// at (`App\<base_app_name>\<rest>` -> `<rest>`). The official
/// installer errors out when the Start target is not in the tree, so
/// anything outside the payload area is rejected here instead, with
/// the reason.
fn start_payload_rel(paf: &PafOptions) -> Result<String, String> {
    let start = paf.start.replace('\\', "/");
    let parts: Vec<&str> = start.split('/').filter(|s| !s.is_empty()).collect();
    if parts.len() < 3
        || !parts[0].eq_ignore_ascii_case("App")
        || !parts[1].eq_ignore_ascii_case(&paf.base_app_name)
    {
        return Err(format!(
            "[paf] start {:?} does not point into App\\{}\\ (the payload area); the PortableApps.com Installer requires the Start target to be a file in the tree — point start at the payload executable",
            paf.start, paf.base_app_name
        ));
    }
    Ok(parts[2..].join("/"))
}

/// Write the PortableApps.com Format tree for a project:
///
/// ```text
/// <out>/
///   <AppID>.exe                    (copy of the Start executable: the
///                                   root launcher slot the official
///                                   installer requires)
///   App/AppInfo/appinfo.ini
///   App/AppInfo/appicon.ico
///   App/AppInfo/appicon_<w>.png    (PNG frames of the icon, with
///                                   appicon_16.png / appicon_32.png
///                                   derived when the icon lacks them)
///   App/AppInfo/installer.ini      (when [paf] close_exe is set)
///   App/AppInfo/EULA.txt           (the manifest's license file)
///   App/<base_app_name>/...        (the payload)
///   Data/                          (empty; the app's settings dir)
///   help.html
/// ```
///
/// The tree is generated to the unattended contract in the module
/// docs: everything the official installer checks for is present, and
/// anything that cannot be generated or verified (no `icon_file`, an
/// icon with no usable frame, an unreadable license file, a `Start`
/// target outside the payload) is a hard error before anything is
/// written — never a tree that sends the installer interactive.
///
/// Refuses to write into an existing directory unless `force` is set;
/// with `force` it creates/overwrites its own files and leaves
/// anything else in place (a root `<AppID>.exe` whose bytes differ
/// from the Start executable is assumed to be a real launcher placed
/// there on purpose and is left alone). The icon is validated with
/// the same `.ico` parser `pack` uses before it is copied.
pub fn write_paf_tree(
    out: &Path,
    cfg: &InstallerConfig,
    paf: &PafOptions,
    payload_dir: &Path,
    license_path: Option<&Path>,
    icon_path: Option<&Path>,
    force: bool,
) -> Result<PafTreeReport, String> {
    validate_appid(&paf.appid)?;
    validate_base_app_name(&paf.base_app_name)?;
    if out.exists() && !force {
        return Err(format!(
            "output directory {} already exists; use --force to write into it",
            out.display()
        ));
    }
    // ---- Validate and prepare everything before writing a byte. ----
    let entries = walk_payload(payload_dir).map_err(|e| format!("payload walk: {e}"))?;
    let start_rel = start_payload_rel(paf)?;
    let start_entry = entries
        .iter()
        .find(|(rel, _)| rel.eq_ignore_ascii_case(&start_rel))
        .ok_or_else(|| {
            format!(
                "[paf] start {:?} points at payload file {start_rel:?}, which is not in {}; the PortableApps.com Installer requires the Start target to exist in the tree",
                paf.start,
                payload_dir.display()
            )
        })?;
    let start_bytes = start_entry.1.clone();
    let Some(icon) = icon_path else {
        return Err(
            "the manifest sets no icon_file, but the PortableApps.com Installer requires App\\AppInfo\\appicon.ico, appicon_16.png and appicon_32.png and will not build without them; set icon_file in installer.toml"
                .to_string(),
        );
    };
    let icon_raw =
        fs::read(icon).map_err(|e| format!("cannot read icon {}: {e}", icon.display()))?;
    let icon_images =
        crate::peres::parse_ico(&icon_raw).map_err(|e| format!("icon {}: {e}", icon.display()))?;
    let icon_pngs =
        appicon_png_set(&icon_images).map_err(|e| format!("icon {}: {e}", icon.display()))?;
    let license_text = match license_path {
        Some(path) => Some(
            fs::read_to_string(path)
                .map_err(|e| format!("cannot read license file {}: {e}", path.display()))?,
        ),
        None => None,
    };

    // ---- Write the tree. ----
    let app_info = out.join("App").join("AppInfo");
    let base_app = out.join("App").join(&paf.base_app_name);
    for dir in [&app_info, &base_app, &out.join("Data")] {
        fs::create_dir_all(dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    }
    for (rel, data) in &entries {
        let dest = base_app.join(rel);
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
        }
        fs::write(&dest, data).map_err(|e| format!("cannot write {}: {e}", dest.display()))?;
    }
    let appinfo_path = app_info.join("appinfo.ini");
    fs::write(&appinfo_path, appinfo_ini(cfg, paf))
        .map_err(|e| format!("cannot write {}: {e}", appinfo_path.display()))?;
    let help_path = out.join("help.html");
    fs::write(&help_path, help_html(cfg, paf))
        .map_err(|e| format!("cannot write {}: {e}", help_path.display()))?;
    let dest = app_info.join("appicon.ico");
    fs::write(&dest, &icon_raw).map_err(|e| format!("cannot write {}: {e}", dest.display()))?;
    for (name, data) in &icon_pngs {
        let dest = app_info.join(name);
        fs::write(&dest, data).map_err(|e| format!("cannot write {}: {e}", dest.display()))?;
    }
    if let Some(ini) = installer_ini(paf) {
        let dest = app_info.join("installer.ini");
        fs::write(&dest, ini).map_err(|e| format!("cannot write {}: {e}", dest.display()))?;
    }
    if let Some(text) = &license_text {
        // EULA.txt is the slot the official installer reads the
        // license agreement from (App\AppInfo\EULA.txt).
        let dest = app_info.join("EULA.txt");
        fs::write(&dest, text).map_err(|e| format!("cannot write {}: {e}", dest.display()))?;
    }
    // The root launcher slot: the installer requires an .exe at the
    // tree root. Fill it with a copy of the Start executable unless a
    // different file already sits there (a real launcher, on a
    // --force re-run) — that file satisfies the requirement as-is.
    let root_exe = out.join(format!("{}.exe", paf.appid));
    match fs::read(&root_exe) {
        Ok(existing) if existing != start_bytes => {}
        _ => {
            fs::write(&root_exe, &start_bytes)
                .map_err(|e| format!("cannot write {}: {e}", root_exe.display()))?;
        }
    }
    // Verify: appinfo.ini must read back with the required lines, the
    // payload file count must match what was walked, and the files
    // the installer checks for must be on disk.
    let reread = fs::read_to_string(&appinfo_path)
        .map_err(|e| format!("verify {}: {e}", appinfo_path.display()))?;
    if !reread.contains("[Format]")
        || !reread.contains("Type=PortableApps.comFormat")
        || !reread.contains(&format!("AppID={}", paf.appid))
        || !reread.contains(&format!("Start={}", paf.start))
    {
        return Err(
            "paf-tree verification failed: appinfo.ini did not read back correctly".to_string(),
        );
    }
    let written = walk_payload(&base_app).map_err(|e| format!("verify walk: {e}"))?;
    if written.len() != entries.len() {
        return Err(format!(
            "paf-tree verification failed: {} of {} payload files present",
            written.len(),
            entries.len()
        ));
    }
    for required in [
        app_info.join("appicon.ico"),
        app_info.join("appicon_16.png"),
        app_info.join("appicon_32.png"),
        root_exe.clone(),
        base_app.join(&start_rel),
    ] {
        if !required.is_file() {
            return Err(format!(
                "paf-tree verification failed: {} missing — the PortableApps.com Installer requires it",
                required.display()
            ));
        }
    }
    Ok(PafTreeReport {
        out: out.to_path_buf(),
        appid: paf.appid.clone(),
        name: paf.name.clone(),
        package_version: paf.package_version.clone(),
        payload_files: entries.len(),
        appinfo: appinfo_path,
    })
}

// ------------------------------------------------------------------- CLI

pub fn paf_usage() -> &'static str {
    "CrimsonInstall PAF tree mode\n\
Usage:\n\
  crimsoninstall paf-tree --manifest <installer.toml> --payload <dir> --out <AppNamePortable> [options] [--json]\n\
    Generates a PortableApps.com Format directory tree (App/AppInfo/appinfo.ini,\n\
    App/<BaseAppName>/ payload, Data/, help.html) ready for the official\n\
    PortableApps.com Installer: PortableApps.comInstaller.exe <out>\n\
    builds <out>_<PackageVersion>.paf.exe from the command line.\n\
    The [paf] section of installer.toml carries name, appid, base_app_name,\n\
    category, description, homepage, language, shareable, open_source,\n\
    freeware, commercial_use, package_version, start, close_exe, close_name\n\
    (close_exe = executable the official installer should close before\n\
    installing, package-root-relative; emitted as installer.ini).\n\
    options: --name X --version Y --exe Z --appid A --category C --description D\n\
             --homepage U --language L --package-version X.Y.Z.W\n\
             --invoke-installer <PortableApps.comInstaller.exe>\n\
                 run the official installer on the tree right away and\n\
                 report the .paf.exe it produced\n\
             --installer-timeout-secs N\n\
                 kill the installer after N seconds (default 600;\n\
                 0 = wait forever). The installer blocks indefinitely\n\
                 on an incomplete tree, so keep this bounded in CI.\n\
             --force (write into an existing directory) --json\n\
Exit codes: 0 ok, 2 usage, 3 verification failed, 4 io error\n"
}

/// Entry point for `paf-tree`. `args[0]` is the subcommand. Returns
/// (exit code, text to print).
pub fn run_paf_cli(args: &[String]) -> (u8, String) {
    let Some(cmd) = args.first().map(|s| s.as_str()) else {
        return (EXIT_USAGE, paf_usage().to_string());
    };
    if cmd != "paf-tree" {
        return (EXIT_USAGE, paf_usage().to_string());
    }
    run_paf_tree(&args[1..])
}

/// Default ceiling for `--invoke-installer`: generous for a large
/// payload's compression pass, short enough to fail a CI step in
/// minutes instead of at the job limit when the installer blocks on
/// a prompt or its error finish page.
pub const DEFAULT_INSTALLER_TIMEOUT_SECS: u64 = 600;

/// Run the official PortableApps.com Installer on a generated tree.
/// The installer is invoked with the tree directory as its only
/// argument and decides its own output filename.
///
/// The wait is bounded by `timeout_secs` (0 = wait forever, the old
/// behaviour): a tree the installer finds incomplete makes it prompt
/// or park on its finish page, which on a headless runner otherwise
/// hangs until the CI job is killed hours later. On timeout the
/// installer is killed and the error says where to look.
fn invoke_paf_installer(installer: &Path, out: &Path, timeout_secs: u64) -> Result<(), String> {
    let mut child = std::process::Command::new(installer)
        .arg(out)
        .spawn()
        .map_err(|e| format!("cannot run installer {}: {e}", installer.display()))?;
    let deadline = if timeout_secs > 0 {
        Some(std::time::Instant::now() + std::time::Duration::from_secs(timeout_secs))
    } else {
        None
    };
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                if status.success() {
                    return Ok(());
                }
                return Err(format!(
                    "installer {} failed: {status}",
                    installer.display()
                ));
            }
            Ok(None) => {
                if let Some(deadline) = deadline {
                    if std::time::Instant::now() >= deadline {
                        let _ = child.kill();
                        let _ = child.wait();
                        return Err(format!(
                            "installer {} did not finish within {timeout_secs}s and was killed. The PortableApps.com Installer only blocks like this when the tree is missing something it prompts for — or errors on, then waits at its finish page: check for an .exe at the tree root, help.html, App\\AppInfo\\appicon.ico + appicon_16.png + appicon_32.png, the required appinfo.ini entries ([Details] Name/AppID, [Version] DisplayVersion/PackageVersion), and a [Control] Start target that exists in the tree",
                            installer.display()
                        ));
                    }
                }
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            Err(e) => {
                return Err(format!(
                    "cannot wait on installer {}: {e}",
                    installer.display()
                ))
            }
        }
    }
}

/// True when the manifest's top-level section (before the first
/// `[header]`) sets `license_file` explicitly — the distinction
/// between "the project stated a license" and "the default name was
/// never shipped".
fn manifest_sets_license_file(manifest_text: &str) -> bool {
    for raw in manifest_text.lines() {
        let line = raw.trim();
        if line.starts_with('[') {
            break;
        }
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(eq) = line.find('=') {
            if line[..eq].trim() == "license_file" {
                return true;
            }
        }
    }
    false
}

/// `*.paf.exe` files next to the tree (the PA.c Installer writes its
/// output as a sibling of the app directory). An empty/relative
/// parent resolves to the current directory.
fn find_paf_outputs(out: &Path) -> Vec<PathBuf> {
    let parent = match out.parent() {
        Some(p) if !p.as_os_str().is_empty() => p.to_path_buf(),
        _ => PathBuf::from("."),
    };
    let mut found = Vec::new();
    let Ok(entries) = fs::read_dir(&parent) else {
        return found;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if name.ends_with(".paf.exe") {
            found.push(entry.path());
        }
    }
    found.sort();
    found
}

fn run_paf_tree(args: &[String]) -> (u8, String) {
    let mut manifest: Option<String> = None;
    let mut payload_dir: Option<String> = None;
    let mut out_dir: Option<String> = None;
    let mut json = false;
    let mut force = false;
    let mut invoke_installer: Option<String> = None;
    let mut installer_timeout_secs: u64 = DEFAULT_INSTALLER_TIMEOUT_SECS;
    let mut o_name: Option<String> = None;
    let mut o_version: Option<String> = None;
    let mut o_exe: Option<String> = None;
    let mut o_appid: Option<String> = None;
    let mut o_category: Option<String> = None;
    let mut o_description: Option<String> = None;
    let mut o_homepage: Option<String> = None;
    let mut o_language: Option<String> = None;
    let mut o_package_version: Option<String> = None;
    let mut i = 0;
    while i < args.len() {
        let flag = args[i].as_str();
        let value = |i: &mut usize, f: &str| -> Result<String, (u8, String)> {
            let v = args
                .get(*i + 1)
                .ok_or_else(|| (EXIT_USAGE, format!("{f} needs a value\n{}", paf_usage())))?;
            *i += 1;
            Ok(v.clone())
        };
        match flag {
            "--manifest" => match value(&mut i, flag) {
                Ok(v) => manifest = Some(v),
                Err(e) => return e,
            },
            "--payload" => match value(&mut i, flag) {
                Ok(v) => payload_dir = Some(v),
                Err(e) => return e,
            },
            "--out" => match value(&mut i, flag) {
                Ok(v) => out_dir = Some(v),
                Err(e) => return e,
            },
            "--name" => match value(&mut i, flag) {
                Ok(v) => o_name = Some(v),
                Err(e) => return e,
            },
            "--version" => match value(&mut i, flag) {
                Ok(v) => o_version = Some(v),
                Err(e) => return e,
            },
            "--exe" => match value(&mut i, flag) {
                Ok(v) => o_exe = Some(v),
                Err(e) => return e,
            },
            "--appid" => match value(&mut i, flag) {
                Ok(v) => o_appid = Some(v),
                Err(e) => return e,
            },
            "--category" => match value(&mut i, flag) {
                Ok(v) => o_category = Some(v),
                Err(e) => return e,
            },
            "--description" => match value(&mut i, flag) {
                Ok(v) => o_description = Some(v),
                Err(e) => return e,
            },
            "--homepage" => match value(&mut i, flag) {
                Ok(v) => o_homepage = Some(v),
                Err(e) => return e,
            },
            "--language" => match value(&mut i, flag) {
                Ok(v) => o_language = Some(v),
                Err(e) => return e,
            },
            "--package-version" => match value(&mut i, flag) {
                Ok(v) => o_package_version = Some(v),
                Err(e) => return e,
            },
            "--invoke-installer" => match value(&mut i, flag) {
                Ok(v) => invoke_installer = Some(v),
                Err(e) => return e,
            },
            "--installer-timeout-secs" => match value(&mut i, flag) {
                Ok(v) => match v.parse::<u64>() {
                    Ok(n) => installer_timeout_secs = n,
                    Err(_) => {
                        return (
                            EXIT_USAGE,
                            format!(
                                "--installer-timeout-secs needs a whole number of seconds, got {v:?}\n{}",
                                paf_usage()
                            ),
                        )
                    }
                },
                Err(e) => return e,
            },
            "--force" => force = true,
            "--json" => json = true,
            _ => return (EXIT_USAGE, paf_usage().to_string()),
        }
        i += 1;
    }
    let (Some(manifest), Some(payload_dir), Some(out_dir)) = (manifest, payload_dir, out_dir)
    else {
        return (EXIT_USAGE, paf_usage().to_string());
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
    let mut paf = match parse_paf_section(&manifest_text, &cfg) {
        Ok(p) => p,
        Err(e) => return (EXIT_IO, format!("manifest [paf]: {e}")),
    };
    if let Some(v) = o_appid {
        if let Err(e) = validate_appid(&v) {
            return (EXIT_IO, e);
        }
        paf.appid = v;
    }
    if let Some(v) = o_category {
        paf.category = v;
    }
    if let Some(v) = o_description {
        paf.description = v;
    }
    if let Some(v) = o_homepage {
        paf.homepage = v;
    }
    if let Some(v) = o_language {
        paf.language = v;
    }
    if let Some(v) = o_package_version {
        match package_version_from(&v) {
            Ok(pv) => paf.package_version = pv,
            Err(e) => return (EXIT_IO, format!("--package-version: {e}")),
        }
    }

    // License and icon resolve relative to the manifest, as in pack.
    // The builder does not require a EULA, so a license file that is
    // simply absent (a default `license.txt` the project never
    // shipped) just means no EULA.txt. A manifest that explicitly
    // names a license_file which cannot be read is a hard error
    // instead: silently dropping a stated license is how a package
    // ships without one.
    let license_candidate = manifest_path
        .parent()
        .map(|d| d.join(&cfg.license_file))
        .unwrap_or_else(|| PathBuf::from(&cfg.license_file));
    let license_path = match fs::read_to_string(&license_candidate) {
        Ok(_) => Some(license_candidate),
        Err(e) => {
            if manifest_sets_license_file(&manifest_text) {
                return (
                    EXIT_VERIFY,
                    format!(
                        "cannot read license file {}: {e}",
                        license_candidate.display()
                    ),
                );
            }
            None
        }
    };
    let icon_path = if cfg.icon_file.is_empty() {
        None
    } else {
        Some(
            manifest_path
                .parent()
                .map(|d| d.join(&cfg.icon_file))
                .unwrap_or_else(|| PathBuf::from(&cfg.icon_file)),
        )
    };
    match write_paf_tree(
        Path::new(&out_dir),
        &cfg,
        &paf,
        Path::new(&payload_dir),
        license_path.as_deref(),
        icon_path.as_deref(),
        force,
    ) {
        Ok(report) => {
            // Optional hand-off to the official installer. Only
            // .paf.exe files NEW since the invocation are reported;
            // the installer owns its output naming.
            let mut paf_files: Vec<PathBuf> = Vec::new();
            if let Some(installer) = &invoke_installer {
                let existing = find_paf_outputs(&report.out);
                if let Err(e) =
                    invoke_paf_installer(Path::new(installer), &report.out, installer_timeout_secs)
                {
                    return (
                        EXIT_IO,
                        format!(
                            "{e}\n(the PAF tree at {} is still valid)",
                            report.out.display()
                        ),
                    );
                }
                paf_files = find_paf_outputs(&report.out)
                    .into_iter()
                    .filter(|p| !existing.contains(p))
                    .collect();
                if paf_files.is_empty() {
                    return (
                        EXIT_IO,
                        format!(
                            "installer {installer} exited successfully but produced no new .paf.exe next to {} — the build did not happen (check the installer's log and the tree's App\\AppInfo contents)\n(the PAF tree at {} is still valid)",
                            report.out.display(),
                            report.out.display()
                        ),
                    );
                }
            }
            let invoked = invoke_installer.is_some();
            if json {
                let files: Vec<String> = paf_files
                    .iter()
                    .map(|p| format!("\"{}\"", json_escape(&p.to_string_lossy())))
                    .collect();
                let installer_json = invoke_installer
                    .as_deref()
                    .map(|s| format!("\"{}\"", json_escape(s)))
                    .unwrap_or_else(|| "null".to_string());
                (
                    EXIT_OK,
                    format!(
                        "{{\"ok\":true,\"out\":\"{}\",\"appid\":\"{}\",\"name\":\"{}\",\"package_version\":\"{}\",\"payload_files\":{},\"appinfo\":\"{}\",\"start\":\"{}\",\"invoked\":{},\"installer\":{},\"installer_timeout_secs\":{},\"paf_files\":[{}]}}",
                        json_escape(&report.out.to_string_lossy()),
                        json_escape(&report.appid),
                        json_escape(&report.name),
                        json_escape(&report.package_version),
                        report.payload_files,
                        json_escape(&report.appinfo.to_string_lossy()),
                        json_escape(&paf.start),
                        invoked,
                        installer_json,
                        installer_timeout_secs,
                        files.join(","),
                    ),
                )
            } else {
                let mut s = format!(
                    "PAF tree: {} {} -> {} ({} payload files)",
                    report.name,
                    report.package_version,
                    report.out.display(),
                    report.payload_files,
                );
                if invoked {
                    s.push_str("\nPAF packages:");
                    for p in &paf_files {
                        s.push_str(&format!("\n  {}", p.display()));
                    }
                } else {
                    s.push_str(&format!(
                        "\nNext: PortableApps.comInstaller.exe {}",
                        report.out.display()
                    ));
                }
                (EXIT_OK, s)
            }
        }
        Err(e) => (EXIT_VERIFY, e),
    }
}
