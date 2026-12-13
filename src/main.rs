#![cfg_attr(windows, windows_subsystem = "windows")]
#![cfg_attr(
    not(windows),
    allow(dead_code, unused_variables, clippy::unnecessary_literal_unwrap)
)]
//! CrimsonInstall binary: CLI dispatch (all platforms) + Win32 GUI (Windows).
//! The GUI is a thin surface over the operations in `install.rs`.

#[cfg(windows)]
mod setup_fonts;
#[cfg(windows)]
mod setup_layout;

use crimsoninstall::cli::{self, Action, Cli};
use crimsoninstall::config;
use crimsoninstall::install::{perform_uninstall, InstallLog, InstallOptions};
use std::path::PathBuf;
use std::process::ExitCode;

fn base_dirs() -> (PathBuf, PathBuf) {
    let local = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("LocalAppData"));
    let pf = std::env::var_os("ProgramFiles")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("C:\\Program Files"));
    (local, pf)
}

fn self_exe() -> PathBuf {
    std::env::current_exe().unwrap_or_else(|_| PathBuf::from("crimsoninstall.exe"))
}

/// A copied uninstaller belongs to its own directory. If its record is
/// missing, refuse there instead of falling back to another installation.
fn self_install_dir() -> Option<PathBuf> {
    copied_uninstaller_dir(&self_exe())
}

fn copied_uninstaller_dir(exe: &std::path::Path) -> Option<PathBuf> {
    exe.file_name()?
        .eq_ignore_ascii_case("Uninstall.exe")
        .then(|| exe.parent().map(std::path::Path::to_path_buf))
        .flatten()
}

#[test]
fn copied_uninstaller_stays_in_its_own_directory_even_without_a_record() {
    let directory = std::path::Path::new("isolated-install");
    assert_eq!(
        copied_uninstaller_dir(&directory.join("Uninstall.exe")).as_deref(),
        Some(directory)
    );
    assert!(copied_uninstaller_dir(&directory.join("Setup.exe")).is_none());
}

fn session_log_path(cli: &Cli, cfg: &crimsoninstall::InstallerConfig) -> PathBuf {
    cli.log_path
        .clone()
        .unwrap_or_else(|| std::env::temp_dir().join(format!("{}-install.log", cfg.program_name)))
}

/// Seed options from the config's `default_*` keys, then overlay the
/// flags the user explicitly passed (tracked in `cli.touched`).
fn effective_options(cli: &Cli, cfg: &crimsoninstall::InstallerConfig) -> InstallOptions {
    let mut opts = InstallOptions::from_config(cfg);
    if cli.touched.contains("scope") {
        opts.scope = cli.options.scope;
    }
    if cli.touched.contains("desktop") {
        opts.desktop_shortcut = cli.options.desktop_shortcut;
    }
    if cli.touched.contains("start-menu") {
        opts.start_menu_shortcut = cli.options.start_menu_shortcut;
    }
    if cli.touched.contains("associate") {
        opts.associate_files = cli.options.associate_files;
    }
    if cli.touched.contains("autostart") {
        opts.autostart = cli.options.autostart;
    }
    if cli.touched.contains("tray") {
        opts.run_in_tray = cli.options.run_in_tray;
    }
    if cli.touched.contains("minimized") {
        opts.start_minimized = cli.options.start_minimized;
    }
    opts.custom_dir = cli.options.custom_dir.clone();
    opts
}

/// The installer language: `--lang`, else the Windows language when the
/// installer offers it, else the first offered language (else English).
fn initial_lang(cfg: &crimsoninstall::InstallerConfig, requested: Option<&str>) -> String {
    if let Some(l) = requested {
        return l.to_string();
    }
    #[cfg(windows)]
    let system = crimsoninstall::win::system_language();
    #[cfg(not(windows))]
    let system: Option<&str> = None;
    if cfg.languages.is_empty() {
        return system.unwrap_or("en").to_string();
    }
    crimsoninstall::i18n::pick_initial(&cfg.languages, system)
}

/// The language recorded in an install folder's install.json, if any.
fn recorded_language(dir: &std::path::Path) -> Option<String> {
    std::fs::read_to_string(dir.join("install.json"))
        .ok()
        .and_then(|t| crimsoninstall::parse_install_json(&t))
        .and_then(|r| r.language)
        .and_then(|l| crimsoninstall::i18n::normalize(&l).map(str::to_string))
}

/// Close copies of the program running from `dir` (when the config asks
/// for it). Err names what is still running.
#[cfg(windows)]
fn stop_running_copies(
    cfg: &crimsoninstall::InstallerConfig,
    dir: &std::path::Path,
    log: &mut InstallLog,
) -> Result<(), String> {
    if !cfg.close_running {
        return Ok(());
    }
    let pids = crimsoninstall::win::processes_in_dir(dir);
    if pids.is_empty() {
        return Ok(());
    }
    log.line(&format!(
        "closing {} running process(es) from {}",
        pids.len(),
        dir.display()
    ));
    let left = crimsoninstall::win::close_processes(&pids, 5000);
    if left.is_empty() {
        Ok(())
    } else {
        let m = format!(
            "{} is still running from {} (process {:?})",
            cfg.program_name,
            dir.display(),
            left
        );
        log.line(&m);
        Err(m)
    }
}

/// The program's data folders that exist right now.
fn existing_data_dirs(cfg: &crimsoninstall::InstallerConfig) -> Vec<PathBuf> {
    cfg.data_dir_paths(&crimsoninstall::install::process_env)
        .into_iter()
        .filter(|d| d.exists())
        .collect()
}

/// "12.3 MB"-style size for prompts.
fn human_size(bytes: u64) -> String {
    let mb = bytes as f64 / (1024.0 * 1024.0);
    if mb >= 1.0 {
        format!("{mb:.1} MB")
    } else {
        format!("{} KB", bytes.div_ceil(1024))
    }
}

/// Extra relaunch arguments that carry the language and the optional
/// post-install choice into the elevated process.
fn post_install_args(lang: &str, chosen: &[bool], components: &[String]) -> String {
    let mut s = format!(
        " --lang {} --optional {}",
        lang,
        crimsoninstall::install::post_install_spec(chosen)
    );
    if !components.is_empty() {
        s.push_str(" --components ");
        s.push_str(&components.join(","));
    }
    s
}

/// Is Windows high-contrast mode on?
#[cfg(windows)]
fn high_contrast() -> bool {
    use windows_sys::Win32::UI::Accessibility::HIGHCONTRASTW as HIGHCONTRAST;
    use windows_sys::Win32::UI::WindowsAndMessaging::{SystemParametersInfoW, SPI_GETHIGHCONTRAST};
    unsafe {
        let mut hc: HIGHCONTRAST = std::mem::zeroed();
        hc.cbSize = std::mem::size_of::<HIGHCONTRAST>() as u32;
        if SystemParametersInfoW(
            SPI_GETHIGHCONTRAST,
            0,
            &mut hc as *mut HIGHCONTRAST as *mut _,
            0,
        ) == 0
        {
            return false;
        }
        hc.dwFlags & 0x1 != 0 // HCF_HIGHCONTRASTON
    }
}

#[cfg(not(windows))]
fn high_contrast() -> bool {
    false
}

