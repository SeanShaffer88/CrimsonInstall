//! Install operations. Every install/uninstall capability lives here as a
//! testable operation first; the GUI and the CLI are thin surfaces over it.

use crate::{install_json, resolve_install_dir, unpack_archive, InstallerConfig, Scope};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstallOptions {
    pub scope: Scope,
    pub custom_dir: Option<PathBuf>,
    pub desktop_shortcut: bool,
    pub start_menu_shortcut: bool,
    pub autostart: bool,
    pub run_in_tray: bool,
    pub start_minimized: bool,
}

impl Default for InstallOptions {
    fn default() -> Self {
        Self {
            scope: Scope::User,
            custom_dir: None,
            desktop_shortcut: true,
            start_menu_shortcut: true,
            autostart: false,
            run_in_tray: false,
            start_minimized: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstallReport {
    pub install_dir: PathBuf,
    pub files_written: Vec<PathBuf>,
    pub dry_run: bool,
}

fn guard_target(path: &Path, root: &Path) -> io::Result<PathBuf> {
    let joined = root.join(path);
    // Reject any payload entry that would escape the target directory.
    let norm = joined.components().collect::<PathBuf>();
    if !norm.starts_with(root) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("payload path escapes target: {}", path.display()),
        ));
    }
    Ok(joined)
}

/// Extract the embedded payload archive into `target`.
pub fn extract_payload(blob: &[u8], target: &Path, dry_run: bool) -> io::Result<Vec<PathBuf>> {
    let entries = unpack_archive(blob)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e.to_string()))?;
    let mut written = Vec::new();
    for (rel, data) in &entries {
        let rel_path = Path::new(rel);
        let dest = guard_target(rel_path, target)?;
        if !dry_run {
            if let Some(parent) = dest.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::write(&dest, data)?;
        }
        written.push(dest);
    }
    Ok(written)
}

/// Simple line logger: timestamps are the caller's concern; lines carry no
/// secrets (this installer handles none) and payload contents are never
/// logged, only names and lengths.
pub struct InstallLog {
    path: Option<PathBuf>,
    lines: Vec<String>,
}

impl InstallLog {
    pub fn new(path: Option<PathBuf>) -> Self {
        Self {
            path,
            lines: Vec::new(),
        }
    }
    pub fn line(&mut self, msg: &str) {
        self.lines.push(msg.to_string());
        if let Some(p) = &self.path {
            if let Some(parent) = p.parent() {
                let _ = fs::create_dir_all(parent);
            }
            let _ = fs::write(p, self.lines.join("\n") + "\n");
        }
    }
    pub fn text(&self) -> String {
        self.lines.join("\n")
    }
}

/// Full install operation (filesystem parts). Registry / shortcut / COM
/// steps are in the `platform` module and are no-ops off Windows.
/// The parameter list is the operation's explicit context (config, options,
/// payload, base dirs, self path) — grouped structs would only hide it.
#[allow(clippy::too_many_arguments)]
pub fn perform_install(
    cfg: &InstallerConfig,
    opts: &InstallOptions,
    payload_blob: &[u8],
    local_app_data: &Path,
    program_files: &Path,
    self_exe: &Path,
    dry_run: bool,
    log: &mut InstallLog,
) -> io::Result<InstallReport> {
    let dir = resolve_install_dir(
        opts.scope,
        &cfg.program_name,
        local_app_data,
        program_files,
        opts.custom_dir.as_deref(),
    );
    log.line(&format!("install dir: {}", dir.display()));
    if !dry_run {
        fs::create_dir_all(&dir)?;
    }
    let files = extract_payload(payload_blob, &dir, dry_run)?;
    for f in &files {
        log.line(&format!(
            "wrote {} ({} bytes)",
            f.display(),
            fs::metadata(f).map(|m| m.len()).unwrap_or(0)
        ));
    }
    if !dry_run {
        // install.json records scope + tray/minimized/autostart choices.
        fs::write(dir.join("install.json"), install_json(cfg, opts, &dir))?;
        // The uninstaller is this same binary, copied in as Uninstall.exe.
        let uninst = dir.join("Uninstall.exe");
        if self_exe != uninst && self_exe.exists() {
            let _ = fs::copy(self_exe, &uninst);
        }
        platform::after_files(cfg, opts, &dir);
    }
    log.line("install complete");
    Ok(InstallReport {
        install_dir: dir,
        files_written: files,
        dry_run,
    })
}

