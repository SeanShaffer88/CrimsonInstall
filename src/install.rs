//! Install operations. Every install/uninstall capability lives here as a
//! testable operation first; the GUI and the CLI are thin surfaces over it.

use crate::uninstall_files::{
    is_link, local_relative_path, regular_directory, regular_file, verified_record,
};
use crate::{
    build_install_plan_from_entries, build_uninstall_plan, capture_association_records,
    classify_target, compare_versions, install_json_lang, long_path_warnings, parse_install_json,
    remove_associations, space_ok, synth_association_records, unpack_archive, AssociationRecord,
    InstallPlan, InstalledRecord, InstallerConfig, RegistryStore, Scope, TargetState,
    UninstallPlan,
};
use std::collections::BTreeSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstallOptions {
    pub scope: Scope,
    pub custom_dir: Option<PathBuf>,
    pub desktop_shortcut: bool,
    pub start_menu_shortcut: bool,
    /// Register the config's file associations (master switch; the
    /// per-type registration itself stays config-declared).
    pub associate_files: bool,
    pub autostart: bool,
    pub run_in_tray: bool,
    pub start_minimized: bool,
    /// Explicit component selection (`--components a,b`); `None` = config
    /// defaults. Component-owned payload files install only when selected.
    pub components: Option<Vec<String>>,
}

impl Default for InstallOptions {
    fn default() -> Self {
        Self {
            scope: Scope::User,
            custom_dir: None,
            desktop_shortcut: true,
            start_menu_shortcut: true,
            associate_files: true,
            autostart: false,
            run_in_tray: false,
            start_minimized: false,
            components: None,
        }
    }
}

impl InstallOptions {
    /// Options seeded from a config's `default_*` keys (GUI + CLI base).
    pub fn from_config(cfg: &InstallerConfig) -> Self {
        Self {
            scope: cfg.default_scope,
            custom_dir: None,
            desktop_shortcut: cfg.default_desktop,
            start_menu_shortcut: cfg.default_start_menu,
            associate_files: cfg.default_associate,
            autostart: cfg.default_autostart,
            run_in_tray: cfg.default_tray,
            start_minimized: cfg.default_minimized,
            components: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstallReport {
    pub install_dir: PathBuf,
    pub files_written: Vec<PathBuf>,
    pub dry_run: bool,
    pub plan: Option<InstallPlan>,
    /// Pre-flight warnings (e.g. long-path risk) — surfaced before
    /// extraction in the CLI and the session log.
    pub warnings: Vec<String>,
    /// Prior installed version when the target was an existing
    /// install of ours (upgrade/reinstall/downgrade context).
    pub prior_version: Option<String>,
}

/// Progress snapshot passed to the reporting callback during extraction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProgressInfo {
    pub current_file: String,
    pub files_done: usize,
    pub files_total: usize,
    pub bytes_done: u64,
    pub bytes_total: u64,
}

impl ProgressInfo {
    pub fn percent(&self) -> u32 {
        let (done, total) = if self.bytes_total != 0 {
            (self.bytes_done as u128, self.bytes_total as u128)
        } else {
            (self.files_done as u128, self.files_total as u128)
        };
        if total == 0 {
            return 100;
        }
        ((done.min(total) * 100) / total) as u32
    }
    pub fn describe(&self) -> String {
        format!(
            "Extracting {} - {} of {} files ({}%)",
            self.current_file,
            self.files_done,
            self.files_total,
            self.percent()
        )
    }
}

/// Install stages without a byte total. Copying is reported separately so
/// a GUI does not pretend that setup tasks have a measurable percentage.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstallPhase {
    Preparing,
    Copying,
    Registering,
}

/// Execution context for the full install operation.
#[derive(Default)]
pub struct InstallCtx<'a> {
    pub dry_run: bool,
    /// Allow installing over a foreign (not-ours) non-empty directory.
    pub force: bool,
    /// Re-extract the payload over an existing install of ours without
    /// the uninstall round-trip (skips the downgrade guard).
    pub repair: bool,
    /// Cancellation flag, checked between files.
    pub cancel: Option<&'a AtomicBool>,
    /// Progress callback (file name, counts, bytes).
    pub progress: Option<&'a mut (dyn FnMut(&ProgressInfo) + Send)>,
    /// Optional callback for named install phases.
    pub phase: Option<&'a mut (dyn FnMut(InstallPhase) + Send)>,
    /// Test hook invoked after each file is written (1-based count).
    pub after_file: Option<&'a (dyn Fn(usize) + Sync)>,
    /// Free space at the target, when the platform layer measured it.
    pub free_space: Option<u64>,
    /// Registry access for association capture + plan registry writes.
    /// `None` = the platform default (the real registry on Windows,
    /// no registry on other hosts).
    pub registry: Option<&'a mut dyn RegistryStore>,
    /// Installer language recorded in install.json (v0.10.0).
    pub language: Option<String>,
}

pub const ERR_CANCELLED: &str = "installation cancelled";

fn guard_target(path: &Path, root: &Path) -> io::Result<PathBuf> {
    // Reject anything that would escape the target directory. The
    // component-wise starts_with check alone is NOT enough: `..` is not
    // normalized by components(), so root.join("../x") still starts with
    // root. Reject explicitly.
    let rel = path.to_string_lossy();
    if path.is_absolute()
        || rel.contains(':')
        || path
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir))
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("path escapes target: {}", path.display()),
        ));
    }
    let joined = root.join(path);
    let norm: PathBuf = joined.components().collect();
    if !norm.starts_with(root) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("path escapes target: {}", path.display()),
        ));
    }
    Ok(joined)
}

/// Extract the payload archive into `target` (plain form, kept for
/// callers that need neither progress nor cancellation).
pub fn extract_payload(blob: &[u8], target: &Path, dry_run: bool) -> io::Result<Vec<PathBuf>> {
    extract_payload_ctx(
        blob,
        target,
        dry_run,
        None,
        &mut |_| {},
        &|_| {},
        None,
        &mut Vec::new(),
    )
}

/// Per-file skip predicate for delta upgrades: given the destination
/// path and the payload bytes, return true to leave an identical
/// pre-existing file untouched.
pub type SkipUnchanged<'a> = Option<&'a dyn Fn(&Path, &[u8]) -> bool>;

