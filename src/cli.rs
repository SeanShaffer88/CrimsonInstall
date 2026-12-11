//! Command-line parsing. Full CLI parity with the GUI: every capability
//! available in the window is available from the command line.

use crate::install::InstallOptions;
use crate::Scope;
use std::path::PathBuf;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    Gui,
    Install,
    Uninstall,
    Clean,
    Extract,
    Verify,
    Help,
    Version,
    ThirdPartyNotices,
    Update,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cli {
    pub action: Action,
    pub options: InstallOptions,
    pub silent: bool,
    /// Internal: return a distinct result for a completed install with warnings.
    pub wizard_result: bool,
    /// Internal: show only the progress view in the elevated wizard child.
    pub wizard_progress: bool,
    pub json: bool,
    pub dry_run: bool,
    pub verbose: u8,
    pub launch: bool,
    /// Install over a foreign non-empty target folder.
    pub force: bool,
    /// Re-extract the payload over our own existing install (no
    /// uninstall round-trip, no downgrade guard).
    pub repair: bool,
    /// --log <path>: session log location (default: temp folder).
    pub log_path: Option<PathBuf>,
    /// --extract target directory.
    pub extract_to: Option<PathBuf>,
    /// --log-to-install-dir: also write the session log into the
    /// install folder (install.log) after a successful install.
    pub log_to_install_dir: bool,
    /// Which option flags were explicitly present (so config defaults
    /// can seed the rest): scope/desktop/start-menu/associate/autostart/tray/min.
    pub touched: std::collections::BTreeSet<&'static str>,
    /// --lang <code>: installer language, passed to post-install steps
    /// as `{lang}` (default: the Windows language when offered).
    pub lang: Option<String>,
    /// --optional all|none|<i,j>: which optional post-install steps run.
    pub optional: Option<String>,
    /// --keep-data: on uninstall/clean, leave the program's data folders
    /// (data_dirs) and its settings untouched.
    pub keep_data: bool,
    /// `update --manifest <url>`: HTTPS release manifest to check/download.
    pub update_manifest: Option<String>,
    /// `update --check-only`: report, do not download.
    pub check_only: bool,
    /// `--verify --repair-if-needed`: re-extract the payload when verify fails.
    pub repair_if_needed: bool,
    /// `--feedback "<text>"`: optional note logged with an uninstall.
    pub feedback: Option<String>,
}

impl Default for Cli {
    fn default() -> Self {
        Self {
            action: Action::Gui,
            options: InstallOptions::default(),
            silent: false,
            wizard_result: false,
            wizard_progress: false,
            json: false,
            dry_run: false,
            verbose: 0,
            launch: false,
            force: false,
            repair: false,
            log_path: None,
            extract_to: None,
            log_to_install_dir: false,
            touched: std::collections::BTreeSet::new(),
            lang: None,
            optional: None,
            keep_data: false,
            update_manifest: None,
            check_only: false,
            repair_if_needed: false,
            feedback: None,
        }
    }
}

pub fn usage() -> &'static str {
    "CrimsonInstall - reusable Windows custom installer\n\
Usage:\n\
  installer.exe                      Open the installer window\n\
  installer.exe --install [options]  Install without the window\n\
  installer.exe --uninstall          Remove the installed program\n\
  installer.exe --clean              Remove program files, shortcuts, registry and data\n\
  --keep-data             On uninstall/clean, keep the program's data folders\n\
  --components a,b        Install only these components (default: config defaults)\n\
  update --manifest <url> [--check-only]   Check/download an update (https only)\n\
  installer.exe --extract --to <dir> Portable mode: unpack the payload only (no registry/shortcuts/uninstaller)\n\
  installer.exe --verify [--dir <path>]  Check an installed program against its install.json (files, registry, shortcuts)\n\
  installer.exe pack|inspect|strip|extract   Packager mode (see docs/AI_PACKAGING.md)\n\
  installer.exe paf-tree   PortableApps.com Format tree mode (see docs/AI_PACKAGING.md)\n\
  installer.exe hash <file>...   SHA-256 sums in SHA256SUMS format\n\
Options:\n\
  --scope user|system     Install scope (default from installer.toml)\n\
  --dir <path>            Custom install directory\n\
  --desktop / --no-desktop       Create (or not) a Desktop shortcut\n\
  --start-menu / --no-start-menu Create (or not) a Start Menu shortcut\n\
  --associate / --no-associate  Register (or not) the declared file associations\n\
  --autostart             Start the program at Windows login\n\
  --tray                  Record 'run in system tray' in install.json\n\
  --minimized             Record 'start minimized to tray' in install.json\n\
  --lang <code>           Installer language: en es fr de it pt-BR ru ja ko zh-Hans (post-install {lang})\n\
  --optional all|none|<i,j>   Optional post-install steps to run (silent default: none)\n\
  --launch                Launch the program after install\n\
  --log-to-install-dir    Also write the session log into the install folder\n\
  --force                 Install over an existing folder that is not ours\n\
  --repair                Re-extract the payload over our existing install (no uninstall round-trip)\n\
  --log <path>            Write the session log here (default: temp folder)\n\
  --to <dir>              Target directory for --extract\n\
  --silent                No prompts or windows\n\
  --json                  Machine-readable result on stdout\n\
  --dry-run               Print the plan; change nothing\n\
  --verbose --debug --trace   More logging (debug=2, trace=3)\n\
  --help                  This text\n\
  --version               Version\n\
  --third-party-notices   License terms for the fonts included with Setup\n"
}

