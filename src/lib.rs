//! CrimsonInstall library: pure, host-testable logic.
//! Config parsing, payload archive pack/unpack (v1 store + v2 with
//! optional hand-rolled DEFLATE), scope path resolution, install plans,
//! install-option argument round-trip and `install.json` generation.

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};

pub mod bundle;
pub mod cli;
pub mod config;
pub mod deflate;
pub mod install;
#[cfg(windows)]
pub mod win;

// ---------------------------------------------------------------- config

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Compression {
    Store,
    Deflate,
}

impl Compression {
    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "store" | "none" => Some(Compression::Store),
            "deflate" => Some(Compression::Deflate),
            _ => None,
        }
    }
    pub fn as_str(&self) -> &'static str {
        match self {
            Compression::Store => "store",
            Compression::Deflate => "deflate",
        }
    }
}

/// One `[[extra_shortcut]]` entry: an additional shortcut target beyond
/// the primary `exe_name` (helpers / companion tools). Shortcuts only —
/// the primary exe remains the Launch target.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtraShortcut {
    pub exe: String,
    pub name: String,
    pub desktop: bool,
    pub start_menu: bool,
}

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
    // v0.3.0 additions. Defaults preserve pre-0.3 behaviour.
    /// Header line on the welcome view; default "Built by Sean Shaffer",
    /// empty string hides the header entirely.
    pub built_by: String,
    /// Window title; empty = "<Program> Setup".
    pub window_title: String,
    /// Optional .ico path (template/build mode); empty = assets/icon.ico.
    pub icon_file: String,
    /// Install folder name when it differs from `program_name`.
    pub install_dir_name: String,
    pub default_desktop: bool,
    pub default_start_menu: bool,
    pub default_autostart: bool,
    pub default_tray: bool,
    pub default_minimized: bool,
    /// Minimum Windows build number (0 = no check), e.g. 22000 = Win 11.
    pub min_windows_build: u32,
    pub success_message: String,
    pub failure_message: String,
    pub compression: Compression,
    pub extra_shortcuts: Vec<ExtraShortcut>,
}

impl InstallerConfig {
    pub fn dir_name(&self) -> &str {
        if self.install_dir_name.is_empty() {
            &self.program_name
        } else {
            &self.install_dir_name
        }
    }
    pub fn title(&self) -> String {
        if self.window_title.is_empty() {
            format!("{} Setup", self.program_name)
        } else {
            self.window_title.clone()
        }
    }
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
            built_by: "Built by Sean Shaffer".to_string(),
            window_title: String::new(),
            icon_file: String::new(),
            install_dir_name: String::new(),
            default_desktop: true,
            default_start_menu: true,
            default_autostart: false,
            default_tray: false,
            default_minimized: false,
            min_windows_build: 0,
            success_message: String::new(),
            failure_message: String::new(),
            compression: Compression::Store,
            extra_shortcuts: Vec::new(),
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
        // Unescape the small set the serializer emits.
        let inner = &v[1..v.len() - 1];
        let mut out = String::with_capacity(inner.len());
        let mut chars = inner.chars();
        while let Some(c) = chars.next() {
            if c == '\\' {
                match chars.next() {
                    Some('n') => out.push('\n'),
                    Some('r') => out.push('\r'),
                    Some('t') => out.push('\t'),
                    Some(other) => out.push(other),
                    None => out.push('\\'),
                }
            } else {
                out.push(c);
            }
        }
        out
    } else {
        v.to_string()
    }
}

