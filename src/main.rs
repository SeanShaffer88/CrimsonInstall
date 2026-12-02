#![cfg_attr(windows, windows_subsystem = "windows")]
//! CrimsonInstall binary: CLI dispatch (all platforms) + Win32 GUI (Windows).
//! The GUI is a thin surface over the operations in `install.rs`.

use crimsoninstall::cli::{self, Action, Cli};
use crimsoninstall::config;
use crimsoninstall::install::{perform_install, perform_uninstall, InstallLog, InstallOptions};
use crimsoninstall::Scope;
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

/// If we are running as the copied `Uninstall.exe` inside an install dir
/// (it contains install.json), that dir is the uninstall target.
fn self_install_dir() -> Option<PathBuf> {
    let exe = self_exe();
    let parent = exe.parent()?;
    if parent.join("install.json").exists() {
        Some(parent.to_path_buf())
    } else {
        None
    }
}

fn run_cli(cli: &Cli) -> ExitCode {
    let cfg = config::installer_config();
    let (local, pf) = base_dirs();
    let mut opts: InstallOptions = cli.options.clone();
    if matches!(cli.action, Action::Install) && cli.options.custom_dir.is_none() {
        // Default scope comes from installer.toml when --scope was not given
        // explicitly; Cli default is User, config default wins only if the
        // user did not pass --scope. We cannot distinguish here, so the
        // config default is applied when it is System (the non-default).
        if cfg.default_scope == Scope::System && opts.scope == Scope::User {
            // Only honour config default; an explicit --scope user equal to
            // the default is indistinguishable and yields the same plan in
            // the sample config (default user).
            opts.scope = cfg.default_scope;
        }
    }
    match cli.action {
        Action::Help => {
            println!("{}", cli::usage());
            ExitCode::SUCCESS
        }
        Action::Version => {
            println!("{} {}", cfg.program_name, cfg.version);
            ExitCode::SUCCESS
        }
        Action::Install => {
            #[cfg(windows)]
            {
                if opts.scope.needs_elevation()
                    && !cli.dry_run
                    && !crimsoninstall::win::is_elevated()
                {
                    let params = crimsoninstall::cli::options_to_param_string(&opts);
                    if crimsoninstall::win::relaunch_elevated(&params) {
                        return ExitCode::SUCCESS;
                    }
                    eprintln!("elevation was declined or failed");
                    return ExitCode::FAILURE;
                }
            }
            let log_path = std::env::temp_dir().join(format!("{}-install.log", cfg.program_name));
            let mut log = InstallLog::new(Some(log_path));
            match perform_install(
                &cfg,
                &opts,
                config::PAYLOAD_BLOB,
                &local,
                &pf,
                &self_exe(),
                cli.dry_run,
                &mut log,
            ) {
                Ok(report) => {
                    if cli.json {
                        println!(
                            "{{\"ok\":true,\"install_dir\":\"{}\",\"files\":{},\"dry_run\":{}}}",
                            report.install_dir.to_string_lossy().replace('\\', "\\\\"),
                            report.files_written.len(),
                            report.dry_run
                        );
                    } else if !cli.silent {
                        println!(
                            "Installed {} to {}",
                            cfg.program_name,
                            report.install_dir.display()
                        );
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
                    ExitCode::SUCCESS
                }
                Err(e) => {
                    if cli.json {
                        println!("{{\"ok\":false,\"error\":\"{}\"}}", e);
                    } else {
                        eprintln!("install failed: {e}");
                    }
                    ExitCode::FAILURE
                }
            }
        }
        Action::Uninstall | Action::Clean => {
            let mut opts2 = opts.clone();
            if let Some(dir) = self_install_dir() {
                opts2.custom_dir = Some(dir);
            }
            let log_path = std::env::temp_dir().join(format!("{}-install.log", cfg.program_name));
            let mut log = InstallLog::new(Some(log_path));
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
        Action::Gui => ExitCode::SUCCESS,
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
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
            if gui::confirm_uninstall() {
                let c = Cli {
                    action: Action::Uninstall,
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
    run_cli(&parsed)
}

#[cfg(windows)]
mod gui {
    use super::*;
    use crimsoninstall::win;
    use std::ffi::c_void;
    use windows_sys::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
    use windows_sys::Win32::Graphics::Gdi::{
        CreateFontW, CreatePen, CreateSolidBrush, DeleteObject, DrawTextW, Ellipse, FillRect,
        FrameRect, SelectObject, SetBkColor, SetBkMode, SetTextColor, UpdateWindow, DT_CENTER,
        DT_LEFT, DT_SINGLELINE, DT_VCENTER, HBRUSH, HFONT, PS_SOLID, TRANSPARENT,
    };
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::Controls::{
        InitCommonControlsEx, BST_CHECKED, BST_UNCHECKED, DRAWITEMSTRUCT, ICC_PROGRESS_CLASS,
        INITCOMMONCONTROLSEX, PBM_SETPOS, PROGRESS_CLASSW,
    };
    use windows_sys::Win32::UI::HiDpi::{
        GetDpiForWindow, SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
    };
    use windows_sys::Win32::UI::Shell::{SHBrowseForFolderW, SHGetPathFromIDListW, BROWSEINFOW};
    use windows_sys::Win32::UI::WindowsAndMessaging::*;

    const BG: u32 = 0x001E1A1A; // COLORREF 0x00BBGGRR for #1A1A1E
    const CRIMSON: u32 = 0x004526DC; // #DC2645
    const WHITE: u32 = 0x00FFFFFF;
    const GRAY: u32 = 0x00B8B3AD;
    const SURFACE: u32 = 0x002E2A2A; // #2A2A2E, plain-button fill
    const LINK: u32 = 0x00937AFF; // #FF7A93 light crimson-pink, readable on charcoal
    const WM_APP_PROGRESS: u32 = WM_APP + 10;
    const WM_APP_DONE: u32 = WM_APP + 11;

    const SS_CENTER: u32 = 0x0001;
    const SS_NOTIFY: u32 = 0x0100;
    const ID_CONTINUE: i32 = 100;
    const ID_LICENSE: i32 = 101;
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
    const ID_SUBTITLE: i32 = 402;
    const ID_HEADING2: i32 = 403;

    struct State {
        view1: Vec<HWND>,
        view2: Vec<HWND>,
        view3: Vec<HWND>,
        bg_brush: HBRUSH,
        crimson_brush: HBRUSH,
        surface_brush: HBRUSH,
        border_brush: HBRUSH,
        fonts: Vec<HFONT>,
        install_dir: PathBuf,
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

    unsafe fn is_checked(hwnd: HWND) -> bool {
        SendMessageW(hwnd, BM_GETCHECK, 0, 0) == BST_CHECKED as LRESULT
    }
    unsafe fn set_checked(hwnd: HWND, on: bool) {
        SendMessageW(
            hwnd,
            BM_SETCHECK,
            if on { BST_CHECKED } else { BST_UNCHECKED } as WPARAM,
            0,
        );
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
    unsafe fn show(group: &[HWND], visible: bool) {
        for &h in group {
            ShowWindow(h, if visible { SW_SHOW } else { SW_HIDE });
        }
    }

    pub fn confirm_uninstall() -> bool {
        let cfg = config::installer_config();
        let text = w(&format!("Remove {} and all its files?", cfg.program_name));
        let cap = w(&cfg.program_name);
        unsafe {
            MessageBoxW(
                std::ptr::null_mut(),
                text.as_ptr(),
                cap.as_ptr(),
                MB_YESNO | MB_ICONQUESTION,
            ) == IDYES
        }
    }

    // LoadIconW takes MAKEINTRESOURCE(1): an integer cast to a pointer,
    // which clippy's dangling-pointer lint misreads.
    #[allow(clippy::manual_dangling_ptr)]
    pub fn run() -> ExitCode {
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
            let wc = WNDCLASSW {
                style: CS_HREDRAW | CS_VREDRAW,
                lpfnWndProc: Some(wnd_proc),
                cbClsExtra: 0,
                cbWndExtra: 0,
                hInstance: hinst,
                hIcon: LoadIconW(hinst, (1usize) as *const u16),
                hCursor: LoadCursorW(std::ptr::null_mut(), IDC_ARROW),
                hbrBackground: bg,
                lpszMenuName: std::ptr::null(),
                lpszClassName: class_name.as_ptr(),
            };
            RegisterClassW(&wc);
            let cfg = config::installer_config();
            let title = w(&format!("{} Setup", cfg.program_name));
            // Centered, minimal chrome: caption + system menu + minimize only
            // (no resize / maximize). Borderless custom chrome was rejected:
            // it breaks keyboard/screen-reader window controls for no gain at
            // this size. See README "Design decisions".
            let mut rect = RECT {
                left: 0,
                top: 0,
                right: 540,
                bottom: 430,
            };
            let style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX;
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
            // Dark title bar to match the charcoal theme.
            let dark: i32 = 1;
            windows_sys::Win32::Graphics::Dwm::DwmSetWindowAttribute(
                hwnd,
                20, // DWMWA_USE_IMMERSIVE_DARK_MODE
                &dark as *const i32 as *const c_void,
                std::mem::size_of::<i32>() as u32,
            );
            ShowWindow(hwnd, SW_SHOW);
            UpdateWindow(hwnd);
            let mut msg: MSG = std::mem::zeroed();
            while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            ExitCode::SUCCESS
        }
    }

    /// Segoe UI at `pt` points for the window's DPI (negative height = the
    /// character height, so sizes are true point sizes at any scaling).
    unsafe fn make_font(dpi: u32, pt: i32, weight: i32, underline: bool) -> HFONT {
        CreateFontW(
            // -(pt * dpi / 72): MulDiv without the extra windows-sys feature.
            -((pt * dpi as i32) / 72),
            0,
            0,
            0,
            weight,
            0,
            if underline { 1 } else { 0 },
            0,
            0,
            0,
            0,
            0,
            0,
            w("Segoe UI").as_ptr(),
        )
    }

    unsafe fn build_controls(hwnd: HWND, hinst: HINSTANCE) -> Box<State> {
        let cfg = config::installer_config();
        let bg_brush = CreateSolidBrush(BG);
        let crimson_brush = CreateSolidBrush(CRIMSON);
        let surface_brush = CreateSolidBrush(SURFACE);
        let border_brush = CreateSolidBrush(GRAY);
        // v0.1.1: all text ~+35% over v0.1.0 (title was ~22pt effective,
        // everything else the ~9pt DEFAULT_GUI_FONT).
        let dpi = {
            let d = GetDpiForWindow(hwnd);
            if d == 0 {
                96
            } else {
                d
            }
        };
        let header_font = make_font(dpi, 14, 600, false);
        let title_font = make_font(dpi, 32, 700, false);
        let subtitle_font = make_font(dpi, 14, 400, false);
        let link_font = make_font(dpi, 13, 400, true);
        let body_font = make_font(dpi, 12, 400, false);
        let button_font = make_font(dpi, 15, 700, false);
        let mut st = Box::new(State {
            view1: Vec::new(),
            view2: Vec::new(),
            view3: Vec::new(),
            bg_brush,
            crimson_brush,
            surface_brush,
            border_brush,
            fonts: vec![
                header_font,
                title_font,
                subtitle_font,
                link_font,
                body_font,
                button_font,
            ],
            install_dir: PathBuf::new(),
        });

        // ---- View 1: Welcome & License
        let header = make_control(
            hwnd,
            "STATIC",
            "Built by Sean Shaffer",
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
        let sub_text = if cfg.tagline.is_empty() {
            format!("Version {}", cfg.version)
        } else {
            format!("Version {}  -  {}", cfg.version, cfg.tagline)
        };
        let subtitle = make_control(
            hwnd,
            "STATIC",
            &sub_text,
            SS_CENTER,
            10,
            138,
            520,
            28,
            ID_SUBTITLE,
            hinst,
        );
        let license = make_control(
            hwnd,
            "STATIC",
            "View License Agreement",
            SS_CENTER | SS_NOTIFY,
            0,
            182,
            540,
            28,
            ID_LICENSE,
            hinst,
        );
        let cont = make_control(
            hwnd,
            "BUTTON",
            "Continue",
            (BS_OWNERDRAW | BS_DEFPUSHBUTTON) as u32,
            160,
            258,
            220,
            52,
            ID_CONTINUE,
            hinst,
        );
        set_font(header, header_font);
        set_font(subtitle, subtitle_font);
        set_font(license, link_font);
        set_font(cont, button_font);
        for h in [header, title, subtitle, license, cont] {
            st.view1.push(h);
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
            (BS_OWNERDRAW | BS_AUTORADIOBUTTON) as u32 | WS_GROUP,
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
            (BS_OWNERDRAW | BS_AUTORADIOBUTTON) as u32,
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
            WS_BORDER | ES_AUTOHSCROLL as u32,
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
            BS_OWNERDRAW as u32,
            408,
            122,
            92,
            32,
            ID_BROWSE,
            hinst,
        );
        set_font(browse, body_font);
        // Tooltips (scoped rule: non-standard / icon-only controls).
        let chk_desktop = make_control(
            hwnd,
            "BUTTON",
            "Create Desktop shortcut",
            (BS_OWNERDRAW | BS_AUTOCHECKBOX) as u32,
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
            (BS_OWNERDRAW | BS_AUTOCHECKBOX) as u32,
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
            (BS_OWNERDRAW | BS_AUTOCHECKBOX) as u32,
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
            (BS_OWNERDRAW | BS_AUTOCHECKBOX) as u32,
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
            (BS_OWNERDRAW | BS_AUTOCHECKBOX) as u32,
            40,
            286,
            440,
            28,
            ID_CHK_MINIMIZED,
            hinst,
        );
        let back = make_control(
            hwnd,
            "BUTTON",
            "Back",
            BS_OWNERDRAW as u32,
            40,
            338,
            120,
            44,
            ID_BACK,
            hinst,
        );
        let install = make_control(
            hwnd,
            "BUTTON",
            "Install",
            (BS_OWNERDRAW | BS_DEFPUSHBUTTON) as u32,
            320,
            338,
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
        set_checked(radio_user, cfg.default_scope == Scope::User);
        set_checked(radio_sys, cfg.default_scope == Scope::System);
        set_checked(chk_desktop, true);
        set_checked(chk_menu, true);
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
            118,
            500,
            30,
            ID_STATUS,
            hinst,
        );
        set_font(status, subtitle_font);
        let progress = CreateWindowExW(
            0,
            PROGRESS_CLASSW,
            std::ptr::null(),
            WS_CHILD | WS_VISIBLE,
            70,
            162,
            400,
            24,
            hwnd,
            ID_PROGRESS as isize as *mut c_void as HWND,
            hinst,
            std::ptr::null(),
        );
        let done = make_control(
            hwnd,
            "BUTTON",
            "Close",
            BS_OWNERDRAW as u32,
            160,
            242,
            220,
            50,
            ID_DONE,
            hinst,
        );
        set_font(done, button_font);
        let launch = make_control(
            hwnd,
            "BUTTON",
            "Launch",
            BS_OWNERDRAW as u32,
            390,
            244,
            110,
            46,
            ID_LAUNCH,
            hinst,
        );
        set_font(launch, body_font);
        st.view3.push(status);
        st.view3.push(progress);
        st.view3.push(done);
        st.view3.push(launch);

        show(&st.view2, false);
        // Conditional checkboxes hidden by config stay hidden in view 2.
        show(&st.view3, false);
        st
    }

    unsafe fn update_path_edit(hwnd: HWND, _st: &State) {
        let cfg = config::installer_config();
        let scope = if is_checked(GetDlgItem(hwnd, ID_RADIO_SYSTEM)) {
            Scope::System
        } else {
            Scope::User
        };
        let (local, pf) = base_dirs();
        let dir = crimsoninstall::resolve_install_dir(scope, &cfg.program_name, &local, &pf, None);
        set_text(GetDlgItem(hwnd, ID_EDIT_PATH), &dir.to_string_lossy());
    }

    unsafe fn collect_options(hwnd: HWND) -> (InstallOptions, PathBuf) {
        let cfg = config::installer_config();
        let scope = if is_checked(GetDlgItem(hwnd, ID_RADIO_SYSTEM)) {
            Scope::System
        } else {
            Scope::User
        };
        let path_text = get_text(GetDlgItem(hwnd, ID_EDIT_PATH));
        let (local, pf) = base_dirs();
        let default_dir =
            crimsoninstall::resolve_install_dir(scope, &cfg.program_name, &local, &pf, None);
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
                desktop_shortcut: is_checked(GetDlgItem(hwnd, ID_CHK_DESKTOP)),
                start_menu_shortcut: is_checked(GetDlgItem(hwnd, ID_CHK_STARTMENU)),
                autostart: cfg.show_autostart && is_checked(GetDlgItem(hwnd, ID_CHK_AUTOSTART)),
                run_in_tray: cfg.show_tray && is_checked(GetDlgItem(hwnd, ID_CHK_TRAY)),
                start_minimized: cfg.show_minimized
                    && is_checked(GetDlgItem(hwnd, ID_CHK_MINIMIZED)),
            },
            dir,
        )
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
            WM_CTLCOLORSTATIC => {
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
                let id = GetDlgCtrlID(lparam as HWND);
                SetBkMode(hdc, TRANSPARENT as i32);
                if id == ID_LICENSE {
                    SetTextColor(hdc, LINK);
                } else {
                    SetTextColor(hdc, WHITE);
                }
                st.bg_brush as LRESULT
            }
            WM_CTLCOLORBTN => {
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
                SetTextColor(dis.hDC, WHITE);
                let mut rc = dis.rcItem;
                match id {
                    ID_CONTINUE | ID_INSTALL | ID_DONE => {
                        FillRect(dis.hDC, &dis.rcItem, st.crimson_brush);
                        DrawTextW(
                            dis.hDC,
                            buf.as_ptr(),
                            len,
                            &mut rc,
                            DT_CENTER | DT_VCENTER | DT_SINGLELINE,
                        );
                    }
                    ID_CHK_DESKTOP | ID_CHK_STARTMENU | ID_CHK_AUTOSTART | ID_CHK_TRAY
                    | ID_CHK_MINIMIZED | ID_RADIO_USER | ID_RADIO_SYSTEM => {
                        // Owner-drawn check/radio: themed controls would
                        // paint the caption in system colours on a light
                        // box; here the caption is white on charcoal and
                        // the glyph is a charcoal box/circle with a
                        // crimson mark when checked.
                        FillRect(dis.hDC, &dis.rcItem, st.bg_brush);
                        let checked =
                            SendMessageW(dis.hwndItem, BM_GETCHECK, 0, 0) == BST_CHECKED as LRESULT;
                        let glyph = 18;
                        let top = dis.rcItem.top + (dis.rcItem.bottom - dis.rcItem.top - glyph) / 2;
                        let g = RECT {
                            left: dis.rcItem.left,
                            top,
                            right: dis.rcItem.left + glyph,
                            bottom: top + glyph,
                        };
                        if id == ID_RADIO_USER || id == ID_RADIO_SYSTEM {
                            let pen = CreatePen(PS_SOLID, 1, GRAY);
                            let old_pen = SelectObject(dis.hDC, pen);
                            let old_brush = SelectObject(dis.hDC, st.bg_brush);
                            Ellipse(dis.hDC, g.left, g.top, g.right, g.bottom);
                            SelectObject(dis.hDC, old_brush);
                            SelectObject(dis.hDC, old_pen);
                            DeleteObject(pen);
                            if checked {
                                let pen2 = CreatePen(PS_SOLID, 1, CRIMSON);
                                let old_pen2 = SelectObject(dis.hDC, pen2);
                                let old_brush2 = SelectObject(dis.hDC, st.crimson_brush);
                                Ellipse(dis.hDC, g.left + 5, g.top + 5, g.right - 5, g.bottom - 5);
                                SelectObject(dis.hDC, old_brush2);
                                SelectObject(dis.hDC, old_pen2);
                                DeleteObject(pen2);
                            }
                        } else {
                            FrameRect(dis.hDC, &g, st.border_brush);
                            if checked {
                                let inner = RECT {
                                    left: g.left + 4,
                                    top: g.top + 4,
                                    right: g.right - 4,
                                    bottom: g.bottom - 4,
                                };
                                FillRect(dis.hDC, &inner, st.crimson_brush);
                            }
                        }
                        rc.left += glyph + 10;
                        DrawTextW(
                            dis.hDC,
                            buf.as_ptr(),
                            len,
                            &mut rc,
                            DT_LEFT | DT_VCENTER | DT_SINGLELINE,
                        );
                    }
                    _ => {
                        // Plain push buttons (Back / Browse / Launch):
                        // charcoal surface, light border, white caption.
                        FillRect(dis.hDC, &dis.rcItem, st.surface_brush);
                        FrameRect(dis.hDC, &dis.rcItem, st.border_brush);
                        DrawTextW(
                            dis.hDC,
                            buf.as_ptr(),
                            len,
                            &mut rc,
                            DT_CENTER | DT_VCENTER | DT_SINGLELINE,
                        );
                    }
                }
                1
            }
            WM_COMMAND => {
                let id = (wparam & 0xFFFF) as i32;
                let st = &mut *(GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut State);
                match id {
                    ID_CONTINUE => {
                        show(&st.view1, false);
                        show(&st.view2, true);
                        let cfg = config::installer_config();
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
                    ID_LICENSE => {
                        let cfg = config::installer_config();
                        let path =
                            std::env::temp_dir().join(format!("{}-license.txt", cfg.program_name));
                        let _ = std::fs::write(&path, config::LICENSE_TEXT);
                        win::open_with_default_app(&path);
                        0
                    }
                    ID_BACK => {
                        show(&st.view2, false);
                        show(&st.view1, true);
                        0
                    }
                    ID_RADIO_USER | ID_RADIO_SYSTEM => {
                        update_path_edit(hwnd, st);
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
                                }
                            }
                        }
                        0
                    }
                    ID_INSTALL => {
                        let (opts, dir) = collect_options(hwnd);
                        // Elevation: system scope relaunches elevated and exits.
                        if opts.scope.needs_elevation() && !win::is_elevated() {
                            let params = cli::options_to_param_string(&opts);
                            if win::relaunch_elevated(&params) {
                                PostMessageW(hwnd, WM_CLOSE, 0, 0);
                            } else {
                                let text = w("Administrator permission was not granted, so the system-wide install cannot continue.");
                                let cap = w("Setup");
                                MessageBoxW(
                                    hwnd,
                                    text.as_ptr(),
                                    cap.as_ptr(),
                                    MB_OK | MB_ICONERROR,
                                );
                            }
                            return 0;
                        }
                        st.install_dir = dir;
                        show(&st.view2, false);
                        show(&st.view3, true);
                        ShowWindow(GetDlgItem(hwnd, ID_LAUNCH), SW_HIDE);
                        set_text(GetDlgItem(hwnd, ID_STATUS), "Installing...");
                        let hwnd_val = hwnd as isize;
                        std::thread::spawn(move || {
                            let target = hwnd_val as HWND;
                            let cfg2 = config::installer_config();
                            let (local, pf) = base_dirs();
                            let log_path = std::env::temp_dir()
                                .join(format!("{}-install.log", cfg2.program_name));
                            let mut log = InstallLog::new(Some(log_path));
                            PostMessageW(target, WM_APP_PROGRESS, 15, 0);
                            let exe = self_exe();
                            let result = perform_install(
                                &cfg2,
                                &opts,
                                config::PAYLOAD_BLOB,
                                &local,
                                &pf,
                                &exe,
                                false,
                                &mut log,
                            );
                            PostMessageW(target, WM_APP_PROGRESS, 85, 0);
                            match result {
                                Ok(report) => {
                                    let _ = report;
                                    PostMessageW(target, WM_APP_PROGRESS, 100, 0);
                                    PostMessageW(target, WM_APP_DONE, 1, 0);
                                }
                                Err(_) => {
                                    PostMessageW(target, WM_APP_DONE, 0, 0);
                                }
                            }
                        });
                        0
                    }
                    ID_DONE => {
                        PostMessageW(hwnd, WM_CLOSE, 0, 0);
                        0
                    }
                    ID_LAUNCH => {
                        let cfg = config::installer_config();
                        let target = st.install_dir.join(&cfg.exe_name);
                        win::shell_execute("open", &target, "");
                        PostMessageW(hwnd, WM_CLOSE, 0, 0);
                        0
                    }
                    _ => DefWindowProcW(hwnd, msg, wparam, lparam),
                }
            }
            WM_APP_PROGRESS => {
                let bar = GetDlgItem(hwnd, ID_PROGRESS);
                SendMessageW(bar, PBM_SETPOS, wparam, 0);
                0
            }
            WM_APP_DONE => {
                let ok = wparam == 1;
                if ok {
                    set_text(GetDlgItem(hwnd, ID_STATUS), "Installation complete.");
                    ShowWindow(GetDlgItem(hwnd, ID_LAUNCH), SW_SHOW);
                } else {
                    set_text(
                        GetDlgItem(hwnd, ID_STATUS),
                        "Installation failed - see install.log in the temp folder.",
                    );
                }
                0
            }
            WM_DESTROY => {
                let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut State;
                if !ptr.is_null() {
                    let st = Box::from_raw(ptr);
                    DeleteObject(st.bg_brush);
                    DeleteObject(st.crimson_brush);
                    DeleteObject(st.surface_brush);
                    DeleteObject(st.border_brush);
                    for f in &st.fonts {
                        DeleteObject(*f);
                    }
                    SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                }
                PostQuitMessage(0);
                0
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }
}
