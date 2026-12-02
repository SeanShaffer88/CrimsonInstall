# PARITY.md — brief → implementation

| Brief requirement | Implementation | Where |
|---|---|---|
| Native Windows 11 x64, static, zero runtime deps | Rust + windows-sys 0.59 only; `+crt-static` for windows-gnu (`.cargo/config.toml`) | `Cargo.toml` |
| Charcoal + crimson, compact centered single window | `#1A1A1E` bg, `#DC2645` owner-draw primaries, centered 540×430, minimal chrome + DWM dark title bar | `src/main.rs` gui |
| Single-view transitions, no sidebar | Control groups shown/hidden in the same window | `src/main.rs` gui |
| Header "Built by Sean Shaffer" | View 1 header static, crimson | View 1 |
| Dynamic program name/version/tagline | Generated constants from `installer.toml` | `build.rs`, `src/config.rs` |
| License hyperlink opens plain-text license in default editor | Link static writes embedded license to `%TEMP%\<Prog>-license.txt`, `ShellExecuteW` open | View 1, `src/win.rs` |
| Prominent Continue button | Owner-draw crimson default push button | View 1 |
| Per-user scope, no UAC | `%LocalAppData%\Programs\<Prog>` | `resolve_install_dir` |
| System-wide scope, UAC | `%ProgramFiles%\<Prog>`; elevated relaunch via `runas` with serialized args when not elevated | `src/main.rs`, `src/win.rs`, `src/cli.rs` |
| Custom path Browse override | Edit field + `SHBrowseForFolderW` picker | View 2 |
| Desktop / Start Menu shortcuts | `IShellLinkW` + `IPersistFile` hand-rolled COM vtables | `src/win.rs` |
| Conditional checkboxes (autostart / tray / minimized) | Shown only when `show_*` is true in `installer.toml` | View 2, `build.rs` |
| Install button → progress → completion | Background thread, `WM_APP` progress messages, progress bar, Launch on completion | View 3 |
| Embedded payload extraction | Length-prefixed archive from `payload/`, traversal-guarded extraction | `build.rs`, `src/lib.rs`, `src/install.rs` |
| Autostart registry entry | HKCU `Run` value (with `--minimized` when chosen) | `src/win.rs` |
| Tray/minimized choices recorded | `install.json` in the install dir | `install_json` |
| Uninstaller in Apps & Features | HKCU/HKLM `Uninstall\<Prog>` matching scope; installer copies itself as `Uninstall.exe`; `--uninstall` removes files/shortcuts/registry/Run | `src/install.rs`, `src/win.rs` |
| One-file configurability + payload folder | `installer.toml` + `payload/` only; proven by `different_config_produces_different_project_install` test | repo root, `tests/` |
| Full CLI parity | `--install --uninstall --clean --silent --json --dry-run --verbose/--debug/--trace --scope --dir --desktop/--no-desktop --start-menu/--no-start-menu --autostart --tray --minimized --launch` | `src/cli.rs` |
| Per-Monitor DPI v2 | Embedded application manifest via windres | `build.rs` |
| Session log | `%TEMP%\<Prog>-install.log`, names/lengths only | `src/install.rs` |
| No telemetry/cloud | No network code anywhere | — |

Deviations: none from the brief. Chrome choice (minimal chrome over
borderless) is justified in the README, as the brief allowed.
