//! CrimsonInstall library: pure, host-testable logic.
//! Config parsing, payload archive pack/unpack, scope path resolution,
//! install-option argument round-trip and `install.json` generation.

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};

pub mod cli;
pub mod config;
pub mod install;
#[cfg(windows)]
pub mod win;

// ---------------------------------------------------------------- config

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstallerConfig {
    pub program_name: String,
    pub version: String,
    pub tagline: String,
    pub exe_name: String,
    pub publisher: String,
    pub license_file: String,
    pub default_scope: Scope,
    pub show_autostart: bool,
    pub show_tray: bool,
    pub show_minimized: bool,
}

impl Default for InstallerConfig {
    fn default() -> Self {
        Self {
            program_name: "SampleApp".to_string(),
            version: "1.0.0".to_string(),
            tagline: String::new(),
            exe_name: "SampleApp.bat".to_string(),
            publisher: "Sean Shaffer".to_string(),
            license_file: "license.txt".to_string(),
            default_scope: Scope::User,
            show_autostart: false,
            show_tray: false,
            show_minimized: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigError(pub String);
impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "installer config error: {}", self.0)
    }
}
impl std::error::Error for ConfigError {}

fn strip_value(raw: &str) -> String {
    let v = raw.trim();
    if v.len() >= 2 && v.starts_with('"') && v.ends_with('"') {
        v[1..v.len() - 1].to_string()
    } else {
        v.to_string()
    }
}

/// Hand-written parser for the flat `key = value` subset of TOML used by
/// `installer.toml`. No external TOML crate, by design.
pub fn parse_config(text: &str) -> Result<InstallerConfig, ConfigError> {
    let mut map: BTreeMap<String, String> = BTreeMap::new();
    for (lineno, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with('[') {
            continue;
        }
        let Some(eq) = line.find('=') else {
            return Err(ConfigError(format!(
                "line {}: expected key = value",
                lineno + 1
            )));
        };
        let key = line[..eq].trim().to_string();
        // Strip a trailing comment only when the value is unquoted.
        let raw = line[eq + 1..].trim();
        let value = if raw.starts_with('"') {
            strip_value(raw)
        } else {
            strip_value(raw.split('#').next().unwrap_or(""))
        };
        map.insert(key, value);
    }
    let mut cfg = InstallerConfig::default();
    if let Some(v) = map.get("program_name") {
        cfg.program_name = v.clone();
    }
    if let Some(v) = map.get("version") {
        cfg.version = v.clone();
    }
    if let Some(v) = map.get("tagline") {
        cfg.tagline = v.clone();
    }
    if let Some(v) = map.get("exe_name") {
        cfg.exe_name = v.clone();
    }
    if let Some(v) = map.get("publisher") {
        cfg.publisher = v.clone();
    }
    if let Some(v) = map.get("license_file") {
        cfg.license_file = v.clone();
    }
    if let Some(v) = map.get("default_scope") {
        cfg.default_scope =
            Scope::parse(v).ok_or_else(|| ConfigError(format!("bad default_scope: {v}")))?;
    }
    let parse_bool = |k: &str| -> Result<Option<bool>, ConfigError> {
        match map.get(k) {
            None => Ok(None),
            Some(v) if v == "true" => Ok(Some(true)),
            Some(v) if v == "false" => Ok(Some(false)),
            Some(v) => Err(ConfigError(format!("bad boolean for {k}: {v}"))),
        }
    };
    if let Some(b) = parse_bool("show_autostart")? {
        cfg.show_autostart = b;
    }
    if let Some(b) = parse_bool("show_tray")? {
        cfg.show_tray = b;
    }
    if let Some(b) = parse_bool("show_minimized")? {
        cfg.show_minimized = b;
    }
    if cfg.program_name.is_empty() {
        return Err(ConfigError("program_name must not be empty".to_string()));
    }
    if cfg.exe_name.is_empty() {
        return Err(ConfigError("exe_name must not be empty".to_string()));
    }
    Ok(cfg)
}

// ---------------------------------------------------------------- scope

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    User,
    System,
}

impl Scope {
    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "user" | "per-user" | "peruser" => Some(Scope::User),
            "system" | "system-wide" | "machine" | "all-users" => Some(Scope::System),
            _ => None,
        }
    }
    pub fn as_str(&self) -> &'static str {
        match self {
            Scope::User => "user",
            Scope::System => "system",
        }
    }
    pub fn needs_elevation(&self) -> bool {
        matches!(self, Scope::System)
    }
}

