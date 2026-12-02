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
    Help,
    Version,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cli {
    pub action: Action,
    pub options: InstallOptions,
    pub silent: bool,
    pub json: bool,
    pub dry_run: bool,
    pub verbose: u8,
    pub launch: bool,
}

impl Default for Cli {
    fn default() -> Self {
        Self {
            action: Action::Gui,
            options: InstallOptions::default(),
            silent: false,
            json: false,
            dry_run: false,
            verbose: 0,
            launch: false,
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
Options:\n\
  --scope user|system     Install scope (default from installer.toml)\n\
  --dir <path>            Custom install directory\n\
  --desktop / --no-desktop       Create (or not) a Desktop shortcut\n\
  --start-menu / --no-start-menu Create (or not) a Start Menu shortcut\n\
  --autostart             Start the program at Windows login\n\
  --tray                  Record 'run in system tray' in install.json\n\
  --minimized             Record 'start minimized to tray' in install.json\n\
  --launch                Launch the program after install\n\
  --silent                No prompts or windows\n\
  --json                  Machine-readable result on stdout\n\
  --dry-run               Print the plan; change nothing\n\
  --verbose --debug --trace   More logging (debug=2, trace=3)\n\
  --help                  This text\n\
  --version               Version\n"
}

pub fn parse_args(args: &[String]) -> Result<Cli, String> {
    let mut cli = Cli::default();
    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        match a {
            "--install" => cli.action = Action::Install,
            "--uninstall" => cli.action = Action::Uninstall,
            "--clean" => cli.action = Action::Clean,
            "--help" | "-h" | "/?" => cli.action = Action::Help,
            "--version" | "-V" => cli.action = Action::Version,
            "--silent" => cli.silent = true,
            "--json" => cli.json = true,
            "--dry-run" => cli.dry_run = true,
            "--verbose" => cli.verbose = cli.verbose.max(1),
            "--debug" => cli.verbose = cli.verbose.max(2),
            "--trace" => cli.verbose = cli.verbose.max(3),
            "--launch" => cli.launch = true,
            "--desktop" => cli.options.desktop_shortcut = true,
            "--no-desktop" => cli.options.desktop_shortcut = false,
            "--start-menu" => cli.options.start_menu_shortcut = true,
            "--no-start-menu" => cli.options.start_menu_shortcut = false,
            "--autostart" => cli.options.autostart = true,
            "--tray" => cli.options.run_in_tray = true,
            "--minimized" => cli.options.start_minimized = true,
            "--scope" => {
                i += 1;
                let v = args.get(i).ok_or("--scope needs a value")?;
                cli.options.scope =
                    Scope::parse(v).ok_or_else(|| format!("bad --scope value: {v}"))?;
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
    Ok(cli)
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