pub fn parse_args(args: &[String]) -> Result<Cli, String> {
    let mut cli = Cli::default();
    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        match a {
            "update" => cli.action = Action::Update,
            "--check-only" => cli.check_only = true,
            "--repair-if-needed" => cli.repair_if_needed = true,
            "--feedback" => {
                i += 1;
                let Some(v) = args.get(i) else {
                    return Err("--feedback needs text".to_string());
                };
                cli.feedback = Some(v.clone());
            }
            "--manifest" => {
                i += 1;
                let Some(v) = args.get(i) else {
                    return Err("--manifest needs a url".to_string());
                };
                cli.update_manifest = Some(v.clone());
            }
            "--install" => cli.action = Action::Install,
            "--uninstall" => cli.action = Action::Uninstall,
            "--clean" => cli.action = Action::Clean,
            "--keep-data" => cli.keep_data = true,
            "--components" => {
                i += 1;
                let Some(v) = args.get(i) else {
                    return Err("--components needs a comma-separated list".to_string());
                };
                cli.options.components = Some(
                    v.split(',')
                        .map(|x| x.trim().to_string())
                        .filter(|x| !x.is_empty())
                        .collect(),
                );
            }
            "--extract" => cli.action = Action::Extract,
            "--verify" => cli.action = Action::Verify,
            "--help" | "-h" | "/?" => cli.action = Action::Help,
            "--version" | "-V" => cli.action = Action::Version,
            "--third-party-notices" => cli.action = Action::ThirdPartyNotices,
            "--silent" => cli.silent = true,
            "--wizard-result" => cli.wizard_result = true,
            "--wizard-progress" => cli.wizard_progress = true,
            "--json" => cli.json = true,
            "--dry-run" => cli.dry_run = true,
            "--force" => cli.force = true,
            "--repair" => {
                cli.repair = true;
                cli.action = Action::Install;
            }
            "--verbose" => cli.verbose = cli.verbose.max(1),
            "--debug" => cli.verbose = cli.verbose.max(2),
            "--trace" => cli.verbose = cli.verbose.max(3),
            "--launch" => cli.launch = true,
            "--log-to-install-dir" => cli.log_to_install_dir = true,
            "--associate" => {
                cli.options.associate_files = true;
                cli.touched.insert("associate");
            }
            "--no-associate" => {
                cli.options.associate_files = false;
                cli.touched.insert("associate");
            }
            "--desktop" => {
                cli.options.desktop_shortcut = true;
                cli.touched.insert("desktop");
            }
            "--no-desktop" => {
                cli.options.desktop_shortcut = false;
                cli.touched.insert("desktop");
            }
            "--start-menu" => {
                cli.options.start_menu_shortcut = true;
                cli.touched.insert("start-menu");
            }
            "--no-start-menu" => {
                cli.options.start_menu_shortcut = false;
                cli.touched.insert("start-menu");
            }
            "--autostart" => {
                cli.options.autostart = true;
                cli.touched.insert("autostart");
            }
            "--tray" => {
                cli.options.run_in_tray = true;
                cli.touched.insert("tray");
            }
            "--minimized" => {
                cli.options.start_minimized = true;
                cli.touched.insert("minimized");
            }
            "--log" => {
                i += 1;
                let v = args.get(i).ok_or("--log needs a value")?;
                cli.log_path = Some(PathBuf::from(v));
            }
            "--to" => {
                i += 1;
                let v = args.get(i).ok_or("--to needs a value")?;
                cli.extract_to = Some(PathBuf::from(v));
            }
            "--scope" => {
                i += 1;
                let v = args.get(i).ok_or("--scope needs a value")?;
                cli.options.scope =
                    Scope::parse(v).ok_or_else(|| format!("bad --scope value: {v}"))?;
                cli.touched.insert("scope");
            }
            "--lang" => {
                i += 1;
                let v = args.get(i).ok_or("--lang needs a value")?;
                let code = crate::i18n::normalize(v)
                    .ok_or_else(|| format!("unsupported language: {v}"))?;
                cli.lang = Some(code.to_string());
            }
            "--optional" => {
                i += 1;
                let v = args.get(i).ok_or("--optional needs a value")?;
                cli.optional = Some(v.clone());
            }
            "--dir" => {
                i += 1;
                let v = args.get(i).ok_or("--dir needs a value")?;
                cli.options.custom_dir = Some(PathBuf::from(v));
            }
            other => return Err(format!("unknown argument: {other}")),
        }
        i += 1;
    }
    if cli.wizard_progress
        && (cli.action != Action::Install
            || !cli.wizard_result
            || !cli.silent
            || !cli.options.scope.needs_elevation()
            || cli.dry_run
            || cli.repair
            || cli.launch
            || cli.json
            || cli.log_path.is_some()
            || cli.log_to_install_dir)
    {
        return Err("invalid internal wizard progress request".into());
    }
    Ok(cli)
}