/// Rollback journal: (path, content before this run touched it;
/// `None` = the file did not exist). [`restore_log`] puts everything
/// back exactly as it was, so a failed UPGRADE restores the old files
/// instead of deleting them.
pub type RestoreLog = Vec<(PathBuf, Option<Vec<u8>>)>;

/// Undo a [`RestoreLog`], newest first: restore prior content where the
/// file existed, delete it where this run created it.
pub fn restore_log(log: &RestoreLog) {
    for (path, prior) in log.iter().rev() {
        match prior {
            Some(bytes) => {
                let _ = fs::write(path, bytes);
            }
            None => {
                let _ = fs::remove_file(path);
            }
        }
    }
}

/// Extract with progress reporting + cancellation. On cancellation the
/// files written by THIS call are removed again and an error with the
/// message `ERR_CANCELLED` is returned; nothing else is touched.
/// `skip_unchanged` (delta upgrades) is consulted per file with the
/// destination path and payload bytes; returning true leaves an
/// identical pre-existing file untouched.
#[allow(clippy::too_many_arguments)]
pub fn extract_payload_ctx(
    blob: &[u8],
    target: &Path,
    dry_run: bool,
    cancel: Option<&AtomicBool>,
    progress: &mut dyn FnMut(&ProgressInfo),
    after_file: &dyn Fn(usize),
    skip_unchanged: SkipUnchanged,
    prior: &mut RestoreLog,
) -> io::Result<Vec<PathBuf>> {
    let entries = unpack_archive(blob)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e.to_string()))?;
    extract_payload_entries(
        &entries,
        target,
        dry_run,
        cancel,
        progress,
        after_file,
        skip_unchanged,
        prior,
    )
}

#[allow(clippy::too_many_arguments)]
fn extract_payload_entries(
    entries: &[(String, Vec<u8>)],
    target: &Path,
    dry_run: bool,
    cancel: Option<&AtomicBool>,
    progress: &mut dyn FnMut(&ProgressInfo),
    after_file: &dyn Fn(usize),
    skip_unchanged: SkipUnchanged,
    prior: &mut RestoreLog,
) -> io::Result<Vec<PathBuf>> {
    let real: Vec<&(String, Vec<u8>)> = entries
        .iter()
        .filter(|(rel, _)| !rel.starts_with(".crimson/"))
        .collect();
    let files_total = real.len();
    let bytes_total: u64 = real.iter().map(|(_, d)| d.len() as u64).sum();
    let mut written: Vec<PathBuf> = Vec::new();
    let mut bytes_done: u64 = 0;
    for (idx, (rel, data)) in real.iter().enumerate() {
        if let Some(flag) = cancel {
            if flag.load(Ordering::SeqCst) {
                // Roll back this run's files, restoring prior content
                // where an older file was overwritten.
                restore_log(prior);
                return Err(io::Error::new(io::ErrorKind::Interrupted, ERR_CANCELLED));
            }
        }
        let rel_path = Path::new(rel);
        // The whole per-file step is fallible: ANY error here (guard,
        // mkdir, create, write, or a mid-file cancel) restores everything
        // this run already wrote, so a failed extraction never leaves
        // replaced files half-upgraded.
        let step = (|prior: &mut RestoreLog| -> io::Result<(PathBuf, bool)> {
            let dest = guard_target(rel_path, target)?;
            let skip = !dry_run && skip_unchanged.map(|s| s(&dest, data)).unwrap_or(false);
            if skip {
                return Ok((dest, true));
            }
            if !dry_run {
                if let Some(parent) = dest.parent() {
                    fs::create_dir_all(parent)?;
                }
                // Write in chunks so a cancel request lands mid-file for
                // large payloads instead of only between files.
                const CHUNK: usize = 1 << 20;
                // Journal the previous content BEFORE truncating the file,
                // so a cancel mid-write can put the old bytes back.
                prior.push((dest.clone(), fs::read(&dest).ok()));
                let mut file = fs::File::create(&dest)?;
                let mut off = 0usize;
                while off < data.len() {
                    if let Some(flag) = cancel {
                        if flag.load(Ordering::SeqCst) {
                            drop(file);
                            return Err(io::Error::new(io::ErrorKind::Interrupted, ERR_CANCELLED));
                        }
                    }
                    let end = (off + CHUNK).min(data.len());
                    io::Write::write_all(&mut file, &data[off..end])?;
                    off = end;
                    if off < data.len() {
                        progress(&ProgressInfo {
                            current_file: rel.clone(),
                            files_done: idx,
                            files_total,
                            bytes_done: bytes_done + off as u64,
                            bytes_total,
                        });
                    }
                }
            }
            Ok((dest, false))
        })(prior);
        let (dest, skip) = match step {
            Ok(v) => v,
            Err(e) => {
                restore_log(prior);
                return Err(e);
            }
        };
        if skip {
            bytes_done += data.len() as u64;
            progress(&ProgressInfo {
                current_file: rel.clone(),
                files_done: idx + 1,
                files_total,
                bytes_done,
                bytes_total,
            });
            after_file(idx + 1);
            continue;
        }
        bytes_done += data.len() as u64;
        written.push(dest);
        progress(&ProgressInfo {
            current_file: rel.clone(),
            files_done: idx + 1,
            files_total,
            bytes_done,
            bytes_total,
        });
        after_file(idx + 1);
    }
    Ok(written)
}

/// Install-folder lock: `.crimson-lock` holds the PID of the running
/// install/uninstall so two of them cannot race on the same target.
pub const LOCK_NAME: &str = ".crimson-lock";

fn pid_alive(pid: u32) -> bool {
    #[cfg(windows)]
    {
        crate::win::process_alive(pid)
    }
    #[cfg(not(windows))]
    {
        std::path::Path::new(&format!("/proc/{pid}")).exists()
    }
}

/// Acquire the install lock; errors when another live process holds it.
pub fn acquire_lock(dir: &Path) -> io::Result<()> {
    let path = dir.join(LOCK_NAME);
    match fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
    {
        Ok(mut f) => {
            use io::Write;
            let _ = f.write_all(std::process::id().to_string().as_bytes());
            Ok(())
        }
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
            let meta = fs::symlink_metadata(&path)?;
            if is_link(&meta) || !meta.is_file() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "invalid installer lock",
                ));
            }
            let pid: u32 = fs::read_to_string(&path)
                .ok()
                .and_then(|t| t.trim().parse().ok())
                .unwrap_or(0);
            if pid != 0 && pid_alive(pid) {
                return Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    format!(
                        "another install/uninstall is running (pid {pid}) in {}",
                        dir.display()
                    ),
                ));
            }
            fs::write(&path, std::process::id().to_string())
        }
        Err(e) => Err(e),
    }
}