/// Uninstall operation: shortcuts, Run entry and Apps & Features entry are
/// removed by `platform`; files are removed here. When running as the
/// copied `Uninstall.exe` inside the target dir, the caller schedules its
/// own deletion (Windows cannot delete a running exe synchronously).
pub fn perform_uninstall(
    cfg: &InstallerConfig,
    scope: Scope,
    local_app_data: &Path,
    program_files: &Path,
    custom_dir: Option<&Path>,
    dry_run: bool,
    log: &mut InstallLog,
) -> io::Result<PathBuf> {
    let dir = resolve_install_dir(
        scope,
        &cfg.program_name,
        local_app_data,
        program_files,
        custom_dir,
    );
    log.line(&format!("uninstall dir: {}", dir.display()));
    if !dry_run {
        platform::before_file_removal(cfg, scope, &dir);
        if dir.exists() {
            // Remove everything except a running Uninstall.exe copy, which
            // the platform layer schedules for deletion on exit.
            if let Ok(rd) = fs::read_dir(&dir) {
                for entry in rd.flatten() {
                    let p = entry.path();
                    if p.is_dir() {
                        let _ = fs::remove_dir_all(&p);
                    } else if p.file_name().map(|n| n != "Uninstall.exe").unwrap_or(true) {
                        let _ = fs::remove_file(&p);
                    }
                }
            }
            let _ = fs::remove_dir(&dir);
        }
    }
    log.line("uninstall complete");
    Ok(dir)
}

#[cfg(windows)]
pub mod platform {
    use super::*;
    use crate::win;

    pub fn after_files(cfg: &InstallerConfig, opts: &InstallOptions, dir: &Path) {
        let target_exe = dir.join(&cfg.exe_name);
        if opts.desktop_shortcut {
            if let Some(desk) = win::known_folder_path(win::FOLDERID_DESKTOP) {
                let _ = win::create_shortcut(
                    &desk.join(format!("{}.lnk", cfg.program_name)),
                    &target_exe,
                    dir,
                    &cfg.tagline,
                );
            }
        }
        if opts.start_menu_shortcut {
            let base = if opts.scope == Scope::System {
                win::known_folder_path(win::FOLDERID_COMMON_PROGRAMS)
            } else {
                win::known_folder_path(win::FOLDERID_PROGRAMS)
            };
            if let Some(programs) = base {
                let folder = programs.join(&cfg.program_name);
                let _ = fs::create_dir_all(&folder);
                let _ = win::create_shortcut(
                    &folder.join(format!("{}.lnk", cfg.program_name)),
                    &target_exe,
                    dir,
                    &cfg.tagline,
                );
                let _ = win::create_shortcut(
                    &folder.join(format!("Uninstall {}.lnk", cfg.program_name)),
                    &dir.join("Uninstall.exe"),
                    dir,
                    "Uninstall",
                );
            }
        }
        if opts.autostart {
            let _ = win::set_run_value(&cfg.program_name, &target_exe, opts.start_minimized);
        }
        let _ = win::register_uninstall(cfg, opts.scope, dir);
    }

    pub fn before_file_removal(cfg: &InstallerConfig, scope: Scope, dir: &Path) {
        if let Some(desk) = win::known_folder_path(win::FOLDERID_DESKTOP) {
            let _ = fs::remove_file(desk.join(format!("{}.lnk", cfg.program_name)));
        }
        let base = if scope == Scope::System {
            win::known_folder_path(win::FOLDERID_COMMON_PROGRAMS)
        } else {
            win::known_folder_path(win::FOLDERID_PROGRAMS)
        };
        if let Some(programs) = base {
            let _ = fs::remove_dir_all(programs.join(&cfg.program_name));
        }
        let _ = dir; // dir kept for symmetry / future per-dir cleanup
        let _ = win::delete_run_value(&cfg.program_name);
        let _ = win::unregister_uninstall(cfg, scope);
        win::schedule_self_delete(&dir.join("Uninstall.exe"));
    }
}

#[cfg(not(windows))]
pub mod platform {
    use super::*;
    pub fn after_files(_cfg: &InstallerConfig, _opts: &InstallOptions, _dir: &Path) {}
    pub fn before_file_removal(_cfg: &InstallerConfig, _scope: Scope, _dir: &Path) {}
}
