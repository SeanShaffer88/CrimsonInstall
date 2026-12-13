use crate::{parse_install_json, resolve_install_dir, InstallerConfig, RegistryStore, Scope};
use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
};

#[derive(Debug, Clone)]
pub struct ExistingInstall {
    pub scope: Scope,
    pub path: PathBuf,
    pub version: Option<String>,
    identity: PathBuf,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Selection {
    Fresh,
    Update,
    /// Setup does not migrate between scopes or install a second copy.
    UseExisting,
    /// A legacy duplicate exists; the user must remove one copy first.
    Multiple,
    /// An older installer's copy is registered and must be removed first.
    Legacy,
}

impl Selection {
    pub fn refusal(self) -> Option<&'static str> {
        match self {
            Self::UseExisting => Some(
                "This app is already installed. Update that copy, or uninstall it before choosing a different folder or scope.",
            ),
            Self::Multiple => Some("More than one copy is installed. Uninstall one before running Setup again."),
            Self::Legacy => Some(
                "An older version of this app is installed. Uninstall it from Windows Settings, then run Setup again.",
            ),
            _ => None,
        }
    }
}

/// Check the configured default folders and any custom locations registered
/// for this Windows account and the whole machine. A manually selected
/// location is checked too. Registry/display name matches alone are not proof.
pub fn detect(
    cfg: &InstallerConfig,
    local: &Path,
    program_files: &Path,
    registry: Option<&dyn RegistryStore>,
    selected: Option<&Path>,
) -> Vec<ExistingInstall> {
    let mut candidates = Vec::new();
    let key = format!(
        r"Software\Microsoft\Windows\CurrentVersion\Uninstall\{}",
        cfg.program_name
    );
    for (scope, hive) in [(Scope::User, "HKCU"), (Scope::System, "HKLM")] {
        candidates.push(resolve_install_dir(
            scope,
            cfg.dir_name(),
            local,
            program_files,
            None,
        ));
        if let Some(path) = registry.and_then(|r| r.get_sz(hive, &key, "InstallLocation")) {
            candidates.push(PathBuf::from(path));
        }
    }
    if let Some(path) = selected {
        candidates.push(path.to_path_buf());
    }
    let mut installs: Vec<ExistingInstall> = Vec::new();
    for path in candidates {
        if let Some(install) = owned_install(cfg, &path) {
            if !installs
                .iter()
                .any(|known| known.identity == install.identity)
            {
                installs.push(install);
            }
        }
    }
    installs
}

pub fn selection(installs: &[ExistingInstall], scope: Scope, selected: &Path) -> Selection {
    match installs {
        [] => Selection::Fresh,
        [found]
            if found.scope == scope
                && path_identity(selected).as_ref() == Some(&found.identity) =>
        {
            Selection::Update
        }
        [_] => Selection::UseExisting,
        _ => Selection::Multiple,
    }
}

/// True while a key named by `legacy_uninstall_keys` is registered, for
/// this account or the whole machine (64-bit or 32-bit view).
fn legacy_registered(cfg: &InstallerConfig, registry: Option<&dyn RegistryStore>) -> bool {
    const NATIVE: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall";
    const WOW: &str = r"Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall";
    let Some(registry) = registry else {
        return false;
    };
    cfg.legacy_uninstall_keys
        .split(';')
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .any(|name| {
            [("HKCU", NATIVE), ("HKLM", NATIVE), ("HKLM", WOW)]
                .iter()
                .any(|(hive, root)| {
                    let key = format!(r"{root}\{name}");
                    registry.get_sz(hive, &key, "UninstallString").is_some()
                })
        })
}

/// [`selection`], plus the older-installer guard. A copy Setup already owns
/// keeps updating even when a stale older entry remains beside it.
pub fn check(
    cfg: &InstallerConfig,
    installs: &[ExistingInstall],
    registry: Option<&dyn RegistryStore>,
    scope: Scope,
    selected: &Path,
) -> Selection {
    match selection(installs, scope, selected) {
        Selection::Fresh if legacy_registered(cfg, registry) => Selection::Legacy,
        other => other,
    }
}

fn path_identity(path: &Path) -> Option<PathBuf> {
    // A relative or empty entry must not read a record from the working dir.
    path.is_absolute()
        .then(|| fs::canonicalize(path).ok())
        .flatten()
}

const MAX_INSTALL_RECORD_BYTES: u64 = 16 * 1024 * 1024;

fn owned_install(cfg: &InstallerConfig, path: &Path) -> Option<ExistingInstall> {
    let identity = path_identity(path)?;
    let marker = identity.join("install.json");
    // Older releases write a regular local record. Do not follow a marker
    // symlink or read an arbitrarily large file from a selected folder.
    let metadata = fs::symlink_metadata(&marker).ok()?;
    if !metadata.is_file() || metadata.len() > MAX_INSTALL_RECORD_BYTES {
        return None;
    }
    let mut text = String::new();
    let read = fs::File::open(marker)
        .ok()?
        .take(MAX_INSTALL_RECORD_BYTES + 1)
        .read_to_string(&mut text)
        .ok()?;
    if read as u64 > MAX_INSTALL_RECORD_BYTES {
        return None;
    }
    let text = text.trim();
    if !text.starts_with('{') || !text.ends_with('}') {
        return None;
    }
    let record = parse_install_json(text)?;
    if !record.program_name.eq_ignore_ascii_case(&cfg.program_name)
        || !record.exe_name.eq_ignore_ascii_case(&cfg.exe_name)
        || !record
            .files
            .iter()
            .any(|file| file.eq_ignore_ascii_case(&record.exe_name))
        || path_identity(Path::new(&record.install_dir)).as_ref() != Some(&identity)
    {
        return None;
    }
    Some(ExistingInstall {
        scope: Scope::parse(&record.scope)?,
        path: path.to_path_buf(),
        version: record.version,
        identity,
    })
}