/// Release the install lock (best effort).
pub fn release_lock(dir: &Path) {
    let _ = fs::remove_file(dir.join(LOCK_NAME));
}

/// Simple line logger: lines carry no secrets (this installer handles
/// none) and payload contents are never logged, only names and lengths.
type LogListener = Box<dyn FnMut(&str) + Send>;

pub struct InstallLog {
    path: Option<PathBuf>,
    lines: Vec<String>,
    listener: Option<LogListener>,
}

impl InstallLog {
    pub fn new(path: Option<PathBuf>) -> Self {
        Self {
            path,
            lines: Vec::new(),
            listener: None,
        }
    }
    /// Mirror each actual log line to a GUI without reading a partial log file.
    pub fn with_listener(mut self, listener: impl FnMut(&str) + Send + 'static) -> Self {
        self.listener = Some(Box::new(listener));
        self
    }
    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }
    pub fn set_path(&mut self, path: Option<PathBuf>) {
        self.path = path;
    }
    pub fn line(&mut self, msg: &str) {
        self.lines.push(msg.to_string());
        if let Some(listener) = &mut self.listener {
            listener(msg);
        }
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

/// The installed version when an install over an existing own install
/// would be a downgrade: the target record is ours, it carries a
/// version, and that version is strictly newer than this installer's.
/// Repair restores the payload as-is, so it never counts. The install
/// guard refuses on exactly this condition; the window asks for
/// consent on it. One check, shared by both.
pub fn downgrade_installed_version(
    prior_record: Option<&InstalledRecord>,
    version: &str,
    repair: bool,
) -> Option<String> {
    if repair {
        return None;
    }
    let prior = prior_record.and_then(|r| r.version.clone())?;
    (compare_versions(version, &prior) == std::cmp::Ordering::Less).then_some(prior)
}

/// Version-aware upgrade description for a target that is already ours:
/// refuse a downgrade without an explicit force, describe everything
/// else honestly in the log.
fn upgrade_or_refuse(
    prior_record: Option<&InstalledRecord>,
    version: &str,
    force: bool,
    log: &mut InstallLog,
) -> io::Result<()> {
    let prior = prior_record.and_then(|r| r.version.clone());
    if let Some(prior) = prior {
        use std::cmp::Ordering;
        if downgrade_installed_version(prior_record, version, false).is_some() {
            if !force {
                return Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    format!(
                        "downgrade refused: version {prior} is installed and this installer is {version}; reinstall the newer version or use --force to downgrade"
                    ),
                ));
            }
            log.line(&format!("downgrading from {prior} to {version} (--force)"));
            return Ok(());
        }
        match compare_versions(version, &prior) {
            Ordering::Equal => {
                log.line(&format!("reinstalling {version} over itself"));
            }
            Ordering::Greater => {
                log.line(&format!(
                    "existing install found; upgrading from {prior} to {version}"
                ));
            }
            Ordering::Less => {}
        }
    } else {
        // Pre-version-tracking record: behave as before.
        log.line("existing install found; upgrading in place");
    }
    Ok(())
}