fn run_cli(cli: &Cli) -> ExitCode {
    let cfg = config::active().cfg.clone();
    let (local, pf) = base_dirs();
    let opts: InstallOptions = effective_options(cli, &cfg);
    match cli.action {
        Action::Help => {
            println!("{}", cli::usage());
            ExitCode::SUCCESS
        }
        Action::ThirdPartyNotices => {
            println!(
                "{}\n{}",
                include_str!("../assets/setup-fonts/Barlow-OFL.txt"),
                include_str!("../assets/setup-fonts/SourceSans3-OFL.md")
            );
            ExitCode::SUCCESS
        }
        Action::Version => {
            println!("crimsoninstall {}", env!("CARGO_PKG_VERSION"));
            ExitCode::SUCCESS
        }
        Action::Update => {
            let Some(url) = cli.update_manifest.clone() else {
                eprintln!("update: --manifest <https url> is required");
                return ExitCode::FAILURE;
            };
            let current = &cfg.version;
            if cli.check_only {
                match crimsoninstall::update::fetch_https(&url) {
                    Ok(body) => {
                        let text = String::from_utf8_lossy(&body);
                        match crimsoninstall::update::parse_update_manifest(&text) {
                            Ok(m) => {
                                let d = crimsoninstall::update::check_update(current, &m);
                                if cli.json {
                                    println!(
                                        "{{\"decision\": \"{}\", \"latest\": \"{}\"}}",
                                        format!("{d:?}").to_lowercase(),
                                        crimsoninstall::json_escape(&m.version)
                                    );
                                } else {
                                    println!("{d:?} — latest {}", m.version);
                                }
                                ExitCode::SUCCESS
                            }
                            Err(e) => {
                                eprintln!("update: {e}");
                                ExitCode::FAILURE
                            }
                        }
                    }
                    Err(e) => {
                        eprintln!("update: fetch failed: {e}");
                        ExitCode::FAILURE
                    }
                }
            } else {
                let dest = std::env::temp_dir();
                match crimsoninstall::update::fetch_update(
                    current,
                    &url,
                    &dest,
                    &crimsoninstall::update::fetch_https,
                ) {
                    Ok((d, Some(path))) => {
                        println!(
                            "downloaded update to {} — run it to upgrade",
                            path.display()
                        );
                        let _ = d;
                        ExitCode::SUCCESS
                    }
                    Ok((d, None)) => {
                        println!("{d:?}");
                        ExitCode::SUCCESS
                    }
                    Err(e) => {
                        eprintln!("update: {e}");
                        ExitCode::FAILURE
                    }
                }
            }
        }
        Action::Install => {
            let lang = initial_lang(&cfg, cli.lang.as_deref());
            let chosen = match crimsoninstall::install::post_install_selection(
                &cfg,
                cli.optional.as_deref(),
                cli.silent,
            ) {
                Ok(c) => c,
                Err(e) => {
                    eprintln!("{e}");
                    return ExitCode::from(2);
                }
            };
            // Minimum Windows build gate (installer.toml).
            #[cfg(windows)]
            {
                if cfg.min_windows_build > 0 {
                    let build = crimsoninstall::win::windows_build();
                    if build > 0 && build < cfg.min_windows_build {
                        eprintln!(
                            "this program needs Windows build {} or newer (this machine: {})",
                            cfg.min_windows_build, build
                        );
                        return ExitCode::FAILURE;
                    }
                }
                if cli.wizard_progress && !crimsoninstall::win::is_elevated() {
                    return ExitCode::FAILURE;
                }
                // Check the original Windows account before asking a different
                // administrator to install. The engine checks again before writing.
                let dir = crimsoninstall::resolve_install_dir(
                    opts.scope,
                    cfg.dir_name(),
                    &local,
                    &pf,
                    opts.custom_dir.as_deref(),
                );
                let installs = crimsoninstall::install_scope::detect(
                    &cfg,
                    &local,
                    &pf,
                    Some(&crimsoninstall::win::WinRegistry),
                    Some(&dir),
                );
                if let Some(reason) = crimsoninstall::install_scope::check(
                    &cfg,
                    &installs,
                    Some(&crimsoninstall::win::WinRegistry),
                    opts.scope,
                    &dir,
                )
                .refusal()
                {
                    if cli.json {
                        println!(
                            "{{\"ok\":false,\"error\":\"{}\"}}",
                            crimsoninstall::json_escape(reason)
                        );
                    } else {
                        eprintln!("install failed: {reason}");
                    }
                    return ExitCode::FAILURE;
                }
                if opts.scope.needs_elevation()
                    && !cli.dry_run
                    && !crimsoninstall::win::is_elevated()
                {
                    let params = crimsoninstall::cli::options_to_param_string(&opts)
                        + &post_install_args(&lang, &chosen, &[]);
                    if crimsoninstall::win::relaunch_elevated(&params) {
                        return ExitCode::SUCCESS;
                    }
                    eprintln!("elevation was declined or failed");
                    return ExitCode::FAILURE;
                }
            }
            let log_path = session_log_path(cli, &cfg);
            let mut log = InstallLog::new(Some(log_path.clone()));
            // Disk space: measured on Windows against the resolved dir.
            #[cfg(windows)]
            let free_space = {
                let dir_preview = crimsoninstall::resolve_install_dir(
                    opts.scope,
                    cfg.dir_name(),
                    &local,
                    &pf,
                    opts.custom_dir.as_deref(),
                );
                crimsoninstall::win::free_space(&dir_preview)
            };
            #[cfg(not(windows))]
            let free_space: Option<u64> = None;
            let verbose = cli.verbose;
            let mut progress = move |info: &crimsoninstall::install::ProgressInfo| {
                if verbose >= 1 {
                    println!("{}", info.describe());
                }
            };
            let ctx = crimsoninstall::install::InstallCtx {
                dry_run: cli.dry_run,
                force: cli.force,
                repair: cli.repair,
                progress: Some(&mut progress),
                free_space,
                language: Some(lang.clone()),
                ..Default::default()
            };
            #[cfg(windows)]
            if !cli.dry_run {
                let dir_now = crimsoninstall::resolve_install_dir(
                    opts.scope,
                    cfg.dir_name(),
                    &local,
                    &pf,
                    opts.custom_dir.as_deref(),
                );
                if let Err(e) = stop_running_copies(&cfg, &dir_now, &mut log) {
                    if cli.json {
                        println!(
                            "{{\"ok\":false,\"error\":\"{}\"}}",
                            crimsoninstall::json_escape(&e)
                        );
                    } else {
                        eprintln!("install failed: {e}");
                    }
                    return ExitCode::FAILURE;
                }
                if cli.wizard_progress {
                    return gui::run_elevated(gui::ElevatedWork {
                        opts,
                        dir: dir_now,
                        force: cli.force,
                        chosen,
                        lang,
                        log_path,
                    });
                }
            }
            match crimsoninstall::install::perform_install_full(
                &cfg,
                &opts,
                &config::active().payload,
                &local,
                &pf,
                &self_exe(),
                ctx,
                &mut log,
            ) {
                Ok(report) => {
                    if cli.dry_run {
                        // Dry-run prints the whole plan and changes nothing.
                        if cli.json {
                            let plan_json = report
                                .plan
                                .as_ref()
                                .map(crimsoninstall::install_plan_json)
                                .unwrap_or_else(|| "{}".to_string());
                            println!("{{\"ok\":true,\"dry_run\":true,\"plan\":{plan_json}}}");
                        } else if !cli.silent {
                            println!(
                                "Dry run: would install {} to {} ({} files, {} bytes)",
                                cfg.program_name,
                                report.install_dir.display(),
                                report.files_written.len(),
                                report.plan.as_ref().map(|p| p.total_bytes).unwrap_or(0)
                            );
                            for w in &report.warnings {
                                println!("warning: {w}");
                            }
                        }
                        return ExitCode::SUCCESS;
                    }
                    let step_failures = crimsoninstall::install::run_post_install(
                        &cfg,
                        &report.install_dir,
                        &lang,
                        &chosen,
                        &crimsoninstall::install::process_env,
                        &|p: &std::path::Path| p.is_file(),
                        &mut crimsoninstall::install::spawn_program,
                        &mut log,
                    );
                    if !cli.json && !cli.silent {
                        for f in &step_failures {
                            println!("warning: {f}");
                        }
                    }
                    if cli.json {
                        println!(
                            "{{\"ok\":true,\"install_dir\":\"{}\",\"files\":{},\"dry_run\":{},\"language\":\"{}\",\"post_install_failures\":{}}}",
                            report.install_dir.to_string_lossy().replace('\\', "\\\\"),
                            report.files_written.len(),
                            report.dry_run,
                            lang,
                            step_failures.len()
                        );
                    } else if !cli.silent {
                        if cli.repair {
                            println!(
                                "Repaired {} to {}",
                                cfg.program_name,
                                report.install_dir.display()
                            );
                        } else {
                            if let Some(prior) = &report.prior_version {
                                println!(
                                    "Upgraded {} from {prior} to {}",
                                    cfg.program_name, cfg.version
                                );
                            }
                            println!(
                                "Installed {} to {}",
                                cfg.program_name,
                                report.install_dir.display()
                            );
                        }
                        for w in &report.warnings {
                            println!("warning: {w}");
                        }
                    }
                    if cli.log_to_install_dir && !cli.dry_run {
                        match crimsoninstall::install::copy_log_to_install_dir(
                            &log,
                            &report.install_dir,
                        ) {
                            Ok(dest) => {
                                if !cli.silent {
                                    println!("Log written to {}", dest.display());
                                }
                            }
                            Err(e) => eprintln!("warning: could not write install.log: {e}"),
                        }
                    }
                    if cli.launch && !cli.dry_run {
                        let target = report.install_dir.join(&cfg.exe_name);
                        #[cfg(windows)]
                        {
                            crimsoninstall::win::shell_execute("open", &target, "");
                        }
                        #[cfg(not(windows))]
                        {
                            let _ = target;
                        }
                    }
                    if cli.wizard_result && !step_failures.is_empty() {
                        ExitCode::from(cli::EXIT_WIZARD_WARNINGS)
                    } else {
                        ExitCode::SUCCESS
                    }
                }
                Err(e) => {
                    log.line(&format!("install failed: {e}"));
                    if cli.json {
                        println!(
                            "{{\"ok\":false,\"error\":\"{}\"}}",
                            crimsoninstall::json_escape(&e.to_string())
                        );
                    } else {
                        eprintln!("install failed: {e}");
                    }
                    ExitCode::FAILURE
                }
            }
        }
        Action::Uninstall | Action::Clean => {
            let mut opts2 = opts.clone();
            if let Some(fb) = &cli.feedback {
                let mut flog = crimsoninstall::install::InstallLog::new(cli.log_path.clone());
                flog.line(&format!("uninstall feedback: {fb}"));
            }
            if let Some(dir) = self_install_dir() {
                opts2.custom_dir = Some(dir);
            }
            if cli.dry_run {
                // Print exactly what WOULD be removed; touch nothing.
                let plan = crimsoninstall::install::uninstall_plan(
                    &cfg,
                    opts2.scope,
                    &local,
                    &pf,
                    opts2.custom_dir.as_deref(),
                );
                if cli.json {
                    println!(
                        "{{\"ok\":true,\"dry_run\":true,\"uninstall\":{}}}",
                        crimsoninstall::uninstall_plan_json(&plan)
                    );
                } else {
                    print!("{}", crimsoninstall::uninstall_plan_text(&plan));
                }
                return ExitCode::SUCCESS;
            }
            let log_path = session_log_path(cli, &cfg);
            let mut log = InstallLog::new(Some(log_path));
            let plan = crimsoninstall::install::uninstall_plan(
                &cfg,
                opts2.scope,
                &local,
                &pf,
                opts2.custom_dir.as_deref(),
            );
            if !plan.has_record {
                let error = "Cannot verify the installed files. Use Setup to repair the installation before you remove it.";
                if cli.json {
                    println!("{{\"ok\":false,\"error\":\"{error}\"}}");
                } else {
                    eprintln!("{error}");
                }
                return ExitCode::FAILURE;
            }
            let plan_dir = plan.install_dir;
            #[cfg(windows)]
            if let Err(e) = stop_running_copies(&cfg, &plan_dir, &mut log) {
                eprintln!("uninstall failed: {e}");
                return ExitCode::FAILURE;
            }
            // `--clean` removes the program's data folders too; an
            // interactive `--uninstall` (Apps & Features) asks.
            let data = existing_data_dirs(&cfg);
            #[allow(unused_mut)]
            let mut remove_data = cli.action == Action::Clean && !cli.keep_data;
            #[cfg(windows)]
            if !remove_data && !cli.keep_data && !data.is_empty() && !cli.silent && !cli.json {
                let lang = recorded_language(&plan_dir).unwrap_or_else(|| initial_lang(&cfg, None));
                remove_data = gui::ask_remove_data(&cfg, &lang, &data);
            }
            match perform_uninstall(
                &cfg,
                opts2.scope,
                &local,
                &pf,
                opts2.custom_dir.as_deref(),
                cli.dry_run,
                &mut log,
            ) {
                Ok(dir) => {
                    for f in cfg.uninstall_remove_paths(&crimsoninstall::install::process_env) {
                        if f.is_file() && std::fs::remove_file(&f).is_ok() {
                            log.line(&format!("removed {}", f.display()));
                        }
                    }
                    if remove_data {
                        for f in crimsoninstall::install::remove_data_dirs(&data, &mut log) {
                            eprintln!("warning: {f}");
                        }
                    }
                    if cli.json {
                        println!(
                            "{{\"ok\":true,\"removed\":\"{}\"}}",
                            dir.to_string_lossy().replace('\\', "\\\\")
                        );
                    } else if !cli.silent {
                        println!("Removed {}", dir.display());
                    }
                    ExitCode::SUCCESS
                }
                Err(e) => {
                    eprintln!("uninstall failed: {e}");
                    ExitCode::FAILURE
                }
            }
        }
        Action::Extract => {
            // Portable mode: payload only — no registry, no shortcuts,
            // no uninstaller, no install.json.
            let to = cli
                .extract_to
                .clone()
                .unwrap_or_else(|| PathBuf::from(format!("{}-portable", cfg.program_name)));
            match crimsoninstall::install::extract_payload(&config::active().payload, &to, false) {
                Ok(files) => {
                    if cli.json {
                        println!(
                            "{{\"ok\":true,\"extracted_to\":\"{}\",\"files\":{}}}",
                            to.to_string_lossy().replace('\\', "\\\\"),
                            files.len()
                        );
                    } else if !cli.silent {
                        println!(
                            "Extracted {} files of {} to {}",
                            files.len(),
                            cfg.program_name,
                            to.display()
                        );
                    }
                    ExitCode::SUCCESS
                }
                Err(e) => {
                    eprintln!("extract failed: {e}");
                    ExitCode::FAILURE
                }
            }
        }
        Action::Verify => {
            let dir = opts.custom_dir.clone().unwrap_or_else(|| {
                crimsoninstall::resolve_install_dir(opts.scope, cfg.dir_name(), &local, &pf, None)
            });
            let entries = crimsoninstall::unpack_archive(&config::active().payload)
                .ok()
                .map(|e| {
                    e.into_iter()
                        .filter(|(p, _)| !p.starts_with(".crimson/"))
                        .collect::<Vec<_>>()
                });
            let registry = crimsoninstall::install::platform::registry_store();
            #[cfg(windows)]
            let (desktop, start_menu) = (
                crimsoninstall::win::known_folder_path(crimsoninstall::win::FOLDERID_DESKTOP),
                if opts.scope == crimsoninstall::Scope::System {
                    crimsoninstall::win::known_folder_path(
                        crimsoninstall::win::FOLDERID_COMMON_PROGRAMS,
                    )
                } else {
                    crimsoninstall::win::known_folder_path(crimsoninstall::win::FOLDERID_PROGRAMS)
                },
            );
            #[cfg(not(windows))]
            let (desktop, start_menu): (Option<PathBuf>, Option<PathBuf>) = (None, None);
            let report = crimsoninstall::verify::verify_install(
                &dir,
                &cfg,
                entries.as_deref(),
                registry.as_deref(),
                desktop.as_deref(),
                start_menu.as_deref(),
            );
            if cli.json {
                println!("{}", crimsoninstall::verify::report_json(&report));
            } else {
                for c in &report.checks {
                    let mark = if c.skipped {
                        "SKIP"
                    } else if c.ok {
                        "PASS"
                    } else {
                        "FAIL"
                    };
                    println!("{mark} {}: {}", c.name, c.detail);
                }
                println!(
                    "{} passed, {} failed, {} skipped",
                    report.passed, report.failed, report.skipped
                );
            }
            if report.failed > 0 && cli.repair_if_needed && !cli.dry_run {
                println!("repairing {} (re-extracting payload)", dir.display());
                let mut log = crimsoninstall::install::InstallLog::new(cli.log_path.clone());
                let mut repair_opts = opts.clone();
                repair_opts.custom_dir = Some(dir.clone());
                let res = crimsoninstall::install::perform_install_full(
                    &cfg,
                    &repair_opts,
                    &config::active().payload,
                    &local,
                    &pf,
                    &std::env::current_exe()
                        .unwrap_or_else(|_| PathBuf::from("crimsoninstall.exe")),
                    crimsoninstall::install::InstallCtx {
                        dry_run: false,
                        force: true,
                        repair: true,
                        ..Default::default()
                    },
                    &mut log,
                );
                match res {
                    Ok(_) => {
                        let report2 = crimsoninstall::verify::verify_install(
                            &dir,
                            &cfg,
                            entries.as_deref(),
                            registry.as_deref(),
                            desktop.as_deref(),
                            start_menu.as_deref(),
                        );
                        println!(
                            "after repair: {} passed, {} failed",
                            report2.passed, report2.failed
                        );
                        return if report2.failed > 0 {
                            ExitCode::FAILURE
                        } else {
                            ExitCode::SUCCESS
                        };
                    }
                    Err(e) => {
                        eprintln!("repair failed: {e}");
                        return ExitCode::FAILURE;
                    }
                }
            }
            if report.failed > 0 {
                ExitCode::FAILURE
            } else {
                ExitCode::SUCCESS
            }
        }
        Action::Gui => ExitCode::SUCCESS,
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    // Packager mode (v0.2.0): pack / inspect / strip / extract subcommands.
    if matches!(
        args.first().map(|s| s.as_str()),
        Some("pack") | Some("inspect") | Some("strip") | Some("extract")
    ) {
        let (code, out) = crimsoninstall::bundle::run_bundle_cli(&args);
        if code == crimsoninstall::bundle::EXIT_OK {
            println!("{out}");
        } else {
            eprintln!("{out}");
        }
        return ExitCode::from(code);
    }
    // PAF tree mode: PortableApps.com Format directory generation.
    if args.first().map(|s| s.as_str()) == Some("paf-tree") {
        let (code, out) = crimsoninstall::paf::run_paf_cli(&args);
        if code == crimsoninstall::bundle::EXIT_OK {
            println!("{out}");
        } else {
            eprintln!("{out}");
        }
        return ExitCode::from(code);
    }
    // Hash mode: SHA-256 sums for arbitrary files.
    if args.first().map(|s| s.as_str()) == Some("hash") {
        let (code, out) = crimsoninstall::cli::run_hash_cli(&args[1..]);
        if code == crimsoninstall::bundle::EXIT_OK {
            print!("{out}");
        } else {
            eprintln!("{out}");
        }
        return ExitCode::from(code);
    }
    // Running as Uninstall.exe with no arguments: confirm + uninstall (GUI
    // prompt on Windows, plain CLI behaviour elsewhere).
    if args.is_empty()
        && self_exe()
            .file_name()
            .map(|n| n.eq_ignore_ascii_case("Uninstall.exe"))
            .unwrap_or(false)
    {
        #[cfg(windows)]
        {
            if let Some(remove_data) = gui::confirm_uninstall() {
                let c = Cli {
                    action: if remove_data {
                        Action::Clean
                    } else {
                        Action::Uninstall
                    },
                    silent: true,
                    ..Cli::default()
                };
                return run_cli(&c);
            }
            return ExitCode::SUCCESS;
        }
        #[cfg(not(windows))]
        {
            let c = Cli {
                action: Action::Uninstall,
                ..Cli::default()
            };
            return run_cli(&c);
        }
    }
    let parsed = match cli::parse_args(&args) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("{e}\n{}", cli::usage());
            return ExitCode::FAILURE;
        }
    };
    if parsed.action == Action::Gui {
        #[cfg(windows)]
        {
            return gui::run();
        }
        #[cfg(not(windows))]
        {
            println!("{}", cli::usage());
            return ExitCode::SUCCESS;
        }
    }
    #[cfg(not(windows))]
    if parsed.wizard_progress {
        return ExitCode::FAILURE;
    }
    run_cli(&parsed)
}

#[cfg(windows)]
mod gui {
    use super::setup_layout::{self, scale, BASE_DPI};
    use super::*;
    use crimsoninstall::i18n;
    use crimsoninstall::install_scope::{self, ExistingInstall, Selection};
    use crimsoninstall::win;
    use crimsoninstall::Scope;
    use std::ffi::c_void;
    use windows_sys::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
    use windows_sys::Win32::Graphics::Gdi::{
        CreatePen, CreateSolidBrush, DeleteObject, DrawFocusRect, DrawTextW, Ellipse, FillRect,
        FrameRect, GetSysColor, GetSysColorBrush, InflateRect, InvalidateRect, LineTo, MoveToEx,
        Rectangle, SelectObject, SetBkColor, SetBkMode, SetTextColor, UpdateWindow, DT_CENTER,
        DT_LEFT, DT_SINGLELINE, DT_VCENTER, HBRUSH, HDC, HFONT, HGDIOBJ, PS_SOLID, TRANSPARENT,
    };
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::Controls::{
        InitCommonControlsEx, SetWindowTheme, BST_CHECKED, BST_UNCHECKED, CDDS_PREPAINT,
        CDIS_DISABLED, CDIS_FOCUS, CDRF_DODEFAULT, CDRF_SKIPDEFAULT, DRAWITEMSTRUCT,
        EM_GETFIRSTVISIBLELINE, EM_GETSEL, EM_LINESCROLL, EM_SCROLLCARET, EM_SETSEL,
        ICC_PROGRESS_CLASS, INITCOMMONCONTROLSEX, NMCUSTOMDRAW, NMHDR, NM_CUSTOMDRAW, ODS_FOCUS,
        PBM_SETBARCOLOR, PBM_SETBKCOLOR, PBM_SETMARQUEE, PBM_SETPOS, PBS_MARQUEE, PBS_SMOOTH,
        PROGRESS_CLASSW,
    };
    use windows_sys::Win32::UI::HiDpi::{
        GetDpiForWindow, SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
    };
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{EnableWindow, GetFocus, SetFocus};
    use windows_sys::Win32::UI::Shell::{SHBrowseForFolderW, SHGetPathFromIDListW, BROWSEINFOW};
    use windows_sys::Win32::UI::WindowsAndMessaging::*;

    const BG: u32 = 0x001E1A1A; // COLORREF 0x00BBGGRR for #1A1A1E
    const CRIMSON: u32 = 0x00221B95; // COLORREF 0x00BBGGRR for #951B22
    const CRIMSON_SHADE: u32 = 0x00120D4B; // #4B0D12, flat lower lip
    const WHITE: u32 = 0x00FFFFFF;
    const GRAY: u32 = 0x00B8B3AD;
    const SURFACE: u32 = 0x002E2A2A; // #2A2A2E, plain-button fill
    const WM_APP_PROGRESS: u32 = WM_APP + 10;
    const WM_APP_DONE: u32 = WM_APP + 11;
    /// A named, unmeasured stage has started.
    const WM_APP_STAGE: u32 = WM_APP + 12;
    const WM_APP_ELEVATED_DONE: u32 = WM_APP + 13;

    /// Check boxes and radio buttons are real BS_CHECKBOX / BS_RADIOBUTTON
    /// controls (not the AUTO kinds: State holds the value and mirrors it
    /// with BM_SETCHECK), painted through NM_CUSTOMDRAW. Owner-draw push
    /// buttons were reported to screen readers as plain buttons with no
    /// checked state.
    const CHOICE_CHECKBOX: u32 = BS_CHECKBOX as u32 | WS_TABSTOP;
    /// DM_GETDEFID reply marker (DC_HASDEFID).
    const DC_HASDEFID: usize = 0x534B;
    const SS_CENTER: u32 = 0x0001;
    const SS_NOPREFIX: u32 = 0x0080;
    const SS_ENDELLIPSIS: u32 = 0x4000;
    const ID_CONTINUE: i32 = 100;
    const ID_SCOPE_NOTE: i32 = 298;
    const ID_SCOPE_SUMMARY: i32 = 299;
    const ID_RADIO_USER: i32 = 200;
    const ID_RADIO_SYSTEM: i32 = 201;
    const ID_EDIT_PATH: i32 = 202;
    const ID_BROWSE: i32 = 203;
    const ID_CHK_DESKTOP: i32 = 204;
    const ID_CHK_STARTMENU: i32 = 205;
    const ID_CHK_AUTOSTART: i32 = 206;
    const ID_CHK_TRAY: i32 = 207;
    const ID_CHK_MINIMIZED: i32 = 208;
    const ID_INSTALL: i32 = 209;
    const ID_BACK: i32 = 210;
    const ID_PROGRESS: i32 = 300;
    const ID_STATUS: i32 = 301;
    const ID_DONE: i32 = 302;
    const ID_LAUNCH: i32 = 303;
    const ID_HEADER: i32 = 400;
    const ID_TITLE: i32 = 401;
    const ID_TAGLINE: i32 = 402;
    const ID_HEADING2: i32 = 403;
    const ID_VERSION: i32 = 404;
    // v0.3.0 views + actions.
    const ID_READ_HERE: i32 = 102;
    const ID_LIC_EDIT: i32 = 110;
    const ID_LIC_BACK: i32 = 111;
    const ID_LIC_HEADING: i32 = 112;
    const ID_DETAIL: i32 = 304;
    const ID_CANCEL: i32 = 305;
    const ID_OPEN_FOLDER: i32 = 306;
    const ID_VIEW_LOG: i32 = 307;
    const ID_COPY_LOG: i32 = 308;
    const ID_DETAILS: i32 = 309;
    const ID_TRANSCRIPT: i32 = 310;
    const DETAILS_TIMER: usize = 1;
    const TRANSCRIPT_LINES: usize = 160;