/// Hand-written parser for the `installer.toml` subset: flat
/// `key = value` lines plus repeated `[[extra_shortcut]]` sections.
/// No external TOML crate, by design.
pub fn parse_config(text: &str) -> Result<InstallerConfig, ConfigError> {
    let mut map: BTreeMap<String, String> = BTreeMap::new();
    let mut extras: Vec<BTreeMap<String, String>> = Vec::new();
    let mut in_extra = false;
    for (lineno, raw_line) in text.lines().enumerate() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line == "[[extra_shortcut]]" {
            extras.push(BTreeMap::new());
            in_extra = true;
            continue;
        }
        if line.starts_with('[') {
            in_extra = false;
            continue;
        }
        let Some(eq) = line.find('=') else {
            return Err(ConfigError(format!(
                "line {}: expected key = value",
                lineno + 1
            )));
        };
        let key = line[..eq].trim().to_string();
        let raw = line[eq + 1..].trim();
        let value = if raw.starts_with('"') {
            strip_value(raw)
        } else {
            strip_value(raw.split('#').next().unwrap_or(""))
        };
        if in_extra {
            if let Some(m) = extras.last_mut() {
                m.insert(key, value);
            }
        } else {
            map.insert(key, value);
        }
    }
    let mut cfg = InstallerConfig::default();
    let get = |k: &str| map.get(k);
    if let Some(v) = get("program_name") {
        cfg.program_name = v.clone();
    }
    if let Some(v) = get("version") {
        cfg.version = v.clone();
    }
    if let Some(v) = get("tagline") {
        cfg.tagline = v.clone();
    }
    if let Some(v) = get("exe_name") {
        cfg.exe_name = v.clone();
    }
    if let Some(v) = get("publisher") {
        cfg.publisher = v.clone();
    }
    if let Some(v) = get("license_file") {
        cfg.license_file = v.clone();
    }
    if let Some(v) = get("default_scope") {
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
    if let Some(v) = get("built_by") {
        cfg.built_by = v.clone();
    }
    if let Some(v) = get("window_title") {
        cfg.window_title = v.clone();
    }
    if let Some(v) = get("icon_file") {
        cfg.icon_file = v.clone();
    }
    if let Some(v) = get("install_dir_name") {
        cfg.install_dir_name = v.clone();
    }
    if let Some(b) = parse_bool("default_desktop")? {
        cfg.default_desktop = b;
    }
    if let Some(b) = parse_bool("default_start_menu")? {
        cfg.default_start_menu = b;
    }
    if let Some(b) = parse_bool("default_autostart")? {
        cfg.default_autostart = b;
    }
    if let Some(b) = parse_bool("default_tray")? {
        cfg.default_tray = b;
    }
    if let Some(b) = parse_bool("default_minimized")? {
        cfg.default_minimized = b;
    }
    if let Some(v) = get("min_windows_build") {
        cfg.min_windows_build = v
            .parse::<u32>()
            .map_err(|_| ConfigError(format!("bad min_windows_build: {v}")))?;
    }
    if let Some(v) = get("success_message") {
        cfg.success_message = v.clone();
    }
    if let Some(v) = get("failure_message") {
        cfg.failure_message = v.clone();
    }
    if let Some(v) = get("compression") {
        cfg.compression =
            Compression::parse(v).ok_or_else(|| ConfigError(format!("bad compression: {v}")))?;
    }
    for m in &extras {
        let exe = m.get("exe").cloned().unwrap_or_default();
        if exe.is_empty() {
            return Err(ConfigError(
                "[[extra_shortcut]] entry is missing exe".to_string(),
            ));
        }
        let name = m
            .get("name")
            .cloned()
            .unwrap_or_else(|| exe.rsplit(['/', '\\']).next().unwrap_or(&exe).to_string());
        let ebool = |k: &str, d: bool| -> Result<bool, ConfigError> {
            match m.get(k) {
                None => Ok(d),
                Some(v) if v == "true" => Ok(true),
                Some(v) if v == "false" => Ok(false),
                Some(v) => Err(ConfigError(format!(
                    "bad boolean for extra_shortcut.{k}: {v}"
                ))),
            }
        };
        cfg.extra_shortcuts.push(ExtraShortcut {
            exe,
            name,
            desktop: ebool("desktop", false)?,
            start_menu: ebool("start_menu", true)?,
        });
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
/// host-testable. Per-user default appends `Programs\<dir_name>`;
/// system default is `<ProgramFiles>\<dir_name>`. `dir_name` is the
/// config's `install_dir_name` (or program name when unset).
pub fn resolve_install_dir(
    scope: Scope,
    dir_name: &str,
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
        Scope::User => local_app_data.join("Programs").join(dir_name),
        Scope::System => program_files.join(dir_name),
    }
}

// ---------------------------------------------------------------- archive

/// Archive v1 (store-only, pre-0.3): u32 count; per file: u16 path-len,
/// path bytes (UTF-8, '/' separators), u64 data-len, data bytes.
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

pub const ARCHIVE_V2_MAGIC: &[u8; 4] = b"CRA2";

/// Archive v2 (0.3+): magic "CRA2", u32 count; per file: u16 path-len,
/// path bytes, u8 flag (0 = stored, 1 = deflated), u64 original-len,
/// u64 stored-len, stored bytes. An entry is deflated only when
/// `compression` asks for it AND the deflated form is smaller.
pub fn pack_archive_v2(entries: &[(String, Vec<u8>)], compression: Compression) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(ARCHIVE_V2_MAGIC);
    out.extend_from_slice(&(entries.len() as u32).to_le_bytes());
    for (path, data) in entries {
        let p = path.as_bytes();
        out.extend_from_slice(&(p.len() as u16).to_le_bytes());
        out.extend_from_slice(p);
        let (flag, stored): (u8, Vec<u8>) = if compression == Compression::Deflate {
            let d = deflate::deflate(data);
            if d.len() < data.len() {
                (1, d)
            } else {
                (0, data.clone())
            }
        } else {
            (0, data.clone())
        };
        out.push(flag);
        out.extend_from_slice(&(data.len() as u64).to_le_bytes());
        out.extend_from_slice(&(stored.len() as u64).to_le_bytes());
        out.extend_from_slice(&stored);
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
    fn u8(&mut self) -> Result<u8, ArchiveError> {
        Ok(self.take(1)?[0])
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

fn check_path(path: &str) -> Result<(), ArchiveError> {
    if path.contains("..") || path.starts_with('/') || path.starts_with('\\') {
        return Err(ArchiveError(format!("unsafe payload path: {path}")));
    }
    Ok(())
}

/// Unpack either archive version; v1 blobs (no magic) still unpack.
pub fn unpack_archive(blob: &[u8]) -> Result<Vec<(String, Vec<u8>)>, ArchiveError> {
    if blob.starts_with(ARCHIVE_V2_MAGIC) {
        return unpack_archive_v2(blob);
    }
    let mut r = Reader { buf: blob, pos: 0 };
    let count = r.u32()?;
    let mut out = Vec::with_capacity(count as usize);
    for _ in 0..count {
        let plen = r.u16()? as usize;
        let pbytes = r.take(plen)?;
        let path = String::from_utf8(pbytes.to_vec())
            .map_err(|_| ArchiveError("path not UTF-8".into()))?;
        check_path(&path)?;
        let dlen = r.u64()? as usize;
        let data = r.take(dlen)?.to_vec();
        out.push((path, data));
    }
    Ok(out)
}

fn unpack_archive_v2(blob: &[u8]) -> Result<Vec<(String, Vec<u8>)>, ArchiveError> {
    let mut r = Reader { buf: blob, pos: 4 };
    let count = r.u32()?;
    let mut out = Vec::with_capacity(count as usize);
    for _ in 0..count {
        let plen = r.u16()? as usize;
        let pbytes = r.take(plen)?;
        let path = String::from_utf8(pbytes.to_vec())
            .map_err(|_| ArchiveError("path not UTF-8".into()))?;
        check_path(&path)?;
        let flag = r.u8()?;
        let orig_len = r.u64()? as usize;
        let stored_len = r.u64()? as usize;
        let stored = r.take(stored_len)?.to_vec();
        let data = match flag {
            0 => {
                if stored.len() != orig_len {
                    return Err(ArchiveError("stored entry length mismatch".into()));
                }
                stored
            }
            1 => {
                let d = deflate::inflate(&stored)
                    .map_err(|e| ArchiveError(format!("inflate {path}: {e}")))?;
                if d.len() != orig_len {
                    return Err(ArchiveError("inflated entry length mismatch".into()));
                }
                d
            }
            _ => return Err(ArchiveError(format!("bad entry flag {flag}"))),
        };
        out.push((path, data));
    }
    Ok(out)
}

// ---------------------------------------------------------------- json

pub(crate) fn json_escape(s: &str) -> String {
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

fn json_bool(b: bool) -> &'static str {
    if b {
        "true"
    } else {
        "false"
    }
}

/// The `install.json` written into the target directory. The installed
/// app reads the tray / minimized / autostart choices here at startup;
/// the uninstaller reads the file list and shortcut names here.
pub fn install_json(
    cfg: &InstallerConfig,
    opts: &install::InstallOptions,
    dir: &Path,
    files: &[String],
) -> String {
    let files_json: Vec<String> = files
        .iter()
        .map(|f| format!("\"{}\"", json_escape(f)))
        .collect();
    let extras_json: Vec<String> = cfg
        .extra_shortcuts
        .iter()
        .map(|e| {
            format!(
                "{{\"exe\": \"{}\", \"name\": \"{}\", \"desktop\": {}, \"start_menu\": {}}}",
                json_escape(&e.exe),
                json_escape(&e.name),
                json_bool(e.desktop),
                json_bool(e.start_menu)
            )
        })
        .collect();
    format!(
        "{{\n  \"program_name\": \"{}\",\n  \"version\": \"{}\",\n  \"publisher\": \"{}\",\n  \"exe_name\": \"{}\",\n  \"scope\": \"{}\",\n  \"install_dir\": \"{}\",\n  \"desktop_shortcut\": {},\n  \"start_menu_shortcut\": {},\n  \"autostart\": {},\n  \"run_in_tray\": {},\n  \"start_minimized_to_tray\": {},\n  \"files\": [{}],\n  \"extra_shortcuts\": [{}]\n}}\n",
        json_escape(&cfg.program_name),
        json_escape(&cfg.version),
        json_escape(&cfg.publisher),
        json_escape(&cfg.exe_name),
        opts.scope.as_str(),
        json_escape(&dir.to_string_lossy()),
        json_bool(opts.desktop_shortcut),
        json_bool(opts.start_menu_shortcut),
        json_bool(opts.autostart),
        json_bool(opts.run_in_tray),
        json_bool(opts.start_minimized),
        files_json.join(", "),
        extras_json.join(", "),
    )
}

// ------------------------------------------------------- install plans

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShortcutLocation {
    Desktop,
    StartMenu,
}

/// A shortcut as data — the platform layer turns these into `.lnk`
/// files on Windows; tests assert the plan without Windows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShortcutSpec {
    /// Display name (the `.lnk` file is `<name>.lnk`).
    pub name: String,
    /// Target path relative to the install dir (an exe name).
    pub target_rel: String,
    pub location: ShortcutLocation,
    pub description: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RegValue {
    Sz(String),
    Dword(u32),
}

/// A registry write as data (root is "HKCU" or "HKLM").
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegistryWrite {
    pub root: &'static str,
    pub key: String,
    pub name: String,
    pub value: RegValue,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanFile {
    pub rel: String,
    pub size: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstallPlan {
    pub install_dir: PathBuf,
    pub files: Vec<PlanFile>,
    pub total_bytes: u64,
    pub shortcuts: Vec<ShortcutSpec>,
    pub registry: Vec<RegistryWrite>,
    /// (value name, command) for HKCU\...\Run, when autostart is on.
    pub run_entry: Option<(String, String)>,
    pub uninstall_key: String,
    pub registry_root: &'static str,
}

pub fn uninstall_key_path(program_name: &str) -> String {
    format!("Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\{program_name}")
}

/// Build the full install plan from config + options + payload blob.
/// Pure: no filesystem or platform calls.
pub fn build_install_plan(
    cfg: &InstallerConfig,
    opts: &install::InstallOptions,
    payload_blob: &[u8],
    local_app_data: &Path,
    program_files: &Path,
) -> Result<InstallPlan, ArchiveError> {
    let dir = resolve_install_dir(
        opts.scope,
        cfg.dir_name(),
        local_app_data,
        program_files,
        opts.custom_dir.as_deref(),
    );
    let entries = unpack_archive(payload_blob)?;
    let mut files = Vec::new();
    let mut total: u64 = 0;
    for (rel, data) in &entries {
        if rel.starts_with(".crimson/") {
            continue;
        }
        files.push(PlanFile {
            rel: rel.clone(),
            size: data.len() as u64,
        });
        total += data.len() as u64;
    }
    let mut shortcuts = Vec::new();
    if opts.desktop_shortcut {
        shortcuts.push(ShortcutSpec {
            name: cfg.program_name.clone(),
            target_rel: cfg.exe_name.clone(),
            location: ShortcutLocation::Desktop,
            description: cfg.tagline.clone(),
        });
    }
    if opts.start_menu_shortcut {
        shortcuts.push(ShortcutSpec {
            name: cfg.program_name.clone(),
            target_rel: cfg.exe_name.clone(),
            location: ShortcutLocation::StartMenu,
            description: cfg.tagline.clone(),
        });
        shortcuts.push(ShortcutSpec {
            name: format!("Uninstall {}", cfg.program_name),
            target_rel: "Uninstall.exe".to_string(),
            location: ShortcutLocation::StartMenu,
            description: "Uninstall".to_string(),
        });
    }
    for e in &cfg.extra_shortcuts {
        if e.desktop {
            shortcuts.push(ShortcutSpec {
                name: e.name.clone(),
                target_rel: e.exe.clone(),
                location: ShortcutLocation::Desktop,
                description: String::new(),
            });
        }
        if e.start_menu {
            shortcuts.push(ShortcutSpec {
                name: e.name.clone(),
                target_rel: e.exe.clone(),
                location: ShortcutLocation::StartMenu,
                description: String::new(),
            });
        }
    }
    let root: &'static str = if opts.scope == Scope::System {
        "HKLM"
    } else {
        "HKCU"
    };
    let key = uninstall_key_path(&cfg.program_name);
    let dir_s = dir.to_string_lossy().to_string();
    let sz = |name: &str, value: String| RegistryWrite {
        root,
        key: key.clone(),
        name: name.to_string(),
        value: RegValue::Sz(value),
    };
    let registry = vec![
        sz("DisplayName", cfg.program_name.clone()),
        sz("DisplayVersion", cfg.version.clone()),
        sz("Publisher", cfg.publisher.clone()),
        sz("InstallLocation", dir_s.clone()),
        sz(
            "DisplayIcon",
            dir.join(&cfg.exe_name).to_string_lossy().to_string(),
        ),
        sz(
            "UninstallString",
            format!(
                "\"{}\" --uninstall",
                dir.join("Uninstall.exe").to_string_lossy()
            ),
        ),
        RegistryWrite {
            root,
            key: key.clone(),
            name: "NoModify".to_string(),
            value: RegValue::Dword(1),
        },
        RegistryWrite {
            root,
            key,
            name: "NoRepair".to_string(),
            value: RegValue::Dword(1),
        },
    ];
    let run_entry = if opts.autostart {
        let exe = dir.join(&cfg.exe_name).to_string_lossy().to_string();
        let cmd = if opts.start_minimized {
            format!("\"{exe}\" --minimized")
        } else {
            format!("\"{exe}\"")
        };
        Some((cfg.program_name.clone(), cmd))
    } else {
        None
    };
    Ok(InstallPlan {
        uninstall_key: uninstall_key_path(&cfg.program_name),
        registry_root: root,
        install_dir: dir,
        files,
        total_bytes: total,
        shortcuts,
        registry,
        run_entry,
    })
}

pub fn install_plan_json(plan: &InstallPlan) -> String {
    let files: Vec<String> = plan
        .files
        .iter()
        .map(|f| {
            format!(
                "{{\"path\":\"{}\",\"size\":{}}}",
                json_escape(&f.rel),
                f.size
            )
        })
        .collect();
    let shortcuts: Vec<String> = plan
        .shortcuts
        .iter()
        .map(|s| {
            format!(
                "{{\"name\":\"{}\",\"target\":\"{}\",\"location\":\"{}\"}}",
                json_escape(&s.name),
                json_escape(&s.target_rel),
                match s.location {
                    ShortcutLocation::Desktop => "desktop",
                    ShortcutLocation::StartMenu => "start_menu",
                }
            )
        })
        .collect();
    let registry: Vec<String> = plan
        .registry
        .iter()
        .map(|r| {
            let v = match &r.value {
                RegValue::Sz(s) => format!("\"{}\"", json_escape(s)),
                RegValue::Dword(d) => d.to_string(),
            };
            format!(
                "{{\"root\":\"{}\",\"key\":\"{}\",\"name\":\"{}\",\"value\":{}}}",
                r.root,
                json_escape(&r.key),
                json_escape(&r.name),
                v
            )
        })
        .collect();
    let run = match &plan.run_entry {
        Some((n, c)) => format!(
            "{{\"key\":\"Software\\\\Microsoft\\\\Windows\\\\CurrentVersion\\\\Run\",\"name\":\"{}\",\"value\":\"{}\"}}",
            json_escape(n),
            json_escape(c)
        ),
        None => "null".to_string(),
    };
    format!(
        "{{\"install_dir\":\"{}\",\"total_bytes\":{},\"files\":[{}],\"shortcuts\":[{}],\"registry\":[{}],\"run_entry\":{}}}",
        json_escape(&plan.install_dir.to_string_lossy()),
        plan.total_bytes,
        files.join(","),
        shortcuts.join(","),
        registry.join(","),
        run
    )
}

// ------------------------------------------------------- target checks

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TargetState {
    /// Does not exist, or exists but is empty.
    Fresh,
    /// Contains an install.json we wrote — upgrade in place.
    Ours,
    /// Exists, non-empty, not ours — needs an explicit overwrite decision.
    Foreign,
}

pub fn classify_target(dir: &Path) -> TargetState {
    if !dir.exists() {
        return TargetState::Fresh;
    }
    if dir.join("install.json").exists() {
        return TargetState::Ours;
    }
    match std::fs::read_dir(dir) {
        Ok(mut it) => {
            if it.next().is_none() {
                TargetState::Fresh
            } else {
                TargetState::Foreign
            }
        }
        Err(_) => TargetState::Foreign,
    }
}

/// Required free space: payload bytes with 10% headroom.
pub fn required_space(total_payload_bytes: u64) -> u64 {
    total_payload_bytes.saturating_mul(11).div_ceil(10)
}

/// Pure disk-space verdict (the platform layer supplies the free value).
pub fn space_ok(total_payload_bytes: u64, free_bytes: u64) -> bool {
    free_bytes >= required_space(total_payload_bytes)
}

// ------------------------------------------------------- uninstall plan

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstalledRecord {
    pub program_name: String,
    pub exe_name: String,
    pub install_dir: String,
    pub files: Vec<String>,
    pub shortcut_names: Vec<String>,
    pub autostart: bool,
}

fn json_string_field(text: &str, key: &str) -> Option<String> {
    let needle = format!("\"{key}\"");
    let at = text.find(&needle)?;
    let rest = &text[at + needle.len()..];
    let colon = rest.find(':')?;
    let rest = rest[colon + 1..].trim_start();
    if !rest.starts_with('"') {
        return None;
    }
    let mut out = String::new();
    let mut chars = rest[1..].chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => return Some(out),
            '\\' => match chars.next() {
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some('r') => out.push('\r'),
                Some(other) => out.push(other),
                None => return None,
            },
            c => out.push(c),
        }
    }
    None
}

fn json_string_array(text: &str, key: &str) -> Vec<String> {
    let needle = format!("\"{key}\"");
    let Some(at) = text.find(&needle) else {
        return Vec::new();
    };
    let rest = &text[at + needle.len()..];
    let Some(open) = rest.find('[') else {
        return Vec::new();
    };
    let rest = &rest[open + 1..];
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut in_str = false;
    let mut esc = false;
    for c in rest.chars() {
        if in_str {
            if esc {
                cur.push(c);
                esc = false;
            } else if c == '\\' {
                esc = true;
            } else if c == '"' {
                out.push(std::mem::take(&mut cur));
                in_str = false;
            } else {
                cur.push(c);
            }
        } else if c == '"' {
            in_str = true;
        } else if c == ']' {
            break;
        }
    }
    out
}

fn json_bool_field(text: &str, key: &str) -> bool {
    let needle = format!("\"{key}\"");
    let Some(at) = text.find(&needle) else {
        return false;
    };
    let rest = &text[at + needle.len()..];
    rest.trim_start_matches([':', ' ', '\t', '\n', '\r'])
        .starts_with("true")
}

/// Parse the install.json we wrote (hand parser; only our own fields).
pub fn parse_install_json(text: &str) -> Option<InstalledRecord> {
    let program_name = json_string_field(text, "program_name")?;
    let files = json_string_array(text, "files");
    let mut shortcut_names = vec![program_name.clone(), format!("Uninstall {program_name}")];
    // Extra shortcut names live in extra_shortcuts objects' "name" fields;
    // collect them with a scan of that array's region.
    if let Some(at) = text.find("\"extra_shortcuts\"") {
        let region = &text[at..];
        let mut rest = region;
        while let Some(p) = rest.find("\"name\"") {
            rest = &rest[p + 6..];
            // Extract the quoted value right after this "name":
            if let Some(q1) = rest.find('"') {
                let after = &rest[q1 + 1..];
                if let Some(q2) = after.find('"') {
                    let name = after[..q2].to_string();
                    if !name.is_empty() && !shortcut_names.contains(&name) {
                        shortcut_names.push(name);
                    }
                }
            }
        }
    }
    Some(InstalledRecord {
        program_name,
        exe_name: json_string_field(text, "exe_name").unwrap_or_default(),
        install_dir: json_string_field(text, "install_dir").unwrap_or_default(),
        files,
        shortcut_names,
        autostart: json_bool_field(text, "autostart"),
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UninstallPlan {
    pub install_dir: PathBuf,
    pub program_name: String,
    /// Relative payload files recorded in install.json.
    pub files: Vec<String>,
    /// `.lnk` names to remove (Desktop + Start Menu folder).
    pub shortcut_names: Vec<String>,
    pub registry_key: String,
    pub registry_root: &'static str,
    pub run_entry: Option<String>,
    pub has_record: bool,
}

/// Build the uninstall plan: what WILL be removed, from install.json
/// when present (exact), else from config (best effort).
pub fn build_uninstall_plan(
    cfg: &InstallerConfig,
    scope: Scope,
    local_app_data: &Path,
    program_files: &Path,
    custom_dir: Option<&Path>,
) -> UninstallPlan {
    let dir = resolve_install_dir(
        scope,
        cfg.dir_name(),
        local_app_data,
        program_files,
        custom_dir,
    );
    let root: &'static str = if scope == Scope::System {
        "HKLM"
    } else {
        "HKCU"
    };
    let record = std::fs::read_to_string(dir.join("install.json"))
        .ok()
        .and_then(|t| parse_install_json(&t));
    match record {
        Some(rec) => UninstallPlan {
            install_dir: dir,
            program_name: rec.program_name.clone(),
            files: rec.files,
            shortcut_names: rec.shortcut_names,
            registry_key: uninstall_key_path(&rec.program_name),
            registry_root: root,
            run_entry: if rec.autostart {
                Some(rec.program_name.clone())
            } else {
                None
            },
            has_record: true,
        },
        None => UninstallPlan {
            install_dir: dir,
            program_name: cfg.program_name.clone(),
            files: Vec::new(),
            shortcut_names: vec![
                cfg.program_name.clone(),
                format!("Uninstall {}", cfg.program_name),
            ],
            registry_key: uninstall_key_path(&cfg.program_name),
            registry_root: root,
            run_entry: None,
            has_record: false,
        },
    }
}

/// Human-readable uninstall summary: what WILL and will NOT be removed.
pub fn uninstall_plan_text(plan: &UninstallPlan) -> String {
    let mut s = String::new();
    s.push_str(&format!(
        "Remove {}?\n\nWill be removed:\n",
        plan.program_name
    ));
    if plan.has_record {
        s.push_str(&format!(
            "  - Install folder {} ({} recorded files, plus install.json and Uninstall.exe)\n",
            plan.install_dir.display(),
            plan.files.len()
        ));
    } else {
        s.push_str(&format!(
            "  - Install folder {} (no install.json found; the whole folder goes)\n",
            plan.install_dir.display()
        ));
    }
    for n in &plan.shortcut_names {
        s.push_str(&format!("  - Shortcut \"{n}\"\n"));
    }
    s.push_str(&format!(
        "  - Apps & Features entry ({} \\ {})\n",
        plan.registry_root, plan.registry_key
    ));
    if let Some(name) = &plan.run_entry {
        s.push_str(&format!("  - Auto-start entry \"{name}\"\n"));
    }
    s.push_str(
        "\nWill NOT be removed:\n  - Anything outside the install folder\n  - Your documents, settings, or data stored elsewhere\n",
    );
    s
}

pub fn uninstall_plan_json(plan: &UninstallPlan) -> String {
    let files: Vec<String> = plan
        .files
        .iter()
        .map(|f| format!("\"{}\"", json_escape(f)))
        .collect();
    let shortcuts: Vec<String> = plan
        .shortcut_names
        .iter()
        .map(|f| format!("\"{}\"", json_escape(f)))
        .collect();
    format!(
        "{{\"program_name\":\"{}\",\"install_dir\":\"{}\",\"file_count\":{},\"files\":[{}],\"shortcuts\":[{}],\"registry_key\":\"{} \\\\{}\",\"run_entry\":{},\"has_record\":{}}}",
        json_escape(&plan.program_name),
        json_escape(&plan.install_dir.to_string_lossy()),
        plan.files.len(),
        files.join(","),
        shortcuts.join(","),
        plan.registry_root,
        json_escape(&plan.registry_key),
        match &plan.run_entry {
            Some(n) => format!("\"{}\"", json_escape(n)),
            None => "null".to_string(),
        },
        json_bool(plan.has_record)
    )
}