/// Full install operation with context (collision + disk-space checks,
/// cancellation, progress). `perform_install` is the plain wrapper.
#[allow(clippy::too_many_arguments)]
pub fn perform_install_full(
    cfg: &InstallerConfig,
    opts: &InstallOptions,
    payload_blob: &[u8],
    local_app_data: &Path,
    program_files: &Path,
    self_exe: &Path,
    mut ctx: InstallCtx<'_>,
    log: &mut InstallLog,
) -> io::Result<InstallReport> {
    if let Some(phase) = &mut ctx.phase {
        phase(InstallPhase::Preparing);
    }
    let as_invalid = |e: crate::ArchiveError| io::Error::new(io::ErrorKind::InvalidData, e);
    let entries = unpack_archive(payload_blob).map_err(as_invalid)?;
    if ctx.cancel.is_some_and(|flag| flag.load(Ordering::SeqCst)) {
        return Err(io::Error::new(io::ErrorKind::Interrupted, ERR_CANCELLED));
    }
    let plan = build_install_plan_from_entries(cfg, opts, &entries, local_app_data, program_files)
        .map_err(as_invalid)?;
    let dir = plan.install_dir.clone();
    log.line(&format!("install dir: {}", dir.display()));

    // Registry access: the caller's store when given, else the
    // platform default (real registry on Windows, none elsewhere).
    let mut fallback_store = platform::registry_store();
    let mut store: Option<&mut dyn RegistryStore> = match (ctx.registry.take(), &mut fallback_store)
    {
        (Some(s), _) => Some(s),
        (None, Some(b)) => Some(&mut **b),
        (None, None) => None,
    };

    #[cfg(windows)]
    {
        let installs = crate::install_scope::detect(
            cfg,
            local_app_data,
            program_files,
            store.as_deref(),
            Some(&dir),
        );
        if let Some(reason) =
            crate::install_scope::check(cfg, &installs, store.as_deref(), opts.scope, &dir)
                .refusal()
        {
            log.line(reason);
            return Err(io::Error::new(io::ErrorKind::AlreadyExists, reason));
        }
    }

    // The prior install record, when the target is an existing install
    // of ours: its association records feed the upgrade carry-forward
    // and its version feeds the upgrade/reinstall/downgrade decision.
    let prior_record = fs::read_to_string(dir.join("install.json"))
        .ok()
        .and_then(|t| parse_install_json(&t));
    let prior_associations: Vec<AssociationRecord> = if ctx.dry_run {
        Vec::new()
    } else {
        prior_record
            .as_ref()
            .map(|r| r.associations.clone())
            .unwrap_or_default()
    };
    let assoc_records: Vec<AssociationRecord> =
        if ctx.dry_run || cfg.file_associations.is_empty() || !opts.associate_files {
            Vec::new()
        } else {
            match &store {
                Some(s) => {
                    capture_association_records(cfg, plan.registry_root, &**s, &prior_associations)
                }
                None => synth_association_records(cfg, &prior_associations),
            }
        };

    if !ctx.dry_run {
        // Collision handling: a foreign non-empty target needs an
        // explicit overwrite decision (GUI confirm / CLI --force).
        match classify_target(&dir) {
            TargetState::Foreign if !ctx.force => {
                return Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    format!(
                        "target folder {} already exists and was not created by this installer; refusing to overwrite without confirmation (--force)",
                        dir.display()
                    ),
                ));
            }
            TargetState::Ours => {
                // Repair re-extracts over our own install without the
                // uninstall round-trip; version history is irrelevant
                // when the payload is being restored as-is.
                if ctx.repair {
                    log.line(&format!("repairing installation (version {})", cfg.version));
                } else {
                    upgrade_or_refuse(prior_record.as_ref(), &cfg.version, ctx.force, log)?;
                }
            }
            _ => {}
        }
        // Disk-space check (platform layer measures free space).
        if let Some(free) = ctx.free_space {
            if !space_ok(plan.total_bytes, free) {
                return Err(io::Error::new(
                    io::ErrorKind::StorageFull,
                    format!(
                        "not enough disk space: {} bytes needed, {} free",
                        crate::required_space(plan.total_bytes),
                        free
                    ),
                ));
            }
        }
        fs::create_dir_all(&dir)?;
        acquire_lock(&dir)?;
        // Pre-install tasks run after the collision/space checks but
        // before anything is written; a failure aborts the install
        // (the post-extraction transaction has nothing to undo yet).
        let pre = run_tasks(
            cfg,
            crate::TaskPhase::PreInstall,
            &dir,
            ctx.language.as_deref().unwrap_or("en"),
            &vec![true; cfg.post_install.len()],
            &process_env,
            &|p| p.exists(),
            &mut spawn_program,
            log,
            None,
        );
        if !pre.is_empty() {
            release_lock(&dir);
            let _ = fs::remove_dir(&dir);
            return Err(io::Error::other(format!(
                "pre_install task failed: {}",
                pre.join("; ")
            )));
        }
    }

    let mut noop_progress = |_: &ProgressInfo| {};
    let progress: &mut (dyn FnMut(&ProgressInfo) + Send) = match ctx.progress.as_deref_mut() {
        Some(p) => p,
        None => &mut noop_progress,
    };
    let noop_after = |_: usize| {};
    let after_file: &(dyn Fn(usize) + Sync) = ctx.after_file.unwrap_or(&noop_after);
    // Delta upgrade: when the target already holds our install, leave
    // files whose content is byte-identical (CRC-32) to the payload.
    let delta = !ctx.dry_run && prior_record.is_some();
    let skip_unchanged = |dest: &Path, data: &[u8]| -> bool {
        if !delta {
            return false;
        }
        match fs::read(dest) {
            Ok(existing) => {
                existing == data || crate::bundle::crc32(&existing) == crate::bundle::crc32(data)
            }
            Err(_) => false,
        }
    };
    let mut restore: RestoreLog = Vec::new();
    if let Some(phase) = &mut ctx.phase {
        phase(InstallPhase::Copying);
    }
    let extracted = extract_payload_entries(
        &entries,
        &dir,
        ctx.dry_run,
        ctx.cancel,
        progress,
        after_file,
        Some(&skip_unchanged),
        &mut restore,
    );
    let files = match extracted {
        Ok(f) => f,
        Err(e) => {
            if !ctx.dry_run {
                release_lock(&dir);
            }
            return Err(e);
        }
    };
    if !ctx.dry_run {
        if let Some(phase) = &mut ctx.phase {
            phase(InstallPhase::Registering);
        }
    }
    for f in &files {
        log.line(&format!("wrote {}", f.display()));
    }
    if !ctx.dry_run {
        // Everything after extraction is transactional: if any step
        // fails, undo this run's files, install.json, registry writes
        // and shortcuts/Run entry so no partial state is left behind.
        let mut snapshots: Vec<(&crate::RegistryWrite, bool, Option<String>)> = Vec::new();
        let post = (|| -> io::Result<()> {
            // install.json records files + scope + tray/minimized choices
            // + the association state captured above.
            let rel_files: Vec<String> = plan.files.iter().map(|f| f.rel.clone()).collect();
            let ij = dir.join("install.json");
            restore.push((ij.clone(), fs::read(&ij).ok()));
            fs::write(
                ij,
                install_json_lang(
                    cfg,
                    opts,
                    &dir,
                    &rel_files,
                    &assoc_records,
                    ctx.language.as_deref(),
                ),
            )?;
            // The uninstaller is this same binary, copied in as
            // Uninstall.exe. A PACKED installer copies its stub plus a
            // small config-only bundle (v0.15.0): the copy resolves the
            // real project config at startup, so uninstall tasks and
            // data folders apply, while the payload stays out and the
            // copy stays small. Template-mode installs (no bundle) copy
            // the whole file, as before; any read failure falls back to
            // a plain copy - never fail an install over this.
            let uninst = dir.join("Uninstall.exe");
            if self_exe != uninst && self_exe.exists() {
                restore.push((uninst.clone(), fs::read(&uninst).ok()));
                match fs::read(self_exe) {
                    Ok(bytes) => {
                        let _ = fs::write(&uninst, crate::bundle::uninstaller_bytes(&bytes));
                    }
                    Err(_) => {
                        let _ = fs::copy(self_exe, &uninst);
                    }
                }
            }
            // Registry writes (Apps & Features + file associations) go
            // through the store; snapshot first so a later failure can
            // restore the previous state. Shortcuts / Run entry stay
            // in platform.
            if let Some(s) = &mut store {
                for w in &plan.registry {
                    snapshots.push((
                        w,
                        s.key_exists(w.root, &w.key),
                        s.get_sz(w.root, &w.key, &w.name),
                    ));
                    s.set_value(w.root, &w.key, &w.name, &w.value);
                }
            }
            for a in &plan.associations {
                log.line(&format!(
                    "file association {} -> {} (opens with {})",
                    a.extension, a.prog_id, a.target
                ));
                for v in &a.verbs {
                    log.line(&format!(
                        "context verb {} on {} ({}): {}",
                        v.name, a.extension, a.prog_id, v.command
                    ));
                }
            }
            if !plan.associations.is_empty() {
                platform::assoc_changed();
            }
            platform::after_files(cfg, opts, &dir, &plan);
            Ok(())
        })();
        if let Err(e) = post {
            log.line(&format!(
                "install failed after extraction ({e}); rolling back"
            ));
            // Restore prior file contents (a failed UPGRADE puts the old
            // app back) instead of deleting what this run wrote.
            restore_log(&restore);
            release_lock(&dir);
            if let Some(s) = &mut store {
                for (w, existed_before, old) in &snapshots {
                    match (existed_before, old) {
                        (false, _) => s.delete_tree(w.root, &w.key),
                        (true, Some(v)) => {
                            s.set_value(w.root, &w.key, &w.name, &crate::RegValue::Sz(v.clone()))
                        }
                        (true, None) => s.delete_value(w.root, &w.key, &w.name),
                    }
                }
                if !assoc_records.is_empty() {
                    crate::remove_associations(
                        cfg,
                        plan.registry_root,
                        &dir,
                        &assoc_records,
                        &mut **s,
                    );
                }
            }
            platform::rollback_after_files(cfg, &dir, &plan);
            return Err(e);
        }
    }
    if !ctx.dry_run {
        release_lock(&dir);
    }
    log.line("install complete");
    let warnings = long_path_warnings(&plan);
    for w in &warnings {
        log.line(w);
    }
    Ok(InstallReport {
        install_dir: dir,
        files_written: files,
        dry_run: ctx.dry_run,
        plan: Some(plan),
        warnings,
        prior_version: prior_record.and_then(|r| r.version),
    })
}