/// Internal hand-off keeps public CLI exit behavior unchanged.
pub const EXIT_WIZARD_WARNINGS: u8 = 25;
pub const EXIT_WIZARD_CANCELLED: u8 = 26;

/// Result view modes: completed, completed with warnings, or failed.
pub fn elevated_result_mode(status: Option<u32>) -> usize {
    match status {
        Some(0) => 1,
        Some(code) if code == u32::from(EXIT_WIZARD_CANCELLED) => 2,
        Some(code) if code == u32::from(EXIT_WIZARD_WARNINGS) => 3,
        _ => 0,
    }
}

/// Serialize install options back to CLI arguments. Used for the elevated
/// relaunch: the non-elevated process re-invokes itself with `runas` and
/// exactly these arguments, so a round-trip must be lossless.
pub fn options_to_args(opts: &InstallOptions) -> Vec<String> {
    let mut v = vec![
        "--install".to_string(),
        "--silent".to_string(),
        "--scope".to_string(),
        opts.scope.as_str().to_string(),
    ];
    if let Some(d) = &opts.custom_dir {
        v.push("--dir".to_string());
        v.push(d.to_string_lossy().to_string());
    }
    v.push(
        if opts.desktop_shortcut {
            "--desktop"
        } else {
            "--no-desktop"
        }
        .to_string(),
    );
    v.push(
        if opts.start_menu_shortcut {
            "--start-menu"
        } else {
            "--no-start-menu"
        }
        .to_string(),
    );
    if opts.autostart {
        v.push("--autostart".to_string());
    }
    if let Some(comps) = &opts.components {
        v.push("--components".to_string());
        v.push(comps.join(","));
    }
    if opts.run_in_tray {
        v.push("--tray".to_string());
    }
    if opts.start_minimized {
        v.push("--minimized".to_string());
    }
    v
}

/// Quote one argument for a Windows command line (for ShellExecuteW params).
pub fn quote_arg(a: &str) -> String {
    if a.is_empty() || a.contains([' ', '"', '\t']) {
        format!("\"{}\"", a.replace('"', "\\\""))
    } else {
        a.to_string()
    }
}

pub fn options_to_param_string(opts: &InstallOptions) -> String {
    options_to_args(opts)
        .iter()
        .map(|a| quote_arg(a))
        .collect::<Vec<_>>()
        .join(" ")
}

/// `hash <file>... [--json]` — SHA-256 sums in SHA256SUMS format
/// (`<hex>  <path>`), or a JSON object. A missing/unreadable file is
/// an I/O error naming the file.
pub fn run_hash_cli(args: &[String]) -> (u8, String) {
    use crate::bundle::{sha256_hex, EXIT_IO, EXIT_OK, EXIT_USAGE};
    use std::fs;

    let mut files: Vec<String> = Vec::new();
    let mut json = false;
    for a in args {
        if a == "--json" {
            json = true;
        } else if a.starts_with("--") {
            return (EXIT_USAGE, format!("hash: unknown option {a}"));
        } else {
            files.push(a.clone());
        }
    }
    if files.is_empty() {
        return (EXIT_USAGE, "hash: no input files".to_string());
    }
    let mut sums: Vec<(String, String)> = Vec::new();
    for f in &files {
        match fs::read(f) {
            Ok(bytes) => sums.push((sha256_hex(&bytes), f.clone())),
            Err(e) => return (EXIT_IO, format!("cannot read {f}: {e}")),
        }
    }
    if json {
        let mut out = String::from("{\"ok\":true,\"files\":[");
        for (i, (sum, path)) in sums.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            out.push_str(&format!(
                "{{\"path\":\"{}\",\"sha256\":\"{}\"}}",
                crate::json_escape(path),
                sum
            ));
        }
        out.push_str("]}\n");
        (EXIT_OK, out)
    } else {
        let mut out = String::new();
        for (sum, path) in &sums {
            out.push_str(&format!("{sum}  {path}\n"));
        }
        (EXIT_OK, out)
    }
}
