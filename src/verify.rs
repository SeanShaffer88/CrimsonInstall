//! Post-install verification: the field-verify.ps1 checklist as a
//! host-testable operation. Every check produces a [`VerifyCheck`];
//! nothing here mutates the machine. `--verify` in the CLI is a thin
//! surface over [`verify_install`].

use crate::bundle::crc32;
use crate::{
    classes_ext_key, classes_progid_key, json_escape, parse_install_json, uninstall_key_path,
    InstallerConfig, RegistryStore,
};
use std::fs;
use std::path::{Path, PathBuf};

/// One check's outcome.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifyCheck {
    pub name: String,
    pub ok: bool,
    pub detail: String,
    /// True when the check could not run (no payload reference, no
    /// registry handle, no known-folder path) — neither pass nor fail.
    pub skipped: bool,
}

impl VerifyCheck {
    fn pass(name: &str, detail: impl Into<String>) -> Self {
        Self {
            name: name.to_string(),
            ok: true,
            detail: detail.into(),
            skipped: false,
        }
    }
    fn fail(name: &str, detail: impl Into<String>) -> Self {
        Self {
            name: name.to_string(),
            ok: false,
            detail: detail.into(),
            skipped: false,
        }
    }
    fn skip(name: &str, detail: impl Into<String>) -> Self {
        Self {
            name: name.to_string(),
            ok: true,
            detail: detail.into(),
            skipped: true,
        }
    }
}

/// Aggregated result of one `verify_install` run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifyReport {
    pub dir: PathBuf,
    pub checks: Vec<VerifyCheck>,
    pub passed: usize,
    pub failed: usize,
    pub skipped: usize,
}

impl VerifyReport {
    pub fn ok(&self) -> bool {
        self.failed == 0
    }
}

/// Verify an installed program against its install.json.
///
/// - `payload_entries`: the running installer's payload (`.crimson/`
///   entries filtered out by the caller) — file-content checks compare
///   CRCs against these; `None` skips content verification.
/// - `registry`: `None` skips registry checks entirely.
/// - `desktop_dir` / `start_menu_dir`: known-folder bases; `None`
///   skips the respective shortcut checks.
pub fn verify_install(
    dir: &Path,
    cfg: &InstallerConfig,
    payload_entries: Option<&[(String, Vec<u8>)]>,
    registry: Option<&dyn RegistryStore>,
    desktop_dir: Option<&Path>,
    start_menu_dir: Option<&Path>,
) -> VerifyReport {
    let mut checks: Vec<VerifyCheck> = Vec::new();

    // Folder + record.
    if !dir.is_dir() {
        checks.push(VerifyCheck::fail(
            "install-dir",
            format!("{} does not exist", dir.display()),
        ));
        return finish(dir, checks);
    }
    checks.push(VerifyCheck::pass("install-dir", dir.display().to_string()));

    let record = fs::read_to_string(dir.join("install.json"))
        .ok()
        .and_then(|t| parse_install_json(&t));
    let Some(record) = record else {
        checks.push(VerifyCheck::fail(
            "install-json",
            "missing or unreadable install.json",
        ));
        return finish(dir, checks);
    };
    if record.program_name == cfg.program_name {
        checks.push(VerifyCheck::pass(
            "install-json",
            format!("program {}", record.program_name),
        ));
    } else {
        checks.push(VerifyCheck::fail(
            "install-json",
            format!(
                "records program '{}' but this installer is '{}'",
                record.program_name, cfg.program_name
            ),
        ));
    }
    if let Some(v) = &record.version {
        checks.push(VerifyCheck::pass("installed-version", v.clone()));
    }

    // Payload files present + content matches.
    for rel in &record.files {
        let path = dir.join(rel);
        if !path.is_file() {
            checks.push(VerifyCheck::fail("file", format!("{rel}: missing")));
            continue;
        }
        let entry = payload_entries.and_then(|es| es.iter().find(|(p, _)| p == rel));
        match entry {
            Some((_, blob)) => {
                let want = crc32(blob);
                match fs::read(&path) {
                    Ok(bytes) if crc32(&bytes) == want => {
                        checks.push(VerifyCheck::pass("file", format!("{rel}: CRC ok")));
                    }
                    _ => checks.push(VerifyCheck::fail("file", format!("{rel}: content changed"))),
                }
            }
            None => {
                checks.push(VerifyCheck::skip(
                    "file",
                    format!("{rel}: present (no payload reference to verify content)"),
                ));
            }
        }
    }

    // Uninstall.exe.
    if dir.join("Uninstall.exe").is_file() {
        checks.push(VerifyCheck::pass("uninstaller", "Uninstall.exe present"));
    } else {
        checks.push(VerifyCheck::fail("uninstaller", "Uninstall.exe missing"));
    }

    // Registry (only meaningful on Windows or with a seeded store).
    if let Some(store) = registry {
        let root = if record.scope == "system" {
            "HKLM"
        } else {
            "HKCU"
        };
        let key = uninstall_key_path(&record.program_name);
        if !store.key_exists(root, &key) {
            checks.push(VerifyCheck::fail("registry", "uninstall key missing"));
        } else {
            let display = store.get_sz(root, &key, "DisplayName");
            let uninst = store.get_sz(root, &key, "UninstallString");
            if display.as_deref() == Some(record.program_name.as_str())
                && uninst
                    .as_deref()
                    .map(|u| u.contains("Uninstall.exe"))
                    .unwrap_or(false)
            {
                checks.push(VerifyCheck::pass("registry", "uninstall key ok"));
            } else {
                checks.push(VerifyCheck::fail(
                    "registry",
                    format!(
                        "uninstall key values wrong (DisplayName={display:?}, UninstallString={uninst:?})"
                    ),
                ));
            }
        }
        if record.autostart {
            match store.get_sz(
                root,
                "Software\\Microsoft\\Windows\\CurrentVersion\\Run",
                &record.program_name,
            ) {
                Some(v) if !v.is_empty() => {
                    checks.push(VerifyCheck::pass("registry", "Run entry present"));
                }
                _ => checks.push(VerifyCheck::fail("registry", "Run entry missing")),
            }
        }
        for a in &record.associations {
            let ext_key = classes_ext_key(&a.extension);
            let pid_key = classes_progid_key(&a.prog_id);
            let ext_default = store.get_sz(root, &ext_key, "");
            if ext_default.as_deref() == Some(a.prog_id.as_str()) {
                checks.push(VerifyCheck::pass(
                    "association",
                    format!("{} -> {}", a.extension, a.prog_id),
                ));
            } else {
                checks.push(VerifyCheck::fail(
                    "association",
                    format!(
                        "{} default is {:?}, expected {}",
                        a.extension, ext_default, a.prog_id
                    ),
                ));
            }
            if store
                .get_sz(root, &format!("{ext_key}\\OpenWithProgids"), &a.prog_id)
                .is_some()
            {
                checks.push(VerifyCheck::pass(
                    "association",
                    format!("{}: OpenWithProgids entry", a.extension),
                ));
            } else {
                checks.push(VerifyCheck::fail(
                    "association",
                    format!("{}: OpenWithProgids entry missing", a.extension),
                ));
            }
            let cmd = store.get_sz(root, &format!("{pid_key}\\shell\\open\\command"), "");
            match cmd {
                Some(c) if c.contains(&record.install_dir) => {
                    checks.push(VerifyCheck::pass(
                        "association",
                        format!("{}: open command ok", a.prog_id),
                    ));
                }
                Some(c) => checks.push(VerifyCheck::fail(
                    "association",
                    format!("{}: open command changed: {c}", a.prog_id),
                )),
                None => checks.push(VerifyCheck::fail(
                    "association",
                    format!("{}: ProgId shell command missing", a.prog_id),
                )),
            }
        }
    } else if !record.associations.is_empty() || cfg_has_associations(cfg) {
        checks.push(VerifyCheck::skip(
            "registry",
            "no registry handle on this platform",
        ));
    }

    // Shortcuts.
    if record.start_menu_shortcut {
        match start_menu_dir {
            Some(base) => {
                let lnk = base
                    .join(&record.program_name)
                    .join(format!("{}.lnk", record.program_name));
                if lnk.is_file() {
                    checks.push(VerifyCheck::pass("shortcuts", lnk.display().to_string()));
                } else {
                    checks.push(VerifyCheck::fail(
                        "shortcuts",
                        format!("missing {}", lnk.display()),
                    ));
                }
            }
            None => checks.push(VerifyCheck::skip(
                "shortcuts",
                "start-menu folder unknown on this platform",
            )),
        }
    }
    if record.desktop_shortcut {
        match desktop_dir {
            Some(base) => {
                let lnk = base.join(format!("{}.lnk", record.program_name));
                if lnk.is_file() {
                    checks.push(VerifyCheck::pass("shortcuts", lnk.display().to_string()));
                } else {
                    checks.push(VerifyCheck::fail(
                        "shortcuts",
                        format!("missing {}", lnk.display()),
                    ));
                }
            }
            None => checks.push(VerifyCheck::skip(
                "shortcuts",
                "desktop folder unknown on this platform",
            )),
        }
    }

    finish(dir, checks)
}