/// Plain install operation (filesystem parts). Registry / shortcut / COM
/// steps are in the `platform` module and are no-ops off Windows.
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
    perform_install_full(
        cfg,
        opts,
        payload_blob,
        local_app_data,
        program_files,
        self_exe,
        InstallCtx {
            dry_run,
            force: true, // plain wrapper keeps pre-0.3 behaviour for tests/callers
            ..InstallCtx::default()
        },
        log,
    )
}

/// The uninstall plan for a target (from install.json when present).
pub fn uninstall_plan(
    cfg: &InstallerConfig,
    scope: Scope,
    local_app_data: &Path,
    program_files: &Path,
    custom_dir: Option<&Path>,
) -> UninstallPlan {
    build_uninstall_plan(cfg, scope, local_app_data, program_files, custom_dir)
}

/// Uninstall operation: shortcuts, Run entry and Apps & Features entry
/// are removed by `platform` (driven by the uninstall plan, so extra
/// shortcuts go too); files are removed here.
#[allow(clippy::too_many_arguments)]
pub fn perform_uninstall(
    cfg: &InstallerConfig,
    scope: Scope,
    local_app_data: &Path,
    program_files: &Path,
    custom_dir: Option<&Path>,
    dry_run: bool,
    log: &mut InstallLog,
) -> io::Result<PathBuf> {
    perform_uninstall_store(
        cfg,
        scope,
        local_app_data,
        program_files,
        custom_dir,
        dry_run,
        log,
        None,
    )
}

/// [`perform_uninstall`] with an explicit registry store (tests pass a
/// [`MemoryRegistry`](crate::MemoryRegistry); `None` = platform
/// default). File associations recorded in `install.json` are undone
/// through the store before any files are removed.
#[allow(clippy::too_many_arguments)]
pub fn perform_uninstall_store(
    cfg: &InstallerConfig,
    scope: Scope,
    local_app_data: &Path,
    program_files: &Path,
    custom_dir: Option<&Path>,
    dry_run: bool,
    log: &mut InstallLog,
    registry: Option<&mut dyn RegistryStore>,
) -> io::Result<PathBuf> {
    let plan = uninstall_plan(cfg, scope, local_app_data, program_files, custom_dir);
    let dir = plan.install_dir.clone();
    log.line(&format!("uninstall dir: {}", dir.display()));
    let all = vec![true; cfg.post_install.len()];
    if dry_run {
        return Ok(dir);
    }
    let fail_record = || {
        io::Error::new(
        io::ErrorKind::InvalidData,
        "cannot verify installed files; use Setup to repair this installation before removing it",
    )
    };
    {
        if !plan.has_record {
            return Err(fail_record());
        }
        regular_directory(&dir)?;
        acquire_lock(&dir)?;
        let Some(record) = verified_record(cfg, &dir) else {
            release_lock(&dir);
            return Err(fail_record());
        };
        let effective_scope = if plan.registry_root == "HKLM" {
            Scope::System
        } else {
            Scope::User
        };
        // Do not use the preview if the installed record changed before locking.
        let current_plan = uninstall_plan(cfg, scope, local_app_data, program_files, custom_dir);
        if current_plan != plan {
            release_lock(&dir);
            return Err(fail_record());
        }
        let lang = record.language.unwrap_or_else(|| "en".to_string());
        // The removal steps run as one transaction: every registry
        // mutation goes through a journal, so if any step fails the
        // registry is restored to its pre-uninstall state instead of
        // leaving associations half-removed.
        let body = |store: Option<&mut dyn RegistryStore>,
                    log: &mut InstallLog|
         -> io::Result<()> {
            if let Some(s) = store {
                if !plan.associations.is_empty() {
                    let lines =
                        remove_associations(cfg, plan.registry_root, &dir, &plan.associations, s);
                    for l in lines {
                        log.line(&l);
                    }
                    platform::assoc_changed();
                }
            }
            let pre = run_tasks(
                cfg,
                crate::TaskPhase::PreUninstall,
                &dir,
                &lang,
                &all,
                &process_env,
                &|p| p.exists(),
                &mut spawn_program,
                log,
                None,
            );
            for f in &pre {
                log.line(f);
            }
            remove_owned_payload(&dir, &plan.files, log)?;
            platform::after_file_removal(cfg, effective_scope, &dir, &plan);
            Ok(())
        };
        let mut fallback_store = platform::registry_store();
        let store: Option<&mut dyn RegistryStore> = match (registry, &mut fallback_store) {
            (Some(s), _) => Some(s),
            (None, Some(b)) => Some(&mut **b),
            (None, None) => None,
        };
        let result = match store {
            Some(s) => crate::run_with_registry_rollback(s, |j| body(Some(j), log)),
            None => body(None, log),
        };
        if let Err(e) = result {
            release_lock(&dir);
            log.line(&format!(
                "uninstall failed ({e}); registry changes rolled back"
            ));
            return Err(e);
        }
        let post = run_tasks(
            cfg,
            crate::TaskPhase::PostUninstall,
            &dir,
            &lang,
            &all,
            &process_env,
            &|p| p.exists(),
            &mut spawn_program,
            log,
            None,
        );
        for f in &post {
            log.line(f);
        }
        release_lock(&dir);
        // No directory sweep. If documents or other unowned files remain,
        // Windows refuses to remove the directory and they stay in place.
        let _ = fs::remove_dir(&dir);
    }
    log.line("uninstall complete");
    Ok(dir)
}