    #[derive(Default)]
    struct Transcript {
        lines: std::collections::VecDeque<String>,
        discarded: usize,
    }

    impl Transcript {
        fn add(&mut self, line: &str) {
            if self.lines.len() == TRANSCRIPT_LINES {
                if let Some(oldest) = self.lines.pop_front() {
                    self.discarded += oldest.encode_utf16().count() + 2;
                }
            }
            self.lines.push_back(
                line.chars()
                    .take(420)
                    .map(|c| if c.is_control() { ' ' } else { c })
                    .collect(),
            );
        }

        fn snapshot(&self) -> String {
            self.lines
                .iter()
                .map(String::as_str)
                .collect::<Vec<_>>()
                .join("\r\n")
        }
    }

    #[cfg(test)]
    #[test]
    fn transcript_remains_bounded_and_preserves_copyable_lines() {
        let mut log = Transcript::default();
        log.add("old 🧊");
        for n in 0..TRANSCRIPT_LINES {
            log.add(&format!("line\0\n{n}"));
        }
        assert_eq!(log.discarded, "old 🧊".encode_utf16().count() + 2);
        assert_eq!(log.lines.len(), TRANSCRIPT_LINES);
        let rendered = log.snapshot();
        assert!(rendered.starts_with("line  0\r\nline  1"));
        assert!(rendered.ends_with(&format!("line  {}", TRANSCRIPT_LINES - 1)));
        assert!(!rendered.contains('\0'));
        log.add(&"x".repeat(1000));
        assert_eq!(log.lines.back().unwrap().len(), 420);
    }

    const ID_ASSOC: i32 = 211;
    const ID_VERBS: i32 = 212;
    const ID_WARN_TEXT: i32 = 500;
    const ID_WARN_OVERWRITE: i32 = 501;
    const ID_WARN_ABORT: i32 = 502;
    // v0.9.0: language picker + optional post-install checkboxes.
    const ID_LANG: i32 = 103;
    const ID_LANG_MENU: i32 = 600;
    const ID_POST_BASE: i32 = 220;
    const ID_POST_LAST: i32 = 224;
    const ID_COMP_BASE: i32 = 230;
    const ID_COMP_LAST: i32 = 234;

    struct State {
        view1: Vec<HWND>,
        view2: Vec<HWND>,
        view3: Vec<HWND>,
        view_l: Vec<HWND>,
        view_w: Vec<HWND>,
        bg_brush: HBRUSH,
        crimson_brush: HBRUSH,
        crimson_shade: HBRUSH,
        surface_brush: HBRUSH,
        border_brush: HBRUSH,
        fonts: super::setup_fonts::SetupFonts,
        layout_dpi: u32,
        logical_controls: Vec<(HWND, RECT)>,
        install_dir: PathBuf,
        cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
        progress_slot:
            std::sync::Arc<std::sync::Mutex<Option<crimsoninstall::install::ProgressInfo>>>,
        transcript: std::sync::Arc<std::sync::Mutex<Transcript>>,
        rendered_transcript: String,
        rendered_discarded: usize,
        details_open: bool,
        local_install_running: bool,
        /// Only the elevated progress window sets this. The normal wizard
        /// owns the result and app launch at the original user's privilege.
        worker_result: Option<u8>,
        pending_opts: Option<InstallOptions>,
        log_path: PathBuf,
        elevation_log_before: Option<(u64, std::time::SystemTime)>,
        // Check/radio state lives here; the controls mirror it. Until
        // v0.15.1 they were BS_OWNERDRAW (0xB) push buttons — that value
        // fills the whole button-type nibble, so OR'd AUTO bits collapsed
        // to a push button with no check state (the v0.7.1 fix moved the
        // state here). They are now BS_CHECKBOX / BS_RADIOBUTTON, which
        // never change their own check: sync_choices copies these fields
        // into them with BM_SETCHECK so screen readers see role and state.
        opt_system_scope: bool,
        installed: Vec<ExistingInstall>,
        opt_desktop: bool,
        opt_start_menu: bool,
        opt_autostart: bool,
        opt_tray: bool,
        opt_minimized: bool,
        opt_associate: bool,
        /// Installer language (a code from i18n::LANGUAGES).
        lang: String,
        /// Which post_install steps run (required ones are always true).
        opt_post: Vec<bool>,
        /// Where each post_install step's target was found, if anywhere.
        post_found: Vec<Option<PathBuf>>,
        /// (post_install index, control id) for the steps with a checkbox.
        post_ids: Vec<(usize, i32)>,
        /// Component checkbox states (index into cfg.components).
        opt_comp: Vec<bool>,
        /// (component index, control id) for the components with a checkbox.
        comp_ids: Vec<(usize, i32)>,
    }

    #[test]
    fn dpi_change_resizes_existing_controls_and_preserves_choices() {
        use windows_sys::Win32::Graphics::Gdi::{GetDC, ReleaseDC, DT_CALCRECT};
        use windows_sys::Win32::UI::HiDpi::SetThreadDpiAwarenessContext;

        unsafe {
            let awareness =
                SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            let hinst = GetModuleHandleW(std::ptr::null());
            let class_name = w("CrimsonInstallDpiTest");
            let class = WNDCLASSW {
                lpfnWndProc: Some(wnd_proc),
                hInstance: hinst,
                lpszClassName: class_name.as_ptr(),
                ..std::mem::zeroed()
            };
            let icc = INITCOMMONCONTROLSEX {
                dwSize: std::mem::size_of::<INITCOMMONCONTROLSEX>() as u32,
                dwICC: ICC_PROGRESS_CLASS,
            };
            InitCommonControlsEx(&icc);
            assert_ne!(RegisterClassW(&class), 0);
            let hwnd = CreateWindowExW(
                0,
                class_name.as_ptr(),
                w("Setup check").as_ptr(),
                setup_layout::STYLE,
                0,
                0,
                550,
                600,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                hinst,
                std::ptr::null(),
            );
            assert!(!hwnd.is_null());
            let title = GetDlgItem(hwnd, ID_TITLE);
            let check = GetDlgItem(hwnd, ID_CHK_DESKTOP);
            let choice = SendMessageW(check, BM_GETCHECK, 0, 0);
            let mut target: RECT = std::mem::zeroed();
            assert_ne!(GetWindowRect(hwnd, &mut target), 0);
            let title_text = w(&get_text(title));
            for requested in [144u32, 192, 96] {
                let (effective, expected) =
                    setup_layout::placement(target, Some(target), requested);
                SendMessageW(
                    hwnd,
                    WM_DPICHANGED,
                    (requested | (requested << 16)) as WPARAM,
                    &target as *const RECT as LPARAM,
                );
                let mut actual: RECT = std::mem::zeroed();
                assert_ne!(GetWindowRect(hwnd, &mut actual), 0);
                assert_eq!(actual.right - actual.left, expected.right - expected.left);
                assert_eq!(actual.bottom - actual.top, expected.bottom - expected.top);
                assert_eq!(GetDlgItem(hwnd, ID_TITLE), title);
                assert_eq!(GetDlgItem(hwnd, ID_CHK_DESKTOP), check);
                assert_eq!(SendMessageW(check, BM_GETCHECK, 0, 0), choice);
                let mut title_box: RECT = std::mem::zeroed();
                assert_ne!(GetWindowRect(title, &mut title_box), 0);
                assert_eq!(title_box.bottom - title_box.top, scale(58, effective));
                let dc = GetDC(title);
                let old = SelectObject(dc, SendMessageW(title, WM_GETFONT, 0, 0) as HFONT);
                let mut measure = RECT {
                    left: 0,
                    top: 0,
                    right: 1000,
                    bottom: 0,
                };
                let height = DrawTextW(
                    dc,
                    title_text.as_ptr(),
                    (title_text.len() - 1) as i32,
                    &mut measure,
                    DT_CALCRECT | DT_SINGLELINE,
                );
                SelectObject(dc, old);
                ReleaseDC(title, dc);
                assert!(height > 0 && height <= title_box.bottom - title_box.top);
            }
            DestroyWindow(hwnd);
            UnregisterClassW(class_name.as_ptr(), hinst);
            if !awareness.is_null() {
                SetThreadDpiAwarenessContext(awareness);
            }
        }
    }