fn cfg_has_associations(cfg: &InstallerConfig) -> bool {
    !cfg.file_associations.is_empty()
}

fn finish(dir: &Path, checks: Vec<VerifyCheck>) -> VerifyReport {
    let passed = checks.iter().filter(|c| c.ok && !c.skipped).count();
    let failed = checks.iter().filter(|c| !c.ok && !c.skipped).count();
    let skipped = checks.iter().filter(|c| c.skipped).count();
    VerifyReport {
        dir: dir.to_path_buf(),
        checks,
        passed,
        failed,
        skipped,
    }
}

/// Machine-readable report.
pub fn report_json(report: &VerifyReport) -> String {
    let mut out = String::from("{\n  \"ok\": ");
    out.push_str(if report.ok() { "true" } else { "false" });
    out.push_str(",\n  \"dir\": \"");
    out.push_str(&json_escape(&report.dir.to_string_lossy()));
    out.push_str("\",\n  \"passed\": ");
    out.push_str(&report.passed.to_string());
    out.push_str(",\n  \"failed\": ");
    out.push_str(&report.failed.to_string());
    out.push_str(",\n  \"skipped\": ");
    out.push_str(&report.skipped.to_string());
    out.push_str(",\n  \"checks\": [");
    for (i, c) in report.checks.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        out.push_str("\n    {\"name\": \"");
        out.push_str(&json_escape(&c.name));
        out.push_str("\", \"ok\": ");
        out.push_str(if c.ok { "true" } else { "false" });
        out.push_str(", \"skipped\": ");
        out.push_str(if c.skipped { "true" } else { "false" });
        out.push_str(", \"detail\": \"");
        out.push_str(&json_escape(&c.detail));
        out.push_str("\"}");
    }
    out.push_str("\n  ]\n}\n");
    out
}