/// Remove only files whose paths were written to the verified record. The
/// list is validated before touching any payload. Check again on deletion in
/// case a path was replaced while the uninstaller was running.
fn remove_owned_payload(dir: &Path, recorded: &[String], log: &mut InstallLog) -> io::Result<()> {
    let mut files = BTreeSet::new();
    let mut parents = BTreeSet::new();
    for name in recorded {
        let rel = local_relative_path(name)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "invalid installed path"))?;
        if [LOCK_NAME, "install.json", "Uninstall.exe"]
            .iter()
            .any(|reserved| name.eq_ignore_ascii_case(reserved))
        {
            continue;
        }
        let file = dir.join(rel);
        regular_file(&file)?;
        for parent in file.ancestors().skip(1).take_while(|p| *p != dir) {
            parents.insert(parent.to_path_buf());
        }
        files.insert(file);
    }
    let marker = dir.join("install.json");
    let remover = dir.join("Uninstall.exe");
    if !regular_file(&marker)? {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "installer record disappeared",
        ));
    }
    regular_file(&remover)?;
    for file in files {
        if regular_file(&file)? {
            fs::remove_file(&file)?;
            log.line(&format!("removed {}", file.display()));
        }
    }
    if regular_file(&remover)? {
        if let Err(error) = fs::remove_file(&remover) {
            #[cfg(windows)]
            if std::env::current_exe()
                .ok()
                .and_then(|path| fs::canonicalize(path).ok())
                .is_some_and(|path| fs::canonicalize(&remover).is_ok_and(|target| target == path))
            {
                crate::win::schedule_self_delete(&remover);
            } else {
                return Err(error);
            }
            #[cfg(not(windows))]
            return Err(error);
        }
    }
    if regular_file(&marker)? {
        fs::remove_file(marker)?;
    }
    // Reverse order processes the deeper paths first. Do not remove a
    // directory that contains even one untracked file or has become a link.
    for parent in parents.into_iter().rev() {
        if regular_directory(&parent).is_ok() {
            let _ = fs::remove_dir(parent);
        }
    }
    Ok(())
}

/// Copy the session log into the install folder (`install.log`). Because
/// older records do not track an optional log, uninstall leaves it alone.
pub fn copy_log_to_install_dir(log: &InstallLog, dir: &Path) -> io::Result<PathBuf> {
    fs::create_dir_all(dir)?;
    let dest = dir.join("install.log");
    fs::write(&dest, log.text())?;
    Ok(dest)
}

#[cfg(windows)]
pub mod platform {
    use super::*;
    use crate::win;
    use crate::ShortcutLocation;

    /// Apply the plan: shortcuts (incl. extras), Run entry, registry.
    pub fn after_files(
        cfg: &InstallerConfig,
        _opts: &InstallOptions,
        dir: &Path,
        plan: &InstallPlan,
    ) {
        for spec in &plan.shortcuts {
            let target = dir.join(&spec.target_rel);
            match spec.location {
                ShortcutLocation::Desktop => {
                    if let Some(desk) = win::known_folder_path(win::FOLDERID_DESKTOP) {
                        let _ = win::create_shortcut(
                            &desk.join(format!("{}.lnk", spec.name)),
                            &target,
                            dir,
                            &spec.description,
                        );
                    }
                }
                ShortcutLocation::StartMenu => {
                    let base = if plan.registry_root == "HKLM" {
                        win::known_folder_path(win::FOLDERID_COMMON_PROGRAMS)
                    } else {
                        win::known_folder_path(win::FOLDERID_PROGRAMS)
                    };
                    if let Some(programs) = base {
                        let folder = programs.join(&cfg.program_name);
                        let _ = fs::create_dir_all(&folder);
                        let _ = win::create_shortcut(
                            &folder.join(format!("{}.lnk", spec.name)),
                            &target,
                            dir,
                            &spec.description,
                        );
                    }
                }
            }
        }
        if let Some((name, cmd)) = &plan.run_entry {
            let _ = win::set_run_value_raw(name, cmd);
        }
        // Registry writes from the plan are applied by the caller
        // through the RegistryStore (see perform_install_full).
    }

    /// Undo [`after_files`]: remove the shortcuts and the Run entry a
    /// failed install created.
    pub fn rollback_after_files(cfg: &InstallerConfig, dir: &Path, plan: &InstallPlan) {
        for spec in &plan.shortcuts {
            match spec.location {
                ShortcutLocation::Desktop => {
                    if let Some(desk) = win::known_folder_path(win::FOLDERID_DESKTOP) {
                        let _ = fs::remove_file(desk.join(format!("{}.lnk", spec.name)));
                    }
                }
                ShortcutLocation::StartMenu => {
                    let base = if plan.registry_root == "HKLM" {
                        win::known_folder_path(win::FOLDERID_COMMON_PROGRAMS)
                    } else {
                        win::known_folder_path(win::FOLDERID_PROGRAMS)
                    };
                    if let Some(programs) = base {
                        let _ = fs::remove_file(
                            programs
                                .join(&cfg.program_name)
                                .join(format!("{}.lnk", spec.name)),
                        );
                    }
                }
            }
        }
        if let Some((name, _cmd)) = &plan.run_entry {
            let _ = win::delete_run_value(name);
        }
        let _ = dir;
    }

    /// The real registry, as a store.
    pub fn registry_store() -> Option<Box<dyn RegistryStore>> {
        Some(Box::new(win::WinRegistry))
    }

    /// Notify Explorer that associations changed (SHChangeNotify).
    pub fn assoc_changed() {
        win::assoc_changed();
    }