/// Resolve the install directory. Pure: bases are passed in so it is
/// host-testable. Per-user default appends `Programs\<Prog>` (the modern
/// per-user convention); system default is `<ProgramFiles>\<Prog>`.
pub fn resolve_install_dir(
    scope: Scope,
    program_name: &str,
    local_app_data: &Path,
    program_files: &Path,
    custom: Option<&Path>,
) -> PathBuf {
    if let Some(c) = custom {
        if !c.as_os_str().is_empty() {
            return c.to_path_buf();
        }
    }
    match scope {
        Scope::User => local_app_data.join("Programs").join(program_name),
        Scope::System => program_files.join(program_name),
    }
}

// ---------------------------------------------------------------- archive

/// Length-prefixed payload archive.
/// Layout: u32 count; per file: u16 path-len, path bytes (UTF-8, '/'
/// separators), u64 data-len, data bytes. No external archive crate.
pub fn pack_archive(entries: &[(String, Vec<u8>)]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&(entries.len() as u32).to_le_bytes());
    for (path, data) in entries {
        let p = path.as_bytes();
        out.extend_from_slice(&(p.len() as u16).to_le_bytes());
        out.extend_from_slice(p);
        out.extend_from_slice(&(data.len() as u64).to_le_bytes());
        out.extend_from_slice(data);
    }
    out
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArchiveError(pub String);
impl fmt::Display for ArchiveError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "payload archive error: {}", self.0)
    }
}
impl std::error::Error for ArchiveError {}

struct Reader<'a> {
    buf: &'a [u8],
    pos: usize,
}
impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], ArchiveError> {
        let end = self
            .pos
            .checked_add(n)
            .ok_or_else(|| ArchiveError("overflow".into()))?;
        if end > self.buf.len() {
            return Err(ArchiveError("truncated archive".into()));
        }
        let s = &self.buf[self.pos..end];
        self.pos = end;
        Ok(s)
    }
    fn u32(&mut self) -> Result<u32, ArchiveError> {
        Ok(u32::from_le_bytes(
            self.take(4)?
                .try_into()
                .map_err(|_| ArchiveError("bad u32".into()))?,
        ))
    }
    fn u16(&mut self) -> Result<u16, ArchiveError> {
        Ok(u16::from_le_bytes(
            self.take(2)?
                .try_into()
                .map_err(|_| ArchiveError("bad u16".into()))?,
        ))
    }
    fn u64(&mut self) -> Result<u64, ArchiveError> {
        Ok(u64::from_le_bytes(
            self.take(8)?
                .try_into()
                .map_err(|_| ArchiveError("bad u64".into()))?,
        ))
    }
}

pub fn unpack_archive(blob: &[u8]) -> Result<Vec<(String, Vec<u8>)>, ArchiveError> {
    let mut r = Reader { buf: blob, pos: 0 };
    let count = r.u32()?;
    let mut out = Vec::with_capacity(count as usize);
    for _ in 0..count {
        let plen = r.u16()? as usize;
        let pbytes = r.take(plen)?;
        let path = String::from_utf8(pbytes.to_vec())
            .map_err(|_| ArchiveError("path not UTF-8".into()))?;
        if path.contains("..") || path.starts_with('/') || path.starts_with('\\') {
            return Err(ArchiveError(format!("unsafe payload path: {path}")));
        }
        let dlen = r.u64()? as usize;
        let data = r.take(dlen)?.to_vec();
        out.push((path, data));
    }
    Ok(out)
}

// ---------------------------------------------------------------- json

fn json_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

/// The `install.json` written into the target directory. The installed app
/// (and the uninstaller) read the tray / minimized / autostart choices here.
pub fn install_json(cfg: &InstallerConfig, opts: &install::InstallOptions, dir: &Path) -> String {
    format!(
        "{{\n  \"program_name\": \"{}\",\n  \"version\": \"{}\",\n  \"publisher\": \"{}\",\n  \"exe_name\": \"{}\",\n  \"scope\": \"{}\",\n  \"install_dir\": \"{}\",\n  \"desktop_shortcut\": {},\n  \"start_menu_shortcut\": {},\n  \"autostart\": {},\n  \"run_in_tray\": {},\n  \"start_minimized_to_tray\": {}\n}}\n",
        json_escape(&cfg.program_name),
        json_escape(&cfg.version),
        json_escape(&cfg.publisher),
        json_escape(&cfg.exe_name),
        opts.scope.as_str(),
        json_escape(&dir.to_string_lossy()),
        opts.desktop_shortcut,
        opts.start_menu_shortcut,
        opts.autostart,
        opts.run_in_tray,
        opts.start_minimized,
    )
}