    fn tr(st: &State, key: &str) -> &'static str {
        i18n::t(&st.lang, key)
    }

    unsafe fn apply_fonts(hwnd: HWND, st: &State) {
        // Paths, application licenses, and logs can contain arbitrary scripts.
        st.fonts.apply(
            hwnd,
            &st.lang,
            high_contrast(),
            &[ID_EDIT_PATH, ID_LIC_EDIT, ID_TRANSCRIPT],
        );
    }

    /// Set every translatable control text for `st.lang`.
    unsafe fn apply_texts(hwnd: HWND, st: &State) {
        let cfg = config::active().cfg.clone();
        let l = st.lang.as_str();
        apply_fonts(hwnd, st);
        let set = |id: i32, text: &str| set_text(GetDlgItem(hwnd, id), text);
        let custom_title = cfg.text("window_title", l);
        if custom_title.is_empty() {
            set_text(hwnd, &i18n::f(l, "title", &[&cfg.program_name]));
        } else {
            set_text(hwnd, &custom_title);
        }
        set(ID_TAGLINE, &cfg.text("tagline", l));
        set(ID_VERSION, &i18n::f(l, "version", &[&cfg.version]));
        set(
            ID_CONTINUE,
            tr(
                st,
                if st.installed.len() == 1 {
                    "update"
                } else {
                    "continue"
                },
            ),
        );
        set(ID_READ_HERE, tr(st, "readLicense"));
        set(ID_LANG, &i18n::f(l, "language", &[i18n::native_name(l)]));
        set(ID_LIC_HEADING, tr(st, "licenseHeading"));
        set(ID_LIC_BACK, tr(st, "back"));
        set(ID_HEADING2, tr(st, "optionsHeading"));
        set(ID_RADIO_USER, tr(st, "scopeUser"));
        set(ID_RADIO_SYSTEM, tr(st, "scopeSystem"));
        set(ID_BROWSE, tr(st, "browse"));
        set(ID_CHK_DESKTOP, tr(st, "desktop"));
        set(ID_CHK_STARTMENU, tr(st, "startMenu"));
        set(ID_CHK_AUTOSTART, tr(st, "autostart"));
        set(ID_CHK_TRAY, tr(st, "tray"));
        set(ID_CHK_MINIMIZED, tr(st, "minimized"));
        if !cfg.file_associations.is_empty() {
            let exts: Vec<&str> = cfg
                .file_associations
                .iter()
                .map(|a| a.extension.as_str())
                .collect();
            set(ID_ASSOC, &i18n::f(l, "associate", &[&exts.join(", ")]));
        }
        if !cfg.context_verbs.is_empty() {
            let items: Vec<String> = cfg
                .context_verbs
                .iter()
                .map(|v| format!("{} ({})", v.label.replace('&', ""), v.extension))
                .collect();
            set(ID_VERBS, &i18n::f(l, "verbs", &[&items.join(", ")]));
        }
        set(ID_BACK, tr(st, "back"));
        set(ID_SCOPE_NOTE, tr(st, "scopeDataNote"));
        set(ID_CANCEL, tr(st, "cancel"));
        set(ID_LAUNCH, tr(st, "launch"));
        set(ID_OPEN_FOLDER, tr(st, "openFolder"));
        set(ID_VIEW_LOG, tr(st, "viewLog"));
        set(
            ID_DETAILS,
            tr(
                st,
                if st.details_open {
                    "hideDetails"
                } else {
                    "details"
                },
            ),
        );
        set(ID_COPY_LOG, tr(st, "copyLog"));
        set(ID_DONE, tr(st, "close"));
        set(ID_WARN_OVERWRITE, tr(st, "overwrite"));
        set(ID_WARN_ABORT, tr(st, "abort"));
        for &(i, id) in &st.post_ids {
            let step = &cfg.post_install[i];
            let text = if st.post_found.get(i).map(Option::is_some).unwrap_or(false) {
                let found = step.text("found_label", l);
                if found.is_empty() {
                    i18n::f(l, "found", &[&step.text("label", l)])
                } else {
                    found
                }
            } else {
                step.text("label", l)
            };
            set(id, &text);
        }
        update_scope_controls(hwnd, st);
        InvalidateRect(hwnd, std::ptr::null(), 1);
    }

    /// The post_install index behind a checkbox control id.
    fn post_index(st: &State, id: i32) -> Option<usize> {
        st.post_ids.iter().find(|(_, c)| *c == id).map(|(i, _)| *i)
    }

    /// The component index behind a checkbox control id.
    fn comp_index(st: &State, id: i32) -> Option<usize> {
        st.comp_ids.iter().find(|(_, c)| *c == id).map(|(i, _)| *i)
    }

    fn w(s: &str) -> Vec<u16> {
        win::wide(s)
    }

    #[allow(clippy::too_many_arguments)]
    unsafe fn make_control(
        hwnd_parent: HWND,
        class: &str,
        text: &str,
        style: u32,
        x: i32,
        y: i32,
        cx: i32,
        cy: i32,
        id: i32,
        hinst: HINSTANCE,
    ) -> HWND {
        let class_w = w(class);
        let text_w = w(text);
        CreateWindowExW(
            0,
            class_w.as_ptr(),
            text_w.as_ptr(),
            WS_CHILD | WS_VISIBLE | style,
            x,
            y,
            cx,
            cy,
            hwnd_parent,
            id as isize as *mut c_void as HWND,
            hinst,
            std::ptr::null(),
        )
    }

    unsafe fn set_font(hwnd: HWND, font: HFONT) {
        SendMessageW(hwnd, WM_SETFONT, font as WPARAM, 1);
    }

    unsafe fn select_control_font(hdc: HDC, hwnd: HWND) -> HGDIOBJ {
        let font = SendMessageW(hwnd, WM_GETFONT, 0, 0) as HFONT;
        if font.is_null() {
            std::ptr::null_mut()
        } else {
            SelectObject(hdc, font)
        }
    }

    unsafe fn get_text(hwnd: HWND) -> String {
        let len = GetWindowTextLengthW(hwnd);
        if len <= 0 {
            return String::new();
        }
        let mut buf = vec![0u16; (len + 1) as usize];
        GetWindowTextW(hwnd, buf.as_mut_ptr(), len + 1);
        String::from_utf16_lossy(&buf[..len as usize])
    }
    unsafe fn set_text(hwnd: HWND, text: &str) {
        let t = w(text);
        SetWindowTextW(hwnd, t.as_ptr());
    }
    fn is_choice(id: i32) -> bool {
        matches!(
            id,
            ID_RADIO_USER
                | ID_RADIO_SYSTEM
                | ID_CHK_DESKTOP
                | ID_CHK_STARTMENU
                | ID_CHK_AUTOSTART
                | ID_CHK_TRAY
                | ID_CHK_MINIMIZED
                | ID_ASSOC
                | ID_POST_BASE..=ID_POST_LAST
                | ID_COMP_BASE..=ID_COMP_LAST
        )
    }

    /// The State value a check box or radio button shows.
    fn choice_checked(st: &State, id: i32) -> bool {
        match id {
            ID_POST_BASE..=ID_POST_LAST => post_index(st, id)
                .and_then(|i| st.opt_post.get(i).copied())
                .unwrap_or(false),
            ID_COMP_BASE..=ID_COMP_LAST => comp_index(st, id)
                .and_then(|i| st.opt_comp.get(i).copied())
                .unwrap_or(false),
            ID_RADIO_USER => !st.opt_system_scope,
            ID_RADIO_SYSTEM => st.opt_system_scope,
            ID_CHK_DESKTOP => st.opt_desktop,
            ID_CHK_STARTMENU => st.opt_start_menu,
            ID_CHK_AUTOSTART => st.opt_autostart,
            ID_CHK_TRAY => st.opt_tray,
            ID_ASSOC => st.opt_associate,
            ID_CHK_MINIMIZED => st.opt_minimized,
            _ => false,
        }
    }

    /// Copy every check box / radio value from State into its control.
    /// BM_SETCHECK repaints a control whose value changed and raises the
    /// state-change event that screen readers announce.
    unsafe fn sync_choices(hwnd: HWND, st: &State) {
        let ids = [
            ID_RADIO_USER,
            ID_RADIO_SYSTEM,
            ID_CHK_DESKTOP,
            ID_CHK_STARTMENU,
            ID_CHK_AUTOSTART,
            ID_CHK_TRAY,
            ID_CHK_MINIMIZED,
            ID_ASSOC,
        ];
        let rows = st
            .post_ids
            .iter()
            .chain(st.comp_ids.iter())
            .map(|&(_, id)| id);
        for id in ids.into_iter().chain(rows) {
            let ctl = GetDlgItem(hwnd, id);
            if !ctl.is_null() {
                let state = if choice_checked(st, id) {
                    BST_CHECKED
                } else {
                    BST_UNCHECKED
                };
                SendMessageW(ctl, BM_SETCHECK, state as WPARAM, 0);
            }
        }
    }

    /// Paint a check box or radio button (NM_CUSTOMDRAW, CDDS_PREPAINT):
    /// themed comctl32 v6 controls would paint the caption in system
    /// colours on a light box; here the caption is white on charcoal and
    /// the glyph is a charcoal box/circle with a bold crimson mark when
    /// checked. High contrast uses the system colours.
    unsafe fn paint_choice(st: &State, cd: &NMCUSTOMDRAW) {
        let id = cd.hdr.idFrom as i32;
        let ctl = cd.hdr.hwndFrom;
        let hdc = cd.hdc;
        let len = GetWindowTextLengthW(ctl);
        let mut buf = vec![0u16; (len.max(0) + 1) as usize];
        if len > 0 {
            GetWindowTextW(ctl, buf.as_mut_ptr(), len + 1);
        }
        SetBkMode(hdc, TRANSPARENT as i32);
        let contrast = high_contrast();
        let disabled = cd.uItemState & CDIS_DISABLED != 0;
        let fg = if contrast {
            GetSysColor(if disabled { 17 } else { 8 }) // COLOR_GRAYTEXT / COLOR_WINDOWTEXT
        } else if disabled {
            GRAY
        } else {
            WHITE
        };
        let outline = if contrast { fg } else { GRAY };
        let bg_brush = if contrast {
            GetSysColorBrush(5) // COLOR_WINDOW
        } else {
            st.bg_brush
        };
        let border_brush = if contrast {
            GetSysColorBrush(8)
        } else {
            st.border_brush
        };
        SetTextColor(hdc, fg);
        let mut rc = cd.rc;
        FillRect(hdc, &cd.rc, bg_brush);
        // A post-install step whose target was found is a plain line of
        // text (its caption says so); the control is disabled.
        let found = post_index(st, id)
            .map(|i| st.post_found.get(i).map(Option::is_some).unwrap_or(false))
            .unwrap_or(false);
        if !found {
            let px = |value| scale(value, st.layout_dpi).max(1);
            let checked = choice_checked(st, id);
            let glyph = scale(20, st.layout_dpi);
            let top = cd.rc.top + (cd.rc.bottom - cd.rc.top - glyph) / 2;
            let g = RECT {
                left: cd.rc.left,
                top,
                right: cd.rc.left + glyph,
                bottom: top + glyph,
            };
            if id == ID_RADIO_USER || id == ID_RADIO_SYSTEM {
                let pen = CreatePen(PS_SOLID, px(2), outline);
                let old_pen = SelectObject(hdc, pen);
                let old_brush = SelectObject(hdc, bg_brush);
                Ellipse(hdc, g.left, g.top, g.right, g.bottom);
                SelectObject(hdc, old_brush);
                SelectObject(hdc, old_pen);
                DeleteObject(pen);
                if checked {
                    // Selected dot, with a contrasting edge.
                    let pen2 = CreatePen(PS_SOLID, px(1), fg);
                    let old_pen2 = SelectObject(hdc, pen2);
                    let old_brush2 = SelectObject(
                        hdc,
                        if contrast {
                            border_brush
                        } else {
                            st.crimson_brush
                        },
                    );
                    Ellipse(
                        hdc,
                        g.left + px(5),
                        g.top + px(5),
                        g.right - px(5),
                        g.bottom - px(5),
                    );
                    SelectObject(hdc, old_brush2);
                    SelectObject(hdc, old_pen2);
                    DeleteObject(pen2);
                }
            } else if checked {
                // Filled box with a contrasting check mark.
                let pen = CreatePen(PS_SOLID, px(1), if contrast { fg } else { CRIMSON });
                let old_pen = SelectObject(hdc, pen);
                let old_brush =
                    SelectObject(hdc, if contrast { bg_brush } else { st.crimson_brush });
                Rectangle(hdc, g.left, g.top, g.right, g.bottom);
                SelectObject(hdc, old_brush);
                SelectObject(hdc, old_pen);
                DeleteObject(pen);
                let pen2 = CreatePen(PS_SOLID, px(2), fg);
                let old_pen2 = SelectObject(hdc, pen2);
                MoveToEx(hdc, g.left + px(4), g.top + px(10), std::ptr::null_mut());
                LineTo(hdc, g.left + px(8), g.top + px(15));
                LineTo(hdc, g.left + px(16), g.top + px(5));
                SelectObject(hdc, old_pen2);
                DeleteObject(pen2);
            } else {
                let pen = CreatePen(PS_SOLID, px(2), outline);
                let old_pen = SelectObject(hdc, pen);
                let old_brush = SelectObject(hdc, bg_brush);
                Rectangle(hdc, g.left, g.top, g.right, g.bottom);
                SelectObject(hdc, old_brush);
                SelectObject(hdc, old_pen);
                DeleteObject(pen);
            }
            rc.left += glyph + scale(10, st.layout_dpi);
        }
        let previous_font = select_control_font(hdc, ctl);
        DrawTextW(
            hdc,
            buf.as_ptr(),
            len,
            &mut rc,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE,
        );
        if !previous_font.is_null() {
            SelectObject(hdc, previous_font);
        }
        if cd.uItemState & CDIS_FOCUS != 0 {
            let mut focus = cd.rc;
            InflateRect(&mut focus, -3, -3);
            DrawFocusRect(hdc, &focus);
        }
    }

    unsafe fn show(group: &[HWND], visible: bool) {
        for &h in group {
            ShowWindow(h, if visible { SW_SHOW } else { SW_HIDE });
        }
    }

    /// Yes/No question box; true on Yes.
    fn ask(text: &str, caption: &str) -> bool {
        let t = w(text);
        let c = w(caption);
        unsafe {
            MessageBoxW(
                std::ptr::null_mut(),
                t.as_ptr(),
                c.as_ptr(),
                MB_YESNO | MB_ICONQUESTION,
            ) == IDYES
        }
    }

    /// Ask whether to delete the program's data folders too.
    pub fn ask_remove_data(
        cfg: &crimsoninstall::InstallerConfig,
        lang: &str,
        dirs: &[PathBuf],
    ) -> bool {
        let list: Vec<String> = dirs.iter().map(|d| d.display().to_string()).collect();
        let size = super::human_size(crimsoninstall::install::data_size(dirs));
        ask(
            &i18n::f(
                lang,
                "removeData",
                &[&cfg.program_name, &size, &list.join("\r\n")],
            ),
            &i18n::f(lang, "uninstallTitle", &[&cfg.program_name]),
        )
    }

    /// The Uninstall.exe confirmation, in the language recorded at
    /// install time. `None` = cancelled; `Some(true)` = also remove the
    /// program's data folders.
    pub fn confirm_uninstall() -> Option<bool> {
        let cfg = config::active().cfg.clone();
        let (local, pf) = base_dirs();
        let custom = self_install_dir();
        let plan = crimsoninstall::install::uninstall_plan(
            &cfg,
            cfg.default_scope,
            &local,
            &pf,
            custom.as_deref(),
        );
        let lang = super::recorded_language(&plan.install_dir)
            .unwrap_or_else(|| super::initial_lang(&cfg, None));
        let caption = i18n::f(&lang, "uninstallTitle", &[&cfg.program_name]);
        if !plan.has_record {
            let text = i18n::f(&lang, "uninstallRecordUnavailable", &[]);
            unsafe {
                MessageBoxW(
                    std::ptr::null_mut(),
                    w(&text).as_ptr(),
                    w(&caption).as_ptr(),
                    MB_OK | MB_ICONWARNING,
                );
            }
            return None;
        }
        let text = i18n::f(
            &lang,
            "uninstallConfirm",
            &[&cfg.program_name, &plan.install_dir.display().to_string()],
        );
        let keep = i18n::f(&lang, "uninstallKeepsFiles", &[]);
        if !ask(&format!("{text}\r\n\r\n{keep}"), &caption) {
            return None;
        }
        let data = super::existing_data_dirs(&cfg);
        Some(!data.is_empty() && ask_remove_data(&cfg, &lang, &data))
    }

    pub struct ElevatedWork {
        pub opts: InstallOptions,
        pub dir: PathBuf,
        pub force: bool,
        pub chosen: Vec<bool>,
        pub lang: String,
        pub log_path: PathBuf,
    }

    pub fn run_elevated(work: ElevatedWork) -> ExitCode {
        run_window(Some(work))
    }

    pub fn run() -> ExitCode {
        run_window(None)
    }

    // LoadIconW / LoadImageW take MAKEINTRESOURCE(1): an integer cast
    // to a pointer, which clippy's dangling-pointer lint misreads.
    #[allow(clippy::manual_dangling_ptr)]
    fn run_window(work: Option<ElevatedWork>) -> ExitCode {
        unsafe {
            SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            let icc = INITCOMMONCONTROLSEX {
                dwSize: std::mem::size_of::<INITCOMMONCONTROLSEX>() as u32,
                dwICC: ICC_PROGRESS_CLASS,
            };
            InitCommonControlsEx(&icc);
            let hinst = GetModuleHandleW(std::ptr::null());
            let class_name = w("CrimsonInstallWindow");
            let bg = CreateSolidBrush(BG);
            // The exe's icon is resource id 1 (embedded by build.rs in
            // template mode, stamped from the project's icon_file in
            // pack mode). Register both the big and small class icons
            // and set them on the window explicitly — with only the
            // legacy WNDCLASSW hIcon, the title bar and taskbar fell
            // back to the generic Windows icon (v0.7.1 fix).
            let hicon = LoadIconW(hinst, (1usize) as *const u16);
            let hicon_sm = LoadImageW(
                hinst,
                (1usize) as *const u16,
                IMAGE_ICON,
                GetSystemMetrics(SM_CXSMICON),
                GetSystemMetrics(SM_CYSMICON),
                0,
            ) as HICON;
            let wc = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                style: CS_HREDRAW | CS_VREDRAW,
                lpfnWndProc: Some(wnd_proc),
                cbClsExtra: 0,
                cbWndExtra: 0,
                hInstance: hinst,
                hIcon: hicon,
                hCursor: LoadCursorW(std::ptr::null_mut(), IDC_ARROW),
                hbrBackground: bg,
                lpszMenuName: std::ptr::null(),
                lpszClassName: class_name.as_ptr(),
                hIconSm: hicon_sm,
            };
            RegisterClassExW(&wc);
            let cfg = config::active().cfg.clone();
            let title = w(&cfg.title());
            // Centered, minimal chrome: caption + system menu + minimize only
            // (no resize / maximize). Borderless custom chrome was rejected:
            // it breaks keyboard/screen-reader window controls for no gain at
            // this size. See README "Design decisions".
            let mut rect = RECT {
                left: 0,
                top: 0,
                right: setup_layout::LOGICAL_WIDTH,
                bottom: setup_layout::LOGICAL_HEIGHT,
            };
            let style = setup_layout::STYLE;
            AdjustWindowRect(&mut rect, style, 0);
            let (sw, sh) = (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN));
            let (ww, hh) = (rect.right - rect.left, rect.bottom - rect.top);
            let hwnd = CreateWindowExW(
                0,
                class_name.as_ptr(),
                title.as_ptr(),
                style,
                (sw - ww) / 2,
                (sh - hh) / 2,
                ww,
                hh,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                hinst,
                std::ptr::null(),
            );
            if hwnd.is_null() {
                return ExitCode::FAILURE;
            }
            relayout(hwnd, GetDpiForWindow(hwnd), None);
            if !hicon.is_null() {
                SendMessageW(hwnd, WM_SETICON, ICON_BIG as WPARAM, hicon as LPARAM);
            }
            if !hicon_sm.is_null() {
                SendMessageW(hwnd, WM_SETICON, ICON_SMALL as WPARAM, hicon_sm as LPARAM);
            }
            // Dark title bar to match the charcoal theme.
            let dark: i32 = 1;
            windows_sys::Win32::Graphics::Dwm::DwmSetWindowAttribute(
                hwnd,
                20, // DWMWA_USE_IMMERSIVE_DARK_MODE
                &dark as *const i32 as *const c_void,
                std::mem::size_of::<i32>() as u32,
            );
            let elevated_worker = work.is_some();
            if let Some(work) = work {
                let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut State;
                let Some(st) = ptr.as_mut() else {
                    DestroyWindow(hwnd);
                    return ExitCode::FAILURE;
                };
                st.worker_result = Some(1);
                st.lang = work.lang;
                st.log_path = work.log_path;
                st.opt_post = work.chosen;
                apply_texts(hwnd, st);
                show(&st.view1, false);
                show(&st.view_l, false);
                start_install(hwnd, st, work.opts, work.dir, work.force);
            }
            ShowWindow(hwnd, SW_SHOW);
            if elevated_worker {
                SetFocus(GetDlgItem(hwnd, ID_DETAILS));
            }
            UpdateWindow(hwnd);
            let mut msg: MSG = std::mem::zeroed();
            loop {
                match GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) {
                    0 => return ExitCode::from(msg.wParam as u8),
                    -1 => return ExitCode::FAILURE,
                    _ => {}
                }
                // Tab / Shift+Tab, arrow keys between the scope radios,
                // Space and Enter on the focused control, and Alt+letter
                // mnemonics, on every page. IsDialogMessageW skips hidden
                // and disabled controls, so each page's tab order is just
                // its visible WS_TABSTOP controls.
                if IsDialogMessageW(hwnd, &msg) != 0 {
                    continue;
                }
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }

    unsafe fn relayout(hwnd: HWND, dpi: u32, suggested: Option<RECT>) {
        let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut State;
        let Some(st) = ptr.as_mut() else { return };
        let mut current: RECT = std::mem::zeroed();
        if GetWindowRect(hwnd, &mut current) == 0 {
            return;
        }
        let (effective, bounds) = setup_layout::placement(current, suggested, dpi);
        let position = SWP_NOZORDER | SWP_NOACTIVATE;
        if effective != st.layout_dpi {
            st.layout_dpi = effective;
            st.fonts.rescale(effective, &st.logical_controls);
            for &(child, rect) in &st.logical_controls {
                SetWindowPos(
                    child,
                    std::ptr::null_mut(),
                    scale(rect.left, effective),
                    scale(rect.top, effective),
                    scale(rect.right - rect.left, effective),
                    scale(rect.bottom - rect.top, effective),
                    position,
                );
            }
        }
        SetWindowPos(
            hwnd,
            std::ptr::null_mut(),
            bounds.left,
            bounds.top,
            bounds.right - bounds.left,
            bounds.bottom - bounds.top,
            position,
        );
        InvalidateRect(hwnd, std::ptr::null(), 1);
    }

    unsafe fn build_controls(hwnd: HWND, hinst: HINSTANCE) -> Box<State> {
        let cfg = config::active().cfg.clone();
        let bg_brush = CreateSolidBrush(BG);
        let crimson_brush = CreateSolidBrush(CRIMSON);
        let crimson_shade = CreateSolidBrush(CRIMSON_SHADE);
        let surface_brush = CreateSolidBrush(SURFACE);
        let border_brush = CreateSolidBrush(GRAY);
        // v0.1.1: all text ~+35% over v0.1.0 (title was ~22pt effective,
        // everything else the ~9pt DEFAULT_GUI_FONT).
        let fonts = super::setup_fonts::SetupFonts::load(BASE_DPI);
        let [header_font, title_font, tagline_font, body_font, button_font] = fonts.system;
        let installed = known_installs(&cfg, None);
        let mut st = Box::new(State {
            view1: Vec::new(),
            view2: Vec::new(),
            view3: Vec::new(),
            view_l: Vec::new(),
            view_w: Vec::new(),
            bg_brush,
            crimson_brush,
            crimson_shade,
            surface_brush,
            border_brush,
            fonts,
            layout_dpi: BASE_DPI,
            logical_controls: Vec::new(),
            install_dir: PathBuf::new(),
            cancel: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            progress_slot: std::sync::Arc::new(std::sync::Mutex::new(None)),
            transcript: Default::default(),
            rendered_transcript: String::new(),
            rendered_discarded: 0,
            details_open: false,
            local_install_running: false,
            worker_result: None,
            pending_opts: None,
            log_path: std::env::temp_dir().join(format!("{}-install.log", cfg.program_name)),
            elevation_log_before: None,
            // Checkbox defaults come from installer.toml `default_*`
            // keys; the scope default from `default_scope`.
            opt_system_scope: match installed.as_slice() {
                [one] => one.scope == Scope::System,
                _ => cfg.default_scope == Scope::System,
            },
            installed,
            opt_desktop: cfg.default_desktop,
            opt_start_menu: cfg.default_start_menu,
            opt_autostart: cfg.default_autostart,
            opt_tray: cfg.default_tray,
            opt_minimized: cfg.default_minimized,
            opt_associate: cfg.default_associate,
            lang: super::initial_lang(&cfg, None),
            opt_post: crimsoninstall::install::post_install_selection(&cfg, None, false)
                .unwrap_or_default(),
            opt_comp: cfg.components.iter().map(|c| c.default).collect(),
            comp_ids: Vec::new(),
            post_found: cfg
                .post_install
                .iter()
                .map(|p| {
                    p.detect(
                        &crimsoninstall::install::process_env,
                        &|f: &std::path::Path| f.is_file(),
                    )
                })
                .collect(),
            post_ids: Vec::new(),
        });

        // ---- View 1: Welcome & License
        // Header is configurable (installer.toml `built_by`); an empty
        // value hides the line entirely.
        let header = make_control(
            hwnd,
            "STATIC",
            &cfg.built_by,
            SS_CENTER,
            0,
            18,
            540,
            28,
            ID_HEADER,
            hinst,
        );
        let title = make_control(
            hwnd,
            "STATIC",
            &cfg.program_name,
            SS_CENTER,
            0,
            72,
            540,
            58,
            ID_TITLE,
            hinst,
        );
        set_font(title, title_font);
        // The tagline sits under the program name in a smaller font,
        // in a box tall enough to wrap to two lines — the old layout
        // put "Version {v} - {tagline}" on one 14pt line and long
        // taglines were cut off at the window edge (v0.7.1 fix). The
        // version gets its own line under the tagline.
        let tagline = make_control(
            hwnd,
            "STATIC",
            &cfg.tagline,
            SS_CENTER,
            40,
            132,
            460,
            44,
            ID_TAGLINE,
            hinst,
        );
        set_font(tagline, tagline_font);
        let version = make_control(
            hwnd,
            "STATIC",
            &format!("Version {}", cfg.version),
            SS_CENTER,
            0,
            182,
            540,
            24,
            ID_VERSION,
            hinst,
        );
        set_font(version, body_font);
        if cfg.tagline.is_empty() {
            // No tagline: the version line moves up under the title.
            ShowWindow(tagline, SW_HIDE);
            SetWindowPos(
                version,
                std::ptr::null_mut(),
                0,
                140,
                0,
                0,
                SWP_NOSIZE | SWP_NOZORDER,
            );
        }
        let cont = make_control(
            hwnd,
            "BUTTON",
            "Continue",
            BS_OWNERDRAW as u32 | WS_TABSTOP,
            160,
            276,
            220,
            52,
            ID_CONTINUE,
            hinst,
        );
        let read_license = make_control(
            hwnd,
            "BUTTON",
            "Read License",
            BS_OWNERDRAW as u32 | WS_TABSTOP,
            185,
            218,
            170,
            34,
            ID_READ_HERE,
            hinst,
        );
        set_font(header, header_font);
        set_font(cont, button_font);
        set_font(read_license, body_font);
        for h in [header, title, tagline, version, cont, read_license] {
            st.view1.push(h);
        }
        // Language picker (v0.9.0): shown when the config offers more
        // than one language; a popup menu lists them by native name.
        if cfg.languages.len() > 1 {
            let lang_btn = make_control(
                hwnd,
                "BUTTON",
                "",
                BS_OWNERDRAW as u32 | WS_TABSTOP,
                150,
                350,
                240,
                34,
                ID_LANG,
                hinst,
            );
            set_font(lang_btn, body_font);
            st.view1.push(lang_btn);
        }
        if cfg.built_by.is_empty() {
            ShowWindow(header, SW_HIDE);
        }

        // ---- License view (in-window reader; the editor link stays)
        let lic_heading = make_control(
            hwnd,
            "STATIC",
            "License Agreement",
            0,
            30,
            16,
            300,
            30,
            ID_LIC_HEADING,
            hinst,
        );
        set_font(lic_heading, header_font);
        let lic_text = config::active().license.replace('\n', "\r\n");
        let lic_edit = make_control(
            hwnd,
            "EDIT",
            &lic_text,
            (ES_MULTILINE | ES_READONLY | ES_AUTOVSCROLL) as u32
                | WS_VSCROLL
                | WS_BORDER
                | WS_TABSTOP,
            30,
            52,
            480,
            268,
            ID_LIC_EDIT,
            hinst,
        );
        set_font(lic_edit, body_font);
        let lic_back = make_control(
            hwnd,
            "BUTTON",
            "Back",
            BS_OWNERDRAW as u32 | WS_TABSTOP,
            205,
            338,
            130,
            44,
            ID_LIC_BACK,
            hinst,
        );
        set_font(lic_back, body_font);
        for h in [lic_heading, lic_edit, lic_back] {
            st.view_l.push(h);
        }

        // ---- View 2: Installation & Configuration
        let heading = make_control(
            hwnd,
            "STATIC",
            "Installation Options",
            0,
            30,
            20,
            300,
            30,
            ID_HEADING2,
            hinst,
        );
        set_font(heading, header_font);
        let radio_user = make_control(
            hwnd,
            "BUTTON",
            "Install for me only  (%LocalAppData%)",
            BS_RADIOBUTTON as u32 | WS_GROUP | WS_TABSTOP,
            40,
            58,
            460,
            28,
            ID_RADIO_USER,
            hinst,
        );
        let radio_sys = make_control(
            hwnd,
            "BUTTON",
            "Install for all users  (Program Files, needs admin)",
            BS_RADIOBUTTON as u32,
            40,
            88,
            460,
            28,
            ID_RADIO_SYSTEM,
            hinst,
        );
        let edit = make_control(
            hwnd,
            "EDIT",
            "",
            WS_BORDER | WS_GROUP | WS_TABSTOP | ES_AUTOHSCROLL as u32,
            40,
            124,
            360,
            30,
            ID_EDIT_PATH,
            hinst,
        );
        let browse = make_control(
            hwnd,
            "BUTTON",
            "Browse...",
            BS_OWNERDRAW as u32 | WS_TABSTOP,
            408,
            122,
            92,
            32,
            ID_BROWSE,
            hinst,
        );
        set_font(browse, body_font);
        // Tooltips (scoped rule: non-standard / icon-only controls).
        for (id, top, height) in [(ID_SCOPE_NOTE, 161, 49), (ID_SCOPE_SUMMARY, 212, 66)] {
            let label = make_control(
                hwnd,
                "STATIC",
                "",
                SS_NOPREFIX,
                40,
                top,
                460,
                height,
                id,
                hinst,
            );
            set_font(label, body_font);
            st.view2.push(label);
        }
        let chk_desktop = make_control(
            hwnd,
            "BUTTON",
            "Create Desktop shortcut",
            CHOICE_CHECKBOX,
            40,
            166,
            440,
            28,
            ID_CHK_DESKTOP,
            hinst,
        );
        let chk_menu = make_control(
            hwnd,
            "BUTTON",
            "Create Start Menu shortcut",
            CHOICE_CHECKBOX,
            40,
            196,
            440,
            28,
            ID_CHK_STARTMENU,
            hinst,
        );
        let chk_auto = make_control(
            hwnd,
            "BUTTON",
            "Auto-start at Windows login",
            CHOICE_CHECKBOX,
            40,
            226,
            440,
            28,
            ID_CHK_AUTOSTART,
            hinst,
        );
        let chk_tray = make_control(
            hwnd,
            "BUTTON",
            "Run in system tray",
            CHOICE_CHECKBOX,
            40,
            256,
            440,
            28,
            ID_CHK_TRAY,
            hinst,
        );
        let chk_min = make_control(
            hwnd,
            "BUTTON",
            "Start minimized to system tray",
            CHOICE_CHECKBOX,
            40,
            286,
            440,
            28,
            ID_CHK_MINIMIZED,
            hinst,
        );
        // Optional post-install steps (v0.9.0) take the checkbox rows the
        // hidden autostart/tray/minimized options leave free; the visible
        // rows are packed top-down. Five rows fit above the association
        // line; a step that does not fit runs per its `default`.
        let mut rows: Vec<HWND> = vec![chk_desktop, chk_menu];
        if cfg.show_autostart {
            rows.push(chk_auto);
        }
        if cfg.show_tray {
            rows.push(chk_tray);
        }
        if cfg.show_minimized {
            rows.push(chk_min);
        }
        for (i, p) in cfg.post_install.iter().enumerate() {
            let id = ID_POST_BASE + st.post_ids.len() as i32;
            if !p.is_optional() || rows.len() >= 5 || id > ID_POST_LAST {
                continue;
            }
            let h = make_control(
                hwnd,
                "BUTTON",
                "",
                CHOICE_CHECKBOX,
                40,
                0,
                460,
                28,
                id,
                hinst,
            );
            set_font(h, body_font);
            st.view2.push(h);
            st.post_ids.push((i, id));
            if st.post_found.get(i).map(Option::is_some).unwrap_or(false) {
                // Already present: the row is a statement, not a choice.
                EnableWindow(h, 0);
            }
            rows.push(h);
        }
        // Component checkboxes share the remaining option rows.
        for (i, c) in cfg.components.iter().enumerate() {
            let id = ID_COMP_BASE + st.comp_ids.len() as i32;
            if rows.len() >= 5 || id > ID_COMP_LAST {
                continue;
            }
            let h = make_control(
                hwnd,
                "BUTTON",
                &c.label_in(&st.lang),
                CHOICE_CHECKBOX,
                40,
                0,
                460,
                28,
                id,
                hinst,
            );
            set_font(h, body_font);
            st.view2.push(h);
            st.comp_ids.push((i, id));
            rows.push(h);
        }
        for (k, h) in rows.iter().enumerate() {
            SetWindowPos(
                *h,
                std::ptr::null_mut(),
                40,
                284 + 30 * k as i32,
                0,
                0,
                SWP_NOSIZE | SWP_NOZORDER,
            );
        }
        // File associations are config-declared, but the user gets one
        // master switch: the same slot the old static "Will associate:"
        // line occupied (same ID, same position, no layout shift).
        let assoc_text = if cfg.file_associations.is_empty() {
            String::new()
        } else {
            let exts: Vec<&str> = cfg
                .file_associations
                .iter()
                .map(|a| a.extension.as_str())
                .collect();
            format!("Associate file types ({})", exts.join(", "))
        };
        let chk_assoc = make_control(
            hwnd,
            "BUTTON",
            &assoc_text,
            CHOICE_CHECKBOX,
            40,
            434,
            460,
            22,
            ID_ASSOC,
            hinst,
        );
        set_font(chk_assoc, body_font);
        if assoc_text.is_empty() {
            ShowWindow(chk_assoc, SW_HIDE);
        } else {
            st.view2.push(chk_assoc);
        }
        // Context verbs are likewise config-declared: a second static
        // line lists them ("Right-click: Edit (.sax)"); the buttons
        // move down to make room when it is shown. The label's "&"
        // accelerator marker is a registry-side detail — stripped here.
        let verb_text = if cfg.context_verbs.is_empty() {
            String::new()
        } else {
            let items: Vec<String> = cfg
                .context_verbs
                .iter()
                .map(|v| format!("{} ({})", v.label.replace('&', ""), v.extension))
                .collect();
            format!("Right-click: {}", items.join(", "))
        };
        let verb_line = make_control(
            hwnd, "STATIC", &verb_text, 0, 40, 456, 460, 22, ID_VERBS, hinst,
        );
        set_font(verb_line, body_font);
        if verb_text.is_empty() {
            ShowWindow(verb_line, SW_HIDE);
        } else {
            st.view2.push(verb_line);
        }
        let btn_y = if verb_text.is_empty() { 456 } else { 484 };
        let back = make_control(
            hwnd,
            "BUTTON",
            "Back",
            BS_OWNERDRAW as u32 | WS_TABSTOP,
            40,
            btn_y,
            120,
            44,
            ID_BACK,
            hinst,
        );
        let install = make_control(
            hwnd,
            "BUTTON",
            "Install",
            BS_OWNERDRAW as u32 | WS_TABSTOP,
            320,
            btn_y,
            180,
            44,
            ID_INSTALL,
            hinst,
        );
        for h in [
            radio_user,
            radio_sys,
            edit,
            browse,
            chk_desktop,
            chk_menu,
            chk_auto,
            chk_tray,
            chk_min,
            back,
            install,
        ] {
            set_font(h, body_font);
            st.view2.push(h);
        }
        set_font(install, button_font);
        st.view2.push(heading);
        // Check/radio defaults already live in the State option
        // fields (initialized from the config at the top of this fn).
        if !cfg.show_autostart {
            ShowWindow(chk_auto, SW_HIDE);
        }
        if !cfg.show_tray {
            ShowWindow(chk_tray, SW_HIDE);
        }
        if !cfg.show_minimized {
            ShowWindow(chk_min, SW_HIDE);
        }
        update_path_edit(hwnd, &st);

        // ---- View 3: Progress / completion
        let status = make_control(
            hwnd,
            "STATIC",
            "Installing...",
            SS_CENTER,
            20,
            84,
            500,
            30,
            ID_STATUS,
            hinst,
        );
        set_font(status, header_font);
        let detail = make_control(
            hwnd,
            "STATIC",
            "",
            SS_CENTER | SS_ENDELLIPSIS,
            20,
            118,
            500,
            28,
            ID_DETAIL,
            hinst,
        );
        set_font(detail, body_font);
        let progress = CreateWindowExW(
            0,
            PROGRESS_CLASSW,
            std::ptr::null(),
            WS_CHILD | WS_VISIBLE | PBS_SMOOTH,
            70,
            156,
            400,
            24,
            hwnd,
            ID_PROGRESS as isize as *mut c_void as HWND,
            hinst,
            std::ptr::null(),
        );
        if !high_contrast() {
            // A themed progress control ignores the application bar color.
            let no_theme = w("");
            SetWindowTheme(progress, no_theme.as_ptr(), no_theme.as_ptr());
            SendMessageW(progress, PBM_SETBARCOLOR, 0, CRIMSON as LPARAM);
            SendMessageW(progress, PBM_SETBKCOLOR, 0, GRAY as LPARAM);
        }
        let details = make_control(
            hwnd,
            "BUTTON",
            "&Details",
            BS_OWNERDRAW as u32 | WS_TABSTOP,
            70,
            187,
            186,
            36,
            ID_DETAILS,
            hinst,
        );
        set_font(details, body_font);
        let cancel = make_control(
            hwnd,
            "BUTTON",
            "Cancel",
            BS_OWNERDRAW as u32 | WS_TABSTOP,
            340,
            187,
            130,
            36,
            ID_CANCEL,
            hinst,
        );
        set_font(cancel, body_font);
        let transcript = make_control(
            hwnd,
            "EDIT",
            "",
            ES_MULTILINE as u32
                | ES_READONLY as u32
                | ES_AUTOVSCROLL as u32
                | WS_VSCROLL
                | WS_TABSTOP
                | WS_BORDER,
            28,
            232,
            484,
            98,
            ID_TRANSCRIPT,
            hinst,
        );
        set_font(transcript, body_font);
        let launch = make_control(
            hwnd,
            "BUTTON",
            "Launch now",
            BS_OWNERDRAW as u32 | WS_TABSTOP,
            30,
            338,
            150,
            38,
            ID_LAUNCH,
            hinst,
        );
        set_font(launch, body_font);
        let open_folder = make_control(
            hwnd,
            "BUTTON",
            "Open install folder",
            BS_OWNERDRAW as u32 | WS_TABSTOP,
            190,
            338,
            170,
            38,
            ID_OPEN_FOLDER,
            hinst,
        );
        set_font(open_folder, body_font);
        let view_log = make_control(
            hwnd,
            "BUTTON",
            "View log",
            BS_OWNERDRAW as u32 | WS_TABSTOP,
            370,
            338,
            140,
            38,
            ID_VIEW_LOG,
            hinst,
        );
        set_font(view_log, body_font);
        let copy_log = make_control(
            hwnd,
            "BUTTON",
            "Copy log path",
            BS_OWNERDRAW as u32 | WS_TABSTOP,
            190,
            338,
            170,
            38,
            ID_COPY_LOG,
            hinst,
        );
        set_font(copy_log, body_font);
        let done = make_control(
            hwnd,
            "BUTTON",
            "Close",
            BS_OWNERDRAW as u32 | WS_TABSTOP,
            160,
            382,
            220,
            40,
            ID_DONE,
            hinst,
        );
        set_font(done, button_font);
        for h in [
            status,
            detail,
            progress,
            details,
            cancel,
            transcript,
            launch,
            open_folder,
            view_log,
            copy_log,
            done,
        ] {
            st.view3.push(h);
        }

        // ---- Collision warning view (foreign non-empty target)
        let warn_text = make_control(hwnd, "STATIC", "", 0, 40, 70, 460, 130, ID_WARN_TEXT, hinst);
        set_font(warn_text, body_font);
        let warn_over = make_control(
            hwnd,
            "BUTTON",
            "Overwrite",
            BS_OWNERDRAW as u32 | WS_TABSTOP,
            60,
            240,
            180,
            48,
            ID_WARN_OVERWRITE,
            hinst,
        );
        set_font(warn_over, button_font);
        let warn_abort = make_control(
            hwnd,
            "BUTTON",
            "Abort",
            BS_OWNERDRAW as u32 | WS_TABSTOP,
            300,
            240,
            180,
            48,
            ID_WARN_ABORT,
            hinst,
        );
        set_font(warn_abort, body_font);
        for h in [warn_text, warn_over, warn_abort] {
            st.view_w.push(h);
        }

        show(&st.view2, false);
        // Conditional checkboxes hidden by config stay hidden in view 2.
        show(&st.view3, false);
        show(&st.view_l, false);
        show(&st.view_w, false);
        apply_texts(hwnd, &st);
        sync_choices(hwnd, &st);
        st.logical_controls = setup_layout::capture_children(hwnd);
        st
    }

    fn known_installs(
        cfg: &crimsoninstall::InstallerConfig,
        selected: Option<&std::path::Path>,
    ) -> Vec<ExistingInstall> {
        let (local, pf) = base_dirs();
        install_scope::detect(cfg, &local, &pf, Some(&win::WinRegistry), selected)
    }

    fn current_scope(st: &State) -> Scope {
        if st.opt_system_scope {
            Scope::System
        } else {
            Scope::User
        }
    }

    unsafe fn update_path_edit(hwnd: HWND, st: &State) {
        let cfg = config::active().cfg.clone();
        let (local, pf) = base_dirs();
        let dir = if let [one] = st.installed.as_slice() {
            one.path.clone()
        } else {
            crimsoninstall::resolve_install_dir(
                current_scope(st),
                cfg.dir_name(),
                &local,
                &pf,
                None,
            )
        };
        set_text(GetDlgItem(hwnd, ID_EDIT_PATH), &dir.to_string_lossy());
    }

    unsafe fn scope_selection(hwnd: HWND, st: &State) -> (Vec<ExistingInstall>, Selection) {
        let dir = PathBuf::from(get_text(GetDlgItem(hwnd, ID_EDIT_PATH)));
        let cfg = config::active().cfg.clone();
        let installs = known_installs(&cfg, Some(&dir));
        let decision = install_scope::check(
            &cfg,
            &installs,
            Some(&win::WinRegistry),
            current_scope(st),
            &dir,
        );
        (installs, decision)
    }

    unsafe fn update_scope_controls(hwnd: HWND, st: &State) {
        sync_choices(hwnd, st);
        let (installs, decision) = scope_selection(hwnd, st);
        let mut lines: Vec<String> = installs
            .iter()
            .map(|one| {
                let scope = tr(
                    st,
                    if one.scope == Scope::System {
                        "installedScopeSystem"
                    } else {
                        "installedScopeUser"
                    },
                );
                let version = one
                    .version
                    .as_deref()
                    .unwrap_or_else(|| tr(st, "installedVersionUnknown"));
                format!("{scope} ({version}): {}", one.path.display())
            })
            .collect();
        if let Some(key) = scope_refusal_key(decision) {
            lines.push(tr(st, key).to_string());
        } else if decision == Selection::Update {
            lines.push(tr(st, "scopeLocked").to_string());
        }
        set_text(GetDlgItem(hwnd, ID_SCOPE_SUMMARY), &lines.join("\r\n"));
        set_text(
            GetDlgItem(hwnd, ID_INSTALL),
            tr(
                st,
                if decision == Selection::Update {
                    "update"
                } else {
                    "install"
                },
            ),
        );

        // Never expose installing the opposite scope for an existing copy.
        // The action itself and the install engine also check this policy.
        if IsWindowVisible(GetDlgItem(hwnd, ID_HEADING2)) != 0 {
            let only = match st.installed.as_slice() {
                [one] => Some(one.scope),
                _ => None,
            };
            for (id, scope) in [
                (ID_RADIO_USER, Scope::User),
                (ID_RADIO_SYSTEM, Scope::System),
            ] {
                ShowWindow(
                    GetDlgItem(hwnd, id),
                    if only.is_none() || only == Some(scope) {
                        SW_SHOW
                    } else {
                        SW_HIDE
                    },
                );
            }
            SendMessageW(
                GetDlgItem(hwnd, ID_EDIT_PATH),
                windows_sys::Win32::UI::Controls::EM_SETREADONLY,
                usize::from(only.is_some()),
                0,
            );
            ShowWindow(
                GetDlgItem(hwnd, ID_BROWSE),
                if only.is_some() { SW_HIDE } else { SW_SHOW },
            );
            ShowWindow(
                GetDlgItem(hwnd, ID_INSTALL),
                if decision.refusal().is_some() {
                    SW_HIDE
                } else {
                    SW_SHOW
                },
            );
        }
    }

    fn scope_refusal_key(decision: Selection) -> Option<&'static str> {
        match decision {
            Selection::UseExisting => Some("scopeUseExisting"),
            Selection::Multiple => Some("scopeBlocked"),
            Selection::Legacy => Some("scopeLegacy"),
            _ => None,
        }
    }

    unsafe fn collect_options(hwnd: HWND, st: &State) -> (InstallOptions, PathBuf) {
        let cfg = config::active().cfg.clone();
        let scope = if st.opt_system_scope {
            Scope::System
        } else {
            Scope::User
        };
        let path_text = get_text(GetDlgItem(hwnd, ID_EDIT_PATH));
        let (local, pf) = base_dirs();
        let default_dir =
            crimsoninstall::resolve_install_dir(scope, cfg.dir_name(), &local, &pf, None);
        let dir = PathBuf::from(path_text.clone());
        let custom = if dir != default_dir {
            Some(dir.clone())
        } else {
            None
        };
        (
            InstallOptions {
                scope,
                custom_dir: custom,
                desktop_shortcut: st.opt_desktop,
                start_menu_shortcut: st.opt_start_menu,
                associate_files: st.opt_associate,
                autostart: cfg.show_autostart && st.opt_autostart,
                run_in_tray: cfg.show_tray && st.opt_tray,
                start_minimized: cfg.show_minimized && st.opt_minimized,
                components: if cfg.components.is_empty() {
                    None
                } else {
                    Some(
                        cfg.components
                            .iter()
                            .enumerate()
                            .filter(|(i, _)| st.opt_comp.get(*i).copied().unwrap_or(false))
                            .map(|(_, c)| c.id.clone())
                            .collect(),
                    )
                },
            },
            dir,
        )
    }

    unsafe fn set_measured_bar(hwnd: HWND, percent: Option<u32>) {
        let bar = GetDlgItem(hwnd, ID_PROGRESS);
        let style = GetWindowLongPtrW(bar, GWL_STYLE);
        if let Some(value) = percent {
            if style & PBS_MARQUEE as isize != 0 {
                SendMessageW(bar, PBM_SETMARQUEE, 0, 0);
                SetWindowLongPtrW(bar, GWL_STYLE, style & !(PBS_MARQUEE as isize));
            }
            SendMessageW(bar, PBM_SETPOS, value as WPARAM, 0);
        } else if style & PBS_MARQUEE as isize == 0 {
            // Honor Windows' animation setting. The phase remains visible
            // as text when the user does not want an indeterminate animation.
            let mut animate: i32 = 0;
            SystemParametersInfoW(
                SPI_GETCLIENTAREAANIMATION,
                0,
                (&mut animate as *mut i32).cast(),
                0,
            );
            if animate != 0 {
                SetWindowLongPtrW(bar, GWL_STYLE, style | PBS_MARQUEE as isize);
                SendMessageW(bar, PBM_SETMARQUEE, 1, 55);
            } else {
                SendMessageW(bar, PBM_SETPOS, 0, 0);
            }
        }
    }

    unsafe fn refresh_details(hwnd: HWND, st: &mut State) -> bool {
        if !st.details_open {
            return true;
        }
        let (text, discarded) = if let Ok(log) = st.transcript.lock() {
            (log.snapshot(), log.discarded)
        } else {
            return true;
        };
        if text == st.rendered_transcript && discarded == st.rendered_discarded {
            return true;
        }
        let edit = GetDlgItem(hwnd, ID_TRANSCRIPT);
        let mut selection_start = 0u32;
        let mut selection_end = 0u32;
        SendMessageW(
            edit,
            EM_GETSEL,
            (&mut selection_start as *mut u32) as WPARAM,
            (&mut selection_end as *mut u32) as LPARAM,
        );
        // Do not cut a selected line out while the user is copying it.
        if selection_start != selection_end {
            return false;
        }
        let first = SendMessageW(edit, EM_GETFIRSTVISIBLELINE, 0, 0);
        let mut scroll: SCROLLINFO = std::mem::zeroed();
        scroll.cbSize = std::mem::size_of::<SCROLLINFO>() as u32;
        scroll.fMask = SIF_PAGE | SIF_RANGE | SIF_POS;
        let follow = GetScrollInfo(edit, SB_VERT, &mut scroll) == 0
            || scroll.nPos + scroll.nPage as i32 >= scroll.nMax;
        let removed = discarded.saturating_sub(st.rendered_discarded);
        let removed_lines = st
            .rendered_transcript
            .split_inclusive("\r\n")
            .scan(0, |count, l| {
                *count += l.encode_utf16().count();
                (*count <= removed).then_some(())
            })
            .count() as isize;
        set_text(edit, &text);
        if follow {
            let end = GetWindowTextLengthW(edit) as usize;
            SendMessageW(edit, EM_SETSEL, end, end as LPARAM);
            SendMessageW(edit, EM_SCROLLCARET, 0, 0);
        } else {
            let pos = (selection_start as usize).saturating_sub(removed);
            SendMessageW(edit, EM_SETSEL, pos, pos as LPARAM);
            let offset = SendMessageW(edit, EM_GETFIRSTVISIBLELINE, 0, 0);
            SendMessageW(
                edit,
                EM_LINESCROLL,
                0,
                (first - removed_lines).max(0) - offset,
            );
        }
        st.rendered_discarded = discarded;
        st.rendered_transcript = text;
        true
    }

    /// Show only the result buttons relevant to `mode`:
    /// 1 = success, 0 = failure, 2 = cancelled, 3 = installed but a
    /// post-install step failed.
    unsafe fn show_result(hwnd: HWND, mode: usize, details_open: bool) {
        let vis = |id: i32, v: bool| {
            ShowWindow(GetDlgItem(hwnd, id), if v { SW_SHOW } else { SW_HIDE });
        };
        let installed = mode == 1 || mode == 3;
        vis(ID_CANCEL, false);
        vis(ID_PROGRESS, mode == 1);
        // The transcript is optional, including on the result page.
        vis(ID_TRANSCRIPT, details_open);
        vis(ID_LAUNCH, installed);
        vis(ID_OPEN_FOLDER, installed);
        vis(ID_COPY_LOG, !installed);
        vis(ID_VIEW_LOG, true);
        vis(ID_DONE, true);
    }

    unsafe fn show_installing(hwnd: HWND, st: &mut State, dir: &std::path::Path, cancel: bool) {
        st.install_dir = dir.to_path_buf();
        st.pending_opts = None;
        st.cancel.store(false, std::sync::atomic::Ordering::SeqCst);
        if let Ok(mut slot) = st.progress_slot.lock() {
            *slot = None;
        }
        show(&st.view2, false);
        show(&st.view_w, false);
        show(&st.view3, true);
        st.local_install_running = true;
        st.details_open = false;
        st.rendered_transcript.clear();
        st.rendered_discarded = 0;
        if let Ok(mut log) = st.transcript.lock() {
            *log = Transcript::default();
        }
        set_text(GetDlgItem(hwnd, ID_TRANSCRIPT), "");
        set_text(GetDlgItem(hwnd, ID_DETAILS), tr(st, "details"));
        ShowWindow(GetDlgItem(hwnd, ID_TRANSCRIPT), SW_HIDE);
        ShowWindow(
            GetDlgItem(hwnd, ID_DETAILS),
            if cancel { SW_SHOW } else { SW_HIDE },
        );
        if cancel {
            SetFocus(GetDlgItem(hwnd, ID_DETAILS));
        }
        set_measured_bar(hwnd, None);
        ShowWindow(GetDlgItem(hwnd, ID_PROGRESS), SW_SHOW);
        ShowWindow(
            GetDlgItem(hwnd, ID_CANCEL),
            if cancel { SW_SHOW } else { SW_HIDE },
        );
        ShowWindow(GetDlgItem(hwnd, ID_LAUNCH), SW_HIDE);
        ShowWindow(GetDlgItem(hwnd, ID_OPEN_FOLDER), SW_HIDE);
        ShowWindow(GetDlgItem(hwnd, ID_COPY_LOG), SW_HIDE);
        ShowWindow(GetDlgItem(hwnd, ID_VIEW_LOG), SW_HIDE);
        ShowWindow(GetDlgItem(hwnd, ID_DONE), SW_HIDE);
        set_text(GetDlgItem(hwnd, ID_STATUS), tr(st, "preparing"));
        set_text(GetDlgItem(hwnd, ID_DETAIL), "");
    }

    fn log_stamp(path: &std::path::Path) -> Option<(u64, std::time::SystemTime)> {
        let file = std::fs::metadata(path).ok()?;
        Some((file.len(), file.modified().ok()?))
    }

    /// The UAC child does the privileged work. The original wizard displays
    /// its outcome and can launch the app normally, without elevating it.
    unsafe fn await_elevated_install(
        hwnd: HWND,
        st: &mut State,
        dir: &std::path::Path,
        process: win::ElevatedInstaller,
    ) {
        show_installing(hwnd, st, dir, false);
        ShowWindow(hwnd, SW_HIDE);
        let target = hwnd as isize;
        std::thread::spawn(move || {
            let mode = cli::elevated_result_mode(process.wait());
            let target = target as HWND;
            PostMessageW(target, WM_APP_ELEVATED_DONE, mode, 0);
        });
    }

    /// Begin the background install (view 3) for the given options.
    unsafe fn start_install(
        hwnd: HWND,
        st: &mut State,
        opts: InstallOptions,
        dir: PathBuf,
        force: bool,
    ) {
        show_installing(hwnd, st, &dir, true);
        let lang = st.lang.clone();
        let chosen = st.opt_post.clone();
        let cancel = st.cancel.clone();
        let slot = st.progress_slot.clone();
        let log_path = st.log_path.clone();
        let transcript = st.transcript.clone();
        let hwnd_val = hwnd as isize;
        std::thread::spawn(move || {
            let target = hwnd_val as HWND;
            let cfg2 = config::active().cfg.clone();
            let (local, pf) = base_dirs();
            let log_view = transcript.clone();
            let mut log = InstallLog::new(Some(log_path)).with_listener(move |line| {
                if let Ok(mut log) = log_view.lock() {
                    log.add(line);
                }
            });
            let free_space = win::free_space(&dir);
            let slot2 = slot.clone();
            let phase_lang = lang.clone();
            let copying_lang = lang.clone();
            let phase_view = transcript.clone();
            const STAGE_PREPARING: WPARAM = 1;
            const STAGE_COPYING: WPARAM = 2;
            const STAGE_REGISTERING: WPARAM = 3;
            let mut phase = move |phase: crimsoninstall::install::InstallPhase| {
                use crimsoninstall::install::InstallPhase;
                let (state, name) = match phase {
                    InstallPhase::Preparing => (STAGE_PREPARING, "preparing"),
                    InstallPhase::Copying => (STAGE_COPYING, "copying"),
                    InstallPhase::Registering => (STAGE_REGISTERING, "registering"),
                };
                if let Ok(mut log) = phase_view.lock() {
                    log.add(i18n::t(&phase_lang, name));
                }
                PostMessageW(hwnd_val as HWND, WM_APP_STAGE, state, 0);
            };
            let mut last_emit: Option<std::time::Instant> = None;
            let mut last_file = String::new();
            let mut progress = move |info: &crimsoninstall::install::ProgressInfo| {
                if last_file != info.current_file {
                    last_file.clone_from(&info.current_file);
                    if let Ok(mut transcript) = transcript.lock() {
                        transcript.add(&i18n::f(&copying_lang, "processingFile", &[&last_file]));
                    }
                }
                if let Ok(mut s) = slot2.lock() {
                    *s = Some(info.clone());
                }
                let now = std::time::Instant::now();
                if last_emit.is_none_or(|last| now.duration_since(last).as_millis() >= 75) {
                    last_emit = Some(now);
                    PostMessageW(hwnd_val as HWND, WM_APP_PROGRESS, 0, 0);
                }
            };
            let ctx = crimsoninstall::install::InstallCtx {
                dry_run: false,
                force,
                cancel: Some(&cancel),
                progress: Some(&mut progress),
                phase: Some(&mut phase),
                free_space,
                language: Some(lang.clone()),
                ..Default::default()
            };
            let exe = self_exe();
            let result = crimsoninstall::install::perform_install_full(
                &cfg2,
                &opts,
                &config::active().payload,
                &local,
                &pf,
                &exe,
                ctx,
                &mut log,
            );
            match result {
                Ok(report) => {
                    let failures = if cfg2.post_install.is_empty() {
                        Vec::new()
                    } else {
                        log.line(i18n::t(&lang, "finishing"));
                        PostMessageW(target, WM_APP_STAGE, 0, 0);
                        crimsoninstall::install::run_post_install(
                            &cfg2,
                            &report.install_dir,
                            &lang,
                            &chosen,
                            &crimsoninstall::install::process_env,
                            &|p: &std::path::Path| p.is_file(),
                            &mut crimsoninstall::install::spawn_program,
                            &mut log,
                        )
                    };
                    let mode = if failures.is_empty() { 1 } else { 3 };
                    log.line(i18n::t(
                        &lang,
                        if mode == 1 { "complete" } else { "stepsFailed" },
                    ));
                    PostMessageW(target, WM_APP_DONE, mode, 0);
                }
                Err(e) => {
                    log.line(&format!("install failed: {e}"));
                    if e.to_string()
                        .contains(crimsoninstall::install::ERR_CANCELLED)
                    {
                        PostMessageW(target, WM_APP_DONE, 2, 0);
                    } else {
                        PostMessageW(target, WM_APP_DONE, 0, 0);
                    }
                }
            }
        });
    }

    unsafe extern "system" fn wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        match msg {
            WM_CREATE => {
                let hinst = GetModuleHandleW(std::ptr::null());
                let st = build_controls(hwnd, hinst);
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, Box::into_raw(st) as isize);
                0
            }
            WM_SETTINGCHANGE => {
                let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const State;
                if let Some(st) = ptr.as_ref() {
                    apply_fonts(hwnd, st);
                }
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
            WM_DPICHANGED => {
                let suggested = (lparam as *const RECT).as_ref().copied();
                relayout(hwnd, (wparam & 0xffff) as u32, suggested);
                0
            }
            WM_CTLCOLORSTATIC => {
                if high_contrast() {
                    // Follow the system high-contrast palette instead of
                    // forcing white-on-charcoal.
                    let hdc = wparam as *mut c_void as *mut _;
                    SetBkMode(hdc, 2); // OPAQUE
                    SetBkColor(hdc, GetSysColor(15)); // COLOR_WINDOW
                    SetTextColor(hdc, GetSysColor(8)); // COLOR_WINDOWTEXT
                    return GetSysColorBrush(15) as LRESULT;
                }
                // The HDC is wparam; lparam is the control HWND. v0.1.0
                // passed lparam to SetBkMode/SetTextColor, so those calls
                // silently failed on an invalid DC and every label painted
                // its text over the default opaque white background.
                let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const State;
                if ptr.is_null() {
                    return DefWindowProcW(hwnd, msg, wparam, lparam);
                }
                let st = &*ptr;
                let hdc = wparam as *mut c_void as *mut _;
                SetTextColor(hdc, WHITE);
                if lparam as HWND == GetDlgItem(hwnd, ID_TRANSCRIPT) {
                    SetBkMode(hdc, 2); // Read-only edit controls use WM_CTLCOLORSTATIC.
                    SetBkColor(hdc, SURFACE);
                    return st.surface_brush as LRESULT;
                }
                SetBkMode(hdc, TRANSPARENT as i32);
                st.bg_brush as LRESULT
            }
            WM_CTLCOLORBTN => {
                if high_contrast() {
                    let hdc = wparam as *mut c_void as *mut _;
                    SetBkMode(hdc, 2); // OPAQUE
                    SetBkColor(hdc, GetSysColor(15));
                    SetTextColor(hdc, GetSysColor(8));
                    return GetSysColorBrush(15) as LRESULT;
                }
                // Kept correct for any non-owner-draw button; the check /
                // radio / push buttons are owner-drawn (see WM_DRAWITEM)
                // because themed comctl32 v6 button-family controls paint
                // their captions with system colours and ignore this.
                let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const State;
                if ptr.is_null() {
                    return DefWindowProcW(hwnd, msg, wparam, lparam);
                }
                let st = &*ptr;
                let hdc = wparam as *mut c_void as *mut _;
                SetBkMode(hdc, TRANSPARENT as i32);
                SetTextColor(hdc, WHITE);
                st.bg_brush as LRESULT
            }
            WM_CTLCOLOREDIT => {
                if high_contrast() {
                    let hdc = wparam as *mut c_void as *mut _;
                    SetBkMode(hdc, 2); // OPAQUE
                    SetBkColor(hdc, GetSysColor(15));
                    SetTextColor(hdc, GetSysColor(8));
                    return GetSysColorBrush(15) as LRESULT;
                }
                let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const State;
                if ptr.is_null() {
                    return DefWindowProcW(hwnd, msg, wparam, lparam);
                }
                let st = &*ptr;
                let hdc = wparam as *mut c_void as *mut _;
                SetBkMode(hdc, 2); // OPAQUE, with the charcoal colour below
                SetBkColor(hdc, BG);
                SetTextColor(hdc, WHITE);
                st.bg_brush as LRESULT
            }
            WM_NOTIFY => {
                let hdr = &*(lparam as *const NMHDR);
                if hdr.code == NM_CUSTOMDRAW && is_choice(hdr.idFrom as i32) {
                    let cd = &*(lparam as *const NMCUSTOMDRAW);
                    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const State;
                    if cd.dwDrawStage == CDDS_PREPAINT && !ptr.is_null() {
                        paint_choice(&*ptr, cd);
                        return CDRF_SKIPDEFAULT as LRESULT;
                    }
                    return CDRF_DODEFAULT as LRESULT;
                }
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
            DM_GETDEFID => {
                // Enter activates the focused push button. The dialog
                // manager only does that itself for BS_PUSHBUTTON-type
                // controls; these are owner-drawn.
                let focus = GetFocus();
                let id = GetDlgCtrlID(focus);
                let owner_draw =
                    (GetWindowLongW(focus, GWL_STYLE) as u32 & 0xF) == BS_OWNERDRAW as u32;
                if !focus.is_null() && GetParent(focus) == hwnd && owner_draw && id > 0 {
                    return ((DC_HASDEFID << 16) | id as usize) as LRESULT;
                }
                0
            }
            WM_DRAWITEM => {
                let dis = &*(lparam as *const DRAWITEMSTRUCT);
                let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const State;
                if ptr.is_null() {
                    return 0;
                }
                let st = &*ptr;
                let id = dis.CtlID as i32;
                let len = GetWindowTextLengthW(dis.hwndItem);
                let mut buf = vec![0u16; (len + 1) as usize];
                if len > 0 {
                    GetWindowTextW(dis.hwndItem, buf.as_mut_ptr(), len + 1);
                }
                SetBkMode(dis.hDC, TRANSPARENT as i32);
                let contrast = high_contrast();
                let fg = if contrast { GetSysColor(8) } else { WHITE }; // COLOR_WINDOWTEXT
                let button_brush = if contrast {
                    GetSysColorBrush(5)
                } else {
                    st.surface_brush
                };
                let border_brush = if contrast {
                    GetSysColorBrush(8)
                } else {
                    st.border_brush
                };
                SetTextColor(dis.hDC, fg);
                let previous_font = select_control_font(dis.hDC, dis.hwndItem);
                let mut rc = dis.rcItem;
                match id {
                    ID_CONTINUE | ID_INSTALL | ID_DONE | ID_WARN_OVERWRITE => {
                        if contrast {
                            FillRect(dis.hDC, &dis.rcItem, button_brush);
                            FrameRect(dis.hDC, &dis.rcItem, border_brush);
                        } else {
                            FillRect(dis.hDC, &dis.rcItem, st.crimson_brush);
                            let lip = RECT {
                                top: dis.rcItem.bottom - scale(4, st.layout_dpi).max(1),
                                ..dis.rcItem
                            };
                            FillRect(dis.hDC, &lip, st.crimson_shade);
                            rc.bottom = lip.top;
                        }
                        DrawTextW(
                            dis.hDC,
                            buf.as_ptr(),
                            len,
                            &mut rc,
                            DT_CENTER | DT_VCENTER | DT_SINGLELINE,
                        );
                    }
                    _ => {
                        // Plain push buttons (Back / Browse / Launch):
                        // charcoal surface, light border, white caption.
                        FillRect(dis.hDC, &dis.rcItem, button_brush);
                        FrameRect(dis.hDC, &dis.rcItem, border_brush);
                        DrawTextW(
                            dis.hDC,
                            buf.as_ptr(),
                            len,
                            &mut rc,
                            DT_CENTER | DT_VCENTER | DT_SINGLELINE,
                        );
                    }
                }
                if !previous_font.is_null() {
                    SelectObject(dis.hDC, previous_font);
                }
                if dis.itemState & ODS_FOCUS != 0 {
                    let mut focus = dis.rcItem;
                    InflateRect(&mut focus, -3, -3);
                    DrawFocusRect(dis.hDC, &focus);
                }
                1
            }
            WM_COMMAND => {
                // Child controls send notifications before State exists.
                // An actual path edit also needs its focus-exit notification.
                let id = (wparam & 0xFFFF) as i32;
                let code = (wparam >> 16) as u32;
                if lparam != 0 && code != 0 && !(id == ID_EDIT_PATH && code == EN_KILLFOCUS) {
                    return DefWindowProcW(hwnd, msg, wparam, lparam);
                }
                let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut State;
                let Some(st) = ptr.as_mut() else {
                    return DefWindowProcW(hwnd, msg, wparam, lparam);
                };
                match id {
                    ID_CONTINUE => {
                        let cfg = config::active().cfg.clone();
                        let was_known = !st.installed.is_empty();
                        st.installed = known_installs(&cfg, None);
                        if let [one] = st.installed.as_slice() {
                            st.opt_system_scope = one.scope == Scope::System;
                        }
                        if was_known || !st.installed.is_empty() {
                            update_path_edit(hwnd, st);
                        }
                        show(&st.view1, false);
                        show(&st.view2, true);
                        update_scope_controls(hwnd, st);
                        if !cfg.show_autostart {
                            ShowWindow(GetDlgItem(hwnd, ID_CHK_AUTOSTART), SW_HIDE);
                        }
                        if !cfg.show_tray {
                            ShowWindow(GetDlgItem(hwnd, ID_CHK_TRAY), SW_HIDE);
                        }
                        if !cfg.show_minimized {
                            ShowWindow(GetDlgItem(hwnd, ID_CHK_MINIMIZED), SW_HIDE);
                        }
                        0
                    }
                    ID_BACK => {
                        show(&st.view2, false);
                        show(&st.view1, true);
                        apply_texts(hwnd, st);
                        0
                    }
                    ID_EDIT_PATH if code == EN_KILLFOCUS => {
                        update_scope_controls(hwnd, st);
                        0
                    }
                    ID_RADIO_USER | ID_RADIO_SYSTEM => {
                        // The radios are plain owner-draw push buttons:
                        // a click only notifies, so the scope state is
                        // kept in State and both glyphs are repainted.
                        st.opt_system_scope = id == ID_RADIO_SYSTEM;
                        sync_choices(hwnd, st);
                        if st.installed.is_empty() {
                            let current = PathBuf::from(get_text(GetDlgItem(hwnd, ID_EDIT_PATH)));
                            let cfg = config::active().cfg.clone();
                            let installed = known_installs(&cfg, Some(&current));
                            if install_scope::selection(&installed, current_scope(st), &current)
                                != Selection::Update
                            {
                                update_path_edit(hwnd, st);
                            }
                        }
                        update_scope_controls(hwnd, st);
                        0
                    }
                    ID_CHK_DESKTOP | ID_CHK_STARTMENU | ID_CHK_AUTOSTART | ID_CHK_TRAY
                    | ID_CHK_MINIMIZED | ID_ASSOC => {
                        // Same story as the radios: toggle the State
                        // field and repaint the glyph.
                        let slot = match id {
                            ID_CHK_DESKTOP => &mut st.opt_desktop,
                            ID_CHK_STARTMENU => &mut st.opt_start_menu,
                            ID_CHK_AUTOSTART => &mut st.opt_autostart,
                            ID_CHK_TRAY => &mut st.opt_tray,
                            ID_ASSOC => &mut st.opt_associate,
                            _ => &mut st.opt_minimized,
                        };
                        *slot = !*slot;
                        sync_choices(hwnd, st);
                        0
                    }
                    ID_COMP_BASE..=ID_COMP_LAST => {
                        if let Some(i) = comp_index(st, id) {
                            if let Some(v) = st.opt_comp.get_mut(i) {
                                *v = !*v;
                            }
                            sync_choices(hwnd, st);
                        }
                        0
                    }
                    ID_POST_BASE..=ID_POST_LAST => {
                        if let Some(i) = post_index(st, id) {
                            let found = st.post_found.get(i).map(Option::is_some).unwrap_or(false);
                            if !found {
                                if let Some(v) = st.opt_post.get_mut(i) {
                                    *v = !*v;
                                }
                                sync_choices(hwnd, st);
                            }
                        }
                        0
                    }
                    ID_LANG => {
                        let cfg = config::active().cfg.clone();
                        let menu = CreatePopupMenu();
                        for (i, code) in cfg.languages.iter().enumerate() {
                            let flags = if *code == st.lang {
                                MF_STRING | MF_CHECKED
                            } else {
                                MF_STRING
                            };
                            let name = w(i18n::native_name(code));
                            AppendMenuW(
                                menu,
                                flags,
                                (ID_LANG_MENU + i as i32) as usize,
                                name.as_ptr(),
                            );
                        }
                        let mut rc: RECT = std::mem::zeroed();
                        GetWindowRect(GetDlgItem(hwnd, ID_LANG), &mut rc);
                        let cmd = TrackPopupMenu(
                            menu,
                            TPM_RETURNCMD | TPM_LEFTALIGN | TPM_TOPALIGN,
                            rc.left,
                            rc.bottom,
                            0,
                            hwnd,
                            std::ptr::null(),
                        );
                        DestroyMenu(menu);
                        if cmd >= ID_LANG_MENU {
                            if let Some(code) = cfg.languages.get((cmd - ID_LANG_MENU) as usize) {
                                st.lang = code.clone();
                                apply_texts(hwnd, st);
                            }
                        }
                        0
                    }
                    ID_BROWSE => {
                        let mut bi: BROWSEINFOW = std::mem::zeroed();
                        bi.hwndOwner = hwnd;
                        bi.ulFlags = 0x0001 | 0x0040; // BIF_RETURNONLYFSDIRS | BIF_NEWDIALOGSTYLE
                        let pidl = SHBrowseForFolderW(&bi);
                        if !pidl.is_null() {
                            let mut buf = vec![0u16; 520];
                            if SHGetPathFromIDListW(pidl, buf.as_mut_ptr()) != 0 {
                                let s = String::from_utf16_lossy(&buf);
                                let s = s.trim_end_matches('\0');
                                if !s.is_empty() {
                                    set_text(GetDlgItem(hwnd, ID_EDIT_PATH), s);
                                    update_scope_controls(hwnd, st);
                                }
                            }
                        }
                        0
                    }
                    ID_READ_HERE => {
                        show(&st.view1, false);
                        show(&st.view_l, true);
                        0
                    }
                    ID_LIC_BACK => {
                        show(&st.view_l, false);
                        show(&st.view1, true);
                        if config::active().cfg.built_by.is_empty() {
                            ShowWindow(GetDlgItem(hwnd, ID_HEADER), SW_HIDE);
                        }
                        0
                    }
                    ID_INSTALL => {
                        let (_, selection) = scope_selection(hwnd, st);
                        if let Some(key) = scope_refusal_key(selection) {
                            let note = w(tr(st, key));
                            let caption = w(tr(st, "setup"));
                            MessageBoxW(
                                hwnd,
                                note.as_ptr(),
                                caption.as_ptr(),
                                MB_OK | MB_ICONERROR,
                            );
                            update_scope_controls(hwnd, st);
                            return 0;
                        }
                        let (opts, dir) = collect_options(hwnd, st);
                        let cfg = config::active().cfg.clone();
                        // Minimum Windows build gate.
                        if cfg.min_windows_build > 0 {
                            let build = win::windows_build();
                            if build > 0 && build < cfg.min_windows_build {
                                show(&st.view2, false);
                                show(&st.view3, true);
                                let failure = cfg.text("failure_message", &st.lang);
                                set_text(
                                    GetDlgItem(hwnd, ID_STATUS),
                                    if failure.is_empty() {
                                        tr(st, "failed")
                                    } else {
                                        &failure
                                    },
                                );
                                set_text(
                                    GetDlgItem(hwnd, ID_DETAIL),
                                    &i18n::f(
                                        &st.lang,
                                        "needsBuild",
                                        &[&cfg.min_windows_build.to_string(), &build.to_string()],
                                    ),
                                );
                                ShowWindow(GetDlgItem(hwnd, ID_DETAILS), SW_HIDE);
                                show_result(hwnd, 0, false);
                                return 0;
                            }
                        }
                        // Keep this wizard alive through the privileged child.
                        // Starting that process does not prove the files were installed.
                        if opts.scope.needs_elevation() && !win::is_elevated() {
                            let params = cli::options_to_param_string(&opts)
                                + &super::post_install_args(
                                    &st.lang,
                                    &st.opt_post,
                                    &cfg.components
                                        .iter()
                                        .enumerate()
                                        .filter(|(i, _)| {
                                            st.opt_comp.get(*i).copied().unwrap_or(false)
                                        })
                                        .map(|(_, c)| c.id.clone())
                                        .collect::<Vec<_>>(),
                                )
                                + " --wizard-result --wizard-progress";
                            st.elevation_log_before = log_stamp(&st.log_path);
                            if let Some(process) = win::start_elevated_installer(&params) {
                                await_elevated_install(hwnd, st, &dir, process);
                            } else {
                                let text = w(tr(st, "noAdmin"));
                                let cap = w(tr(st, "setup"));
                                MessageBoxW(
                                    hwnd,
                                    text.as_ptr(),
                                    cap.as_ptr(),
                                    MB_OK | MB_ICONERROR,
                                );
                            }
                            return 0;
                        }
                        // A running copy would lock its files: offer to
                        // close it first (installer.toml close_running).
                        if cfg.close_running {
                            let running = win::processes_in_dir(&dir);
                            if !running.is_empty() {
                                let title = cfg.title();
                                if !ask(&i18n::f(&st.lang, "running", &[&cfg.program_name]), &title)
                                {
                                    return 0;
                                }
                                if !win::close_processes(&running, 5000).is_empty() {
                                    let text =
                                        w(&i18n::f(&st.lang, "notClosed", &[&cfg.program_name]));
                                    let cap = w(&title);
                                    MessageBoxW(
                                        hwnd,
                                        text.as_ptr(),
                                        cap.as_ptr(),
                                        MB_OK | MB_ICONERROR,
                                    );
                                    return 0;
                                }
                            }
                        }
                        // Collision: a foreign non-empty folder needs an
                        // explicit Overwrite decision first.
                        if crimsoninstall::classify_target(&dir)
                            == crimsoninstall::TargetState::Foreign
                        {
                            st.pending_opts = Some(opts);
                            st.install_dir = dir.clone();
                            set_text(GetDlgItem(hwnd, ID_WARN_OVERWRITE), tr(st, "overwrite"));
                            set_text(
                                GetDlgItem(hwnd, ID_WARN_TEXT),
                                &i18n::f(
                                    &st.lang,
                                    "warnText",
                                    &[&dir.display().to_string(), &cfg.program_name],
                                ),
                            );
                            show(&st.view2, false);
                            show(&st.view_w, true);
                            return 0;
                        }
                        // Downgrade: the folder holds our own install at
                        // a newer version than this installer. The same
                        // warning view asks first, with an install-older
                        // button; its confirm starts the install with
                        // force, its abort changes nothing.
                        if crimsoninstall::classify_target(&dir)
                            == crimsoninstall::TargetState::Ours
                        {
                            let prior = std::fs::read_to_string(dir.join("install.json"))
                                .ok()
                                .and_then(|t| crimsoninstall::parse_install_json(&t));
                            if let Some(installed) =
                                crimsoninstall::install::downgrade_installed_version(
                                    prior.as_ref(),
                                    &cfg.version,
                                    false,
                                )
                            {
                                st.pending_opts = Some(opts);
                                st.install_dir = dir.clone();
                                set_text(
                                    GetDlgItem(hwnd, ID_WARN_OVERWRITE),
                                    tr(st, "installOlder"),
                                );
                                set_text(
                                    GetDlgItem(hwnd, ID_WARN_TEXT),
                                    &i18n::f(
                                        &st.lang,
                                        "downgradeText",
                                        &[&installed, &cfg.version],
                                    ),
                                );
                                show(&st.view2, false);
                                show(&st.view_w, true);
                                return 0;
                            }
                        }
                        start_install(hwnd, st, opts, dir, false);
                        0
                    }
                    ID_WARN_OVERWRITE => {
                        if let Some(opts) = st.pending_opts.take() {
                            let dir = st.install_dir.clone();
                            start_install(hwnd, st, opts, dir, true);
                        }
                        0
                    }
                    ID_WARN_ABORT => {
                        st.pending_opts = None;
                        show(&st.view_w, false);
                        show(&st.view2, true);
                        let cfg = config::active().cfg.clone();
                        if !cfg.show_autostart {
                            ShowWindow(GetDlgItem(hwnd, ID_CHK_AUTOSTART), SW_HIDE);
                        }
                        if !cfg.show_tray {
                            ShowWindow(GetDlgItem(hwnd, ID_CHK_TRAY), SW_HIDE);
                        }
                        if !cfg.show_minimized {
                            ShowWindow(GetDlgItem(hwnd, ID_CHK_MINIMIZED), SW_HIDE);
                        }
                        0
                    }
                    ID_DETAILS => {
                        st.details_open = !st.details_open;
                        set_text(
                            GetDlgItem(hwnd, ID_DETAILS),
                            tr(
                                st,
                                if st.details_open {
                                    "hideDetails"
                                } else {
                                    "details"
                                },
                            ),
                        );
                        ShowWindow(
                            GetDlgItem(hwnd, ID_TRANSCRIPT),
                            if st.details_open { SW_SHOW } else { SW_HIDE },
                        );
                        if st.details_open {
                            if st.local_install_running {
                                SetTimer(hwnd, DETAILS_TIMER, 120, None);
                            }
                            refresh_details(hwnd, st);
                        } else {
                            KillTimer(hwnd, DETAILS_TIMER);
                            let edit = GetDlgItem(hwnd, ID_TRANSCRIPT);
                            SendMessageW(edit, EM_SETSEL, 0, 0);
                        }
                        0
                    }
                    ID_CANCEL => {
                        st.cancel.store(true, std::sync::atomic::Ordering::SeqCst);
                        set_text(GetDlgItem(hwnd, ID_DETAIL), tr(st, "cancelling"));
                        0
                    }
                    ID_OPEN_FOLDER => {
                        let dir = st.install_dir.clone();
                        win::shell_execute("open", &dir, "");
                        0
                    }
                    ID_VIEW_LOG => {
                        let p = st.log_path.clone();
                        win::open_with_default_app(&p);
                        0
                    }
                    ID_COPY_LOG => {
                        let p = st.log_path.to_string_lossy().to_string();
                        if win::set_clipboard_text(&p) {
                            set_text(GetDlgItem(hwnd, ID_DETAIL), tr(st, "logCopied"));
                        }
                        0
                    }
                    ID_DONE => {
                        PostMessageW(hwnd, WM_CLOSE, 0, 0);
                        0
                    }
                    ID_LAUNCH => {
                        let cfg = config::active().cfg.clone();
                        let target = st.install_dir.join(&cfg.exe_name);
                        win::shell_execute("open", &target, "");
                        PostMessageW(hwnd, WM_CLOSE, 0, 0);
                        0
                    }
                    _ => DefWindowProcW(hwnd, msg, wparam, lparam),
                }
            }
            WM_TIMER if wparam == DETAILS_TIMER => {
                let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut State;
                if let Some(st) = ptr.as_mut() {
                    let is_current = refresh_details(hwnd, st);
                    if !st.local_install_running && is_current {
                        KillTimer(hwnd, DETAILS_TIMER);
                    }
                }
                0
            }
            WM_CLOSE => {
                let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut State;
                if let Some(st) = ptr.as_mut() {
                    if st.local_install_running {
                        // Closing the wizard must not kill a file copy or rollback.
                        if IsWindowVisible(GetDlgItem(hwnd, ID_CANCEL)) != 0 {
                            st.cancel.store(true, std::sync::atomic::Ordering::SeqCst);
                            set_text(GetDlgItem(hwnd, ID_DETAIL), tr(st, "cancelling"));
                        }
                        return 0;
                    }
                }
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
            WM_APP_PROGRESS => {
                let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const State;
                if let Some(st) = ptr.as_ref() {
                    let info = st.progress_slot.lock().ok().and_then(|s| s.clone());
                    if let Some(info) = info {
                        // Only a successful result gets a full completion bar.
                        set_measured_bar(hwnd, Some(info.percent().min(99)));
                        if !st.cancel.load(std::sync::atomic::Ordering::SeqCst) {
                            let detail = i18n::f(
                                &st.lang,
                                "copyCounts",
                                &[
                                    &info.files_done.to_string(),
                                    &info.files_total.to_string(),
                                    &super::human_size(info.bytes_done),
                                    &super::human_size(info.bytes_total),
                                ],
                            );
                            set_text(GetDlgItem(hwnd, ID_DETAIL), &detail);
                        }
                    }
                }
                0
            }
            WM_APP_STAGE => {
                let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const State;
                if !ptr.is_null() {
                    let st = &*ptr;
                    let (key, can_cancel) = match wparam {
                        1 => ("preparing", true),
                        2 => ("copying", true),
                        3 => ("registering", false),
                        _ => ("finishing", false),
                    };
                    ShowWindow(
                        GetDlgItem(hwnd, ID_CANCEL),
                        if can_cancel { SW_SHOW } else { SW_HIDE },
                    );
                    set_text(GetDlgItem(hwnd, ID_STATUS), tr(st, key));
                    set_text(GetDlgItem(hwnd, ID_DETAIL), "");
                    set_measured_bar(hwnd, if wparam == 2 { Some(0) } else { None });
                }
                0
            }
            WM_APP_DONE | WM_APP_ELEVATED_DONE => {
                let cfg = config::active().cfg.clone();
                let st = &mut *(GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut State);
                st.local_install_running = false;
                set_measured_bar(hwnd, Some(if wparam == 1 { 100 } else { 0 }));
                let l = st.lang.as_str();
                apply_fonts(hwnd, st);
                let success = cfg.text("success_message", l);
                let failure = cfg.text("failure_message", l);
                match wparam {
                    1 | 3 => {
                        let msg = if success.is_empty() {
                            tr(st, "complete").to_string()
                        } else {
                            success
                        };
                        set_text(GetDlgItem(hwnd, ID_STATUS), &msg);
                        let detail = if wparam == 3 {
                            tr(st, "stepsFailed").to_string()
                        } else {
                            i18n::f(l, "installedTo", &[&st.install_dir.display().to_string()])
                        };
                        set_text(GetDlgItem(hwnd, ID_DETAIL), &detail);
                    }
                    2 => {
                        set_text(GetDlgItem(hwnd, ID_STATUS), tr(st, "cancelled"));
                        let msg = if failure.is_empty() {
                            tr(st, "removed").to_string()
                        } else {
                            failure
                        };
                        set_text(GetDlgItem(hwnd, ID_DETAIL), &msg);
                    }
                    _ => {
                        let msg = if failure.is_empty() {
                            tr(st, "failed").to_string()
                        } else {
                            failure
                        };
                        set_text(GetDlgItem(hwnd, ID_STATUS), &msg);
                        set_text(GetDlgItem(hwnd, ID_DETAIL), tr(st, "seeLog"));
                    }
                }
                if st.worker_result.is_some() {
                    st.worker_result = Some(match wparam {
                        1 => 0,
                        2 => cli::EXIT_WIZARD_CANCELLED,
                        3 => cli::EXIT_WIZARD_WARNINGS,
                        _ => 1,
                    });
                    if wparam == 1 || wparam == 2 {
                        PostMessageW(hwnd, WM_CLOSE, 0, 0);
                        return 0;
                    }
                    // A different administrator may have a separate Temp
                    // folder. Show the errors here before returning to the
                    // original wizard, without opening elevated programs.
                    if !st.details_open {
                        PostMessageW(hwnd, WM_COMMAND, ID_DETAILS as WPARAM, 0);
                    }
                    show_result(hwnd, wparam, st.details_open);
                    for id in [ID_LAUNCH, ID_OPEN_FOLDER, ID_VIEW_LOG, ID_COPY_LOG] {
                        ShowWindow(GetDlgItem(hwnd, id), SW_HIDE);
                    }
                    if refresh_details(hwnd, st) {
                        KillTimer(hwnd, DETAILS_TIMER);
                    }
                    return 0;
                }
                if refresh_details(hwnd, st) {
                    KillTimer(hwnd, DETAILS_TIMER);
                }
                show_result(hwnd, wparam, st.details_open);
                // A different admin account may have a different temp folder.
                // Do not offer to open an older log from this user's temp.
                if msg == WM_APP_ELEVATED_DONE {
                    let after = log_stamp(&st.log_path);
                    if after.is_none() || after == st.elevation_log_before {
                        ShowWindow(GetDlgItem(hwnd, ID_VIEW_LOG), SW_HIDE);
                        ShowWindow(GetDlgItem(hwnd, ID_COPY_LOG), SW_HIDE);
                        if wparam == 0 {
                            set_text(GetDlgItem(hwnd, ID_DETAIL), "");
                        }
                    }
                    ShowWindow(hwnd, SW_SHOW);
                    SetForegroundWindow(hwnd);
                    // The Install button that owned focus is on a hidden
                    // page, so return keyboard focus to a visible action.
                    let action = if wparam == 1 || wparam == 3 {
                        ID_LAUNCH
                    } else {
                        ID_DONE
                    };
                    SetFocus(GetDlgItem(hwnd, action));
                }
                0
            }
            WM_DESTROY => {
                let mut result = 0;
                let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut State;
                if !ptr.is_null() {
                    let st = Box::from_raw(ptr);
                    result = st.worker_result.unwrap_or(0);
                    DeleteObject(st.bg_brush);
                    DeleteObject(st.crimson_brush);
                    DeleteObject(st.crimson_shade);
                    DeleteObject(st.surface_brush);
                    DeleteObject(st.border_brush);
                    SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                }
                PostQuitMessage(i32::from(result));
                0
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }
}
