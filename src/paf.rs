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

/// Write the PortableApps.com Format tree for a project:
///
/// ```text
/// <out>/
///   App/AppInfo/appinfo.ini
///   App/AppInfo/appicon.ico        (when the manifest sets icon_file)
///   App/AppInfo/appicon_<w>.png    (PNG frames of that icon)
///   App/AppInfo/installer.ini      (when [paf] close_exe is set)
///   App/AppInfo/License.txt        (when the manifest's license file exists)
///   App/<base_app_name>/...        (the payload)
///   Data/                          (empty; the app's settings dir)
///   help.html
/// ```
///
/// Refuses to write into an existing directory unless `force` is set;
/// with `force` it creates/overwrites its own files and leaves anything
/// else in place. The icon is validated with the same `.ico` parser
/// `pack` uses before it is copied.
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
    let app_info = out.join("App").join("AppInfo");
    let base_app = out.join("App").join(&paf.base_app_name);
    for dir in [&app_info, &base_app, &out.join("Data")] {
        fs::create_dir_all(dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    }
    let entries = walk_payload(payload_dir).map_err(|e| format!("payload walk: {e}"))?;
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
    if let Some(icon) = icon_path {
        let raw =
            fs::read(icon).map_err(|e| format!("cannot read icon {}: {e}", icon.display()))?;
        let images =
            crate::peres::parse_ico(&raw).map_err(|e| format!("icon {}: {e}", icon.display()))?;
        let dest = app_info.join("appicon.ico");
        fs::write(&dest, &raw).map_err(|e| format!("cannot write {}: {e}", dest.display()))?;
        for (name, data) in png_frames_from_ico(&images) {
            let dest = app_info.join(&name);
            fs::write(&dest, data).map_err(|e| format!("cannot write {}: {e}", dest.display()))?;
        }
    }
    if let Some(ini) = installer_ini(paf) {
        let dest = app_info.join("installer.ini");
        fs::write(&dest, ini).map_err(|e| format!("cannot write {}: {e}", dest.display()))?;
    }
    if let Some(license) = license_path {
        if let Ok(text) = fs::read_to_string(license) {
            let dest = app_info.join("License.txt");
            fs::write(&dest, text).map_err(|e| format!("cannot write {}: {e}", dest.display()))?;
        }
    }
    // Verify: appinfo.ini must read back with the required lines, and
    // the payload file count must match what was walked.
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

/// Run the official PortableApps.com Installer on a generated tree.
/// The installer is invoked with the tree directory as its only
/// argument and decides its own output filename.
fn invoke_paf_installer(installer: &Path, out: &Path) -> Result<(), String> {
    let status = std::process::Command::new(installer)
        .arg(out)
        .status()
        .map_err(|e| format!("cannot run installer {}: {e}", installer.display()))?;
    if !status.success() {
        return Err(format!(
            "installer {} failed: {status}",
            installer.display()
        ));
    }
    Ok(())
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
    let license_path = manifest_path
        .parent()
        .map(|d| d.join(&cfg.license_file))
        .unwrap_or_else(|| PathBuf::from(&cfg.license_file));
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
        Some(&license_path),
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
                if let Err(e) = invoke_paf_installer(Path::new(installer), &report.out) {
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
                        "{{\"ok\":true,\"out\":\"{}\",\"appid\":\"{}\",\"name\":\"{}\",\"package_version\":\"{}\",\"payload_files\":{},\"appinfo\":\"{}\",\"start\":\"{}\",\"invoked\":{},\"installer\":{},\"paf_files\":[{}]}}",
                        json_escape(&report.out.to_string_lossy()),
                        json_escape(&report.appid),
                        json_escape(&report.name),
                        json_escape(&report.package_version),
                        report.payload_files,
                        json_escape(&report.appinfo.to_string_lossy()),
                        json_escape(&paf.start),
                        invoked,
                        installer_json,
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
                    if paf_files.is_empty() {
                        s.push_str("\nInstaller ran; no new .paf.exe found next to the tree");
                    } else {
                        s.push_str("\nPAF packages:");
                        for p in &paf_files {
                            s.push_str(&format!("\n  {}", p.display()));
                        }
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