    pub fn after_file_removal(
        cfg: &InstallerConfig,
        scope: Scope,
        _dir: &Path,
        plan: &UninstallPlan,
    ) {
        fn remove_shortcuts(folder: &Path, names: &[String]) {
            for name in names {
                let link = format!("{name}.lnk");
                if local_relative_path(&link).is_some_and(|p| p.components().count() == 1) {
                    let target = folder.join(link);
                    if regular_file(&target).unwrap_or(false) {
                        let _ = fs::remove_file(target);
                    }
                }
            }
        }
        if let Some(desk) = win::known_folder_path(win::FOLDERID_DESKTOP) {
            remove_shortcuts(&desk, &plan.shortcut_names);
        }
        let base = if scope == Scope::System {
            win::known_folder_path(win::FOLDERID_COMMON_PROGRAMS)
        } else {
            win::known_folder_path(win::FOLDERID_PROGRAMS)
        };
        if let Some(programs) = base {
            if let Some(name) =
                local_relative_path(&cfg.program_name).filter(|p| p.components().count() == 1)
            {
                let folder = programs.join(name);
                if regular_directory(&folder).is_ok() {
                    remove_shortcuts(&folder, &plan.shortcut_names);
                    let _ = fs::remove_dir(folder);
                }
            }
        }
        let _ = win::delete_run_value(&cfg.program_name);
        let _ = win::unregister_uninstall(cfg, scope);
    }
}

#[cfg(not(windows))]
pub mod platform {
    use super::*;
    pub fn after_files(
        _cfg: &InstallerConfig,
        _opts: &InstallOptions,
        _dir: &Path,
        _plan: &InstallPlan,
    ) {
    }

    pub fn rollback_after_files(_cfg: &InstallerConfig, _dir: &Path, _plan: &InstallPlan) {}
    pub fn registry_store() -> Option<Box<dyn RegistryStore>> {
        None
    }
    pub fn assoc_changed() {}
    pub fn after_file_removal(
        _cfg: &InstallerConfig,
        _scope: Scope,
        _dir: &Path,
        _plan: &UninstallPlan,
    ) {
    }
}

// ------------------------------------------------------ post-install

/// Which `[[post_install]]` steps run, from a `--optional` value:
/// `all`, `none`, or comma-separated 0-based step indices. With no value
/// the steps' `default` keys decide, except in a silent install, where
/// optional steps run only when named. Required steps (no `label`) are
/// always selected.
pub fn post_install_selection(
    cfg: &InstallerConfig,
    spec: Option<&str>,
    silent: bool,
) -> Result<Vec<bool>, String> {
    let n = cfg.post_install.len();
    let mut chosen: Vec<bool> = match spec.map(str::trim) {
        None => cfg
            .post_install
            .iter()
            .map(|p| p.default && !silent)
            .collect(),
        Some("all") => vec![true; n],
        Some("none") | Some("") => vec![false; n],
        Some(list) => {
            let mut v = vec![false; n];
            for part in list.split(',').map(str::trim).filter(|p| !p.is_empty()) {
                let i: usize = part
                    .parse()
                    .map_err(|_| format!("--optional: not a step number: {part}"))?;
                if i >= n {
                    return Err(format!(
                        "--optional: step {i} does not exist ({n} post_install steps)"
                    ));
                }
                v[i] = true;
            }
            v
        }
    };
    for (i, p) in cfg.post_install.iter().enumerate() {
        if !p.is_optional() {
            chosen[i] = true;
        }
    }
    Ok(chosen)
}

/// `--optional` value that reproduces `chosen` (for the elevated relaunch).
pub fn post_install_spec(chosen: &[bool]) -> String {
    let picked: Vec<String> = chosen
        .iter()
        .enumerate()
        .filter(|(_, c)| **c)
        .map(|(i, _)| i.to_string())
        .collect();
    if picked.is_empty() {
        "none".to_string()
    } else {
        picked.join(",")
    }
}

/// Run the selected `[[post_install]]` steps after a successful install.
/// A step whose `detect_*` finds its target is skipped. Failures never
/// undo the install: they are logged and returned as messages. `runner`
/// starts a program (`exe`, raw args, wait) and returns its exit code
/// (0 when not waiting); tests pass a fake.
#[allow(clippy::too_many_arguments)]
pub fn run_post_install(
    cfg: &InstallerConfig,
    dir: &Path,
    lang: &str,
    chosen: &[bool],
    env: &dyn Fn(&str) -> Option<String>,
    exists: &dyn Fn(&Path) -> bool,
    runner: &mut dyn FnMut(&Path, &str, bool) -> io::Result<i32>,
    log: &mut InstallLog,
) -> Vec<String> {
    run_tasks(
        cfg,
        crate::TaskPhase::PostInstall,
        dir,
        lang,
        chosen,
        env,
        exists,
        runner,
        log,
        None,
    )
}

/// Execute one whitelisted task verb. File verbs are confined to the
/// install folder (guard_target); registry verbs only accept HKCU/HKLM.
fn run_verb(
    verb: &str,
    params: &std::collections::BTreeMap<String, String>,
    dir: &Path,
    lang: &str,
    store: &mut Option<&mut dyn RegistryStore>,
    log: &mut InstallLog,
) -> Result<(), String> {
    use crate::TaskVerb;
    let v = TaskVerb::parse(verb)?;
    let p = |k: &str| -> Result<String, String> {
        params
            .get(k)
            .cloned()
            .map(|x| {
                x.replace("{install_dir}", &dir.to_string_lossy())
                    .replace("{lang}", lang)
            })
            .ok_or_else(|| format!("verb {verb}: missing param {k}"))
    };
    match v {
        TaskVerb::Mkdir => {
            let path = guard_target(Path::new(&p("path")?), dir).map_err(|e| e.to_string())?;
            fs::create_dir_all(&path).map_err(|e| e.to_string())?;
        }
        TaskVerb::Copy => {
            let src = guard_target(Path::new(&p("src")?), dir).map_err(|e| e.to_string())?;
            let dest = guard_target(Path::new(&p("dest")?), dir).map_err(|e| e.to_string())?;
            if let Some(parent) = dest.parent() {
                fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
            fs::copy(&src, &dest).map_err(|e| e.to_string())?;
        }
        TaskVerb::Delete => {
            let path = guard_target(Path::new(&p("path")?), dir).map_err(|e| e.to_string())?;
            if path.exists() {
                if path.is_dir() {
                    fs::remove_dir_all(&path).map_err(|e| e.to_string())?;
                } else {
                    fs::remove_file(&path).map_err(|e| e.to_string())?;
                }
            }
        }
        TaskVerb::RegistrySet => {
            let root = p("root")?;
            if root != "HKCU" && root != "HKLM" {
                return Err(format!("verb {verb}: root must be HKCU or HKLM"));
            }
            let s = store
                .as_deref_mut()
                .ok_or_else(|| format!("verb {verb}: no registry available"))?;
            s.set_value(
                Box::leak(root.into_boxed_str()),
                &p("key")?,
                &p("name")?,
                &crate::RegValue::Sz(p("value")?),
            );
        }
        TaskVerb::RegistryDelete => {
            let root = p("root")?;
            if root != "HKCU" && root != "HKLM" {
                return Err(format!("verb {verb}: root must be HKCU or HKLM"));
            }
            let s = store
                .as_deref_mut()
                .ok_or_else(|| format!("verb {verb}: no registry available"))?;
            s.delete_value(Box::leak(root.into_boxed_str()), &p("key")?, &p("name")?);
        }
        TaskVerb::Shortcut => {
            let name = p("name")?;
            let target = dir.join(p("target")?);
            let loc = p("location")?;
            #[cfg(windows)]
            {
                let base = match loc.as_str() {
                    "desktop" => crate::win::known_folder_path(crate::win::FOLDERID_DESKTOP),
                    "start_menu" => crate::win::known_folder_path(crate::win::FOLDERID_PROGRAMS),
                    other => return Err(format!("verb {verb}: bad location {other}")),
                };
                if let Some(b) = base {
                    let _ = crate::win::create_shortcut(
                        &b.join(format!("{name}.lnk")),
                        &target,
                        dir,
                        "",
                    );
                    log.line(&format!("verb shortcut: {name}.lnk ({loc})"));
                }
            }
            #[cfg(not(windows))]
            {
                let _ = (name, target, loc);
                log.line("verb shortcut: skipped off Windows");
            }
        }
        TaskVerb::Run => return Err("verb run: use the run key instead".to_string()),
    }
    Ok(())
}

/// Run the tasks of one phase. `chosen` indexes into `cfg.post_install`
/// (all phases share the list; the GUI/CLI only exposes optional
/// post_install steps). Non-optional steps always run.
#[allow(clippy::too_many_arguments)]
pub fn run_tasks(
    cfg: &InstallerConfig,
    phase: crate::TaskPhase,
    dir: &Path,
    lang: &str,
    chosen: &[bool],
    env: &dyn Fn(&str) -> Option<String>,
    exists: &dyn Fn(&Path) -> bool,
    runner: &mut dyn FnMut(&Path, &str, bool) -> io::Result<i32>,
    log: &mut InstallLog,
    mut store: Option<&mut dyn RegistryStore>,
) -> Vec<String> {
    let mut failures = Vec::new();
    for (i, step) in cfg.post_install.iter().enumerate() {
        if step.phase != phase {
            continue;
        }
        if let Some(verb) = &step.verb {
            match run_verb(verb, &step.params, dir, lang, &mut store, log) {
                Ok(()) => log.line(&format!("{} {i}: verb {verb} ok", phase.as_str())),
                Err(e) => {
                    let m = format!("{} {i}: verb {verb} failed: {e}", phase.as_str());
                    log.line(&m);
                    failures.push(m);
                }
            }
            continue;
        }
        if let Some(found) = step.detect(env, exists) {
            log.line(&format!(
                "{} {i} ({}) skipped: found {}",
                step.phase.as_str(),
                step.run,
                found.display()
            ));
            continue;
        }
        if !chosen.get(i).copied().unwrap_or(false) {
            log.line(&format!(
                "{} {i} ({}) not selected",
                step.phase.as_str(),
                step.run
            ));
            continue;
        }
        let exe = step
            .run
            .split(['/', '\\'])
            .filter(|c| !c.is_empty())
            .fold(dir.to_path_buf(), |p, c| p.join(c));
        let args = step.expanded_args(lang, dir);
        log.line(&format!(
            "{} {i}: {} {}",
            step.phase.as_str(),
            exe.display(),
            args
        ));
        match runner(&exe, &args, step.wait) {
            Ok(0) => log.line(&format!("{} {i} finished", step.phase.as_str())),
            Ok(code) => {
                let m = format!(
                    "{} {i} ({}) exited with code {code}",
                    step.phase.as_str(),
                    step.run
                );
                log.line(&m);
                failures.push(m);
            }
            Err(e) => {
                let m = format!(
                    "{} {i} ({}) could not start: {e}",
                    step.phase.as_str(),
                    step.run
                );
                log.line(&m);
                failures.push(m);
            }
        }
    }
    failures
}

/// The real runner for [`run_post_install`]: starts `exe` with the raw
/// argument string, in the install folder.
pub fn spawn_program(exe: &Path, args: &str, wait: bool) -> io::Result<i32> {
    let mut cmd = std::process::Command::new(exe);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        if !args.trim().is_empty() {
            cmd.raw_arg(args);
        }
    }
    #[cfg(not(windows))]
    {
        cmd.args(args.split_whitespace());
    }
    if let Some(parent) = exe.parent() {
        cmd.current_dir(parent);
    }
    if wait {
        let status = cmd.status()?;
        Ok(status.code().unwrap_or(1))
    } else {
        cmd.spawn()?;
        Ok(0)
    }
}

/// Environment lookup for [`run_post_install`] / detection.
pub fn process_env(name: &str) -> Option<String> {
    std::env::var(name).ok()
}

// ------------------------------------------------------- program data

/// Total size of the files under `dirs` that exist (for the uninstall
/// prompt).
pub fn data_size(dirs: &[PathBuf]) -> u64 {
    fn walk(p: &Path) -> u64 {
        match fs::symlink_metadata(p) {
            Ok(m) if m.is_dir() => fs::read_dir(p)
                .map(|rd| rd.flatten().map(|e| walk(&e.path())).sum())
                .unwrap_or(0),
            Ok(m) => m.len(),
            Err(_) => 0,
        }
    }
    dirs.iter().map(|d| walk(d)).sum()
}

/// Delete the program's data folders (`data_dirs`). Missing folders are
/// fine; a folder that cannot be removed is logged and returned.
pub fn remove_data_dirs(dirs: &[PathBuf], log: &mut InstallLog) -> Vec<String> {
    let mut failures = Vec::new();
    for d in dirs {
        if !d.exists() {
            continue;
        }
        match fs::remove_dir_all(d) {
            Ok(()) => log.line(&format!("removed data folder {}", d.display())),
            Err(e) => {
                let m = format!("could not remove data folder {}: {e}", d.display());
                log.line(&m);
                failures.push(m);
            }
        }
    }
    failures
}
