## TL;DR

CrimsonInstall is SEAN's reusable native Windows installer template: one
compact charcoal + crimson window (Welcome & License → Options → Progress →
Done), written in Rust with `windows-sys` only, statically linked, no runtime
dependencies. To package a different project you edit **one file**
(`installer.toml`) and swap the contents of **`payload/`** — no code changes.

## Reuse in 3 steps

1. Replace everything in `payload/` with your program's files.
2. Edit `installer.toml`: `program_name`, `version`, `tagline`, `exe_name`
   (the payload file shortcuts point at), `publisher`, and which conditional
   checkboxes appear (`show_autostart`, `show_tray`, `show_minimized`), plus
   `default_scope`.
3. Rebuild (`cargo build --release --target x86_64-pc-windows-gnu`, or
   `scripts/build-release.ps1` on Windows). The resulting exe *is* the
   installer for your project; it also copies itself into the install folder
   as `Uninstall.exe`.

A test (`different_config_produces_different_project_install`) proves the
same operations install two different projects from two different configs.

## What the installer does

- **View 1 — Welcome & License:** "Built by Sean Shaffer" header, the program
  name / version / tagline from `installer.toml`, and a *View License
  Agreement* link that writes the embedded license to
  `%TEMP%\<Prog>-license.txt` and opens it in the user's default text editor
  (no cramped embedded scroll box).
- **View 2 — Options:** per-user (`%LocalAppData%\Programs\<Prog>`, no admin)
  or system-wide (`%ProgramFiles%\<Prog>`), a custom-path field with Browse,
  Desktop / Start Menu shortcut checkboxes, and the conditional per-project
  checkboxes enabled in `installer.toml` (auto-start at login, run in tray,
  start minimized to tray).
- **View 3 — Progress → Done:** extraction runs on a background thread with a
  progress bar; the window never freezes. Completion offers **Launch**.
- **Backend:** embedded payload extraction (length-prefixed archive built by
  `build.rs`; no zip crate), `.lnk` shortcuts via hand-rolled `IShellLinkW`
  COM vtables, auto-start via the HKCU `Run` key, tray/minimized choices
  recorded in `install.json` inside the install folder, and an Apps &
  Features entry (HKCU or HKLM, matching scope) whose uninstaller is the
  installer binary itself in `--uninstall` mode.
- **Elevation:** choosing system scope without admin rights relaunches the
  installer elevated (`ShellExecuteW` "runas") with the chosen options
  serialized as CLI arguments — the argument round-trip is lossless and
  tested.
- A session log is written to `%TEMP%\<Prog>-install.log` (file names and
  lengths only; payload contents are never logged). No telemetry, no network.

## Design decisions

- **Minimal chrome, not borderless.** The window uses a caption + system
  menu + minimize box (no resize/maximize) with the DWM immersive dark title
  bar. A fully borderless window with hand-drawn caption buttons was
  rejected: it re-implements keyboard, screen-reader and snap behaviour that
  Windows gives for free, for no benefit at this fixed size.
- **Views are control groups in one window**, shown/hidden — no wizard
  sidebar, no page stack.
- **Operations first.** All install logic lives in `src/install.rs` /
  `src/lib.rs` as testable operations; the GUI (`src/main.rs`) and CLI are
  thin surfaces over them.
- Charcoal `#1A1A1E` background, crimson `#DC2645` accents (owner-drawn
  primary buttons), white/gray text via `WM_CTLCOLOR*`. Per-Monitor DPI v2
  via the embedded manifest.

## Command line

Every GUI capability is available from the command line:

| Command | Effect |
|---|---|
| *(no args)* | Open the installer window |
| `--install` | Install without the window |
| `--uninstall` | Remove the installed program |
| `--clean` | Same removal path as `--uninstall` (files, shortcuts, registry, Run entry) |
| `--scope user\|system` | Install scope |
| `--dir <path>` | Custom install directory |
| `--desktop` / `--no-desktop` | Desktop shortcut on/off |
| `--start-menu` / `--no-start-menu` | Start Menu shortcut on/off |
| `--autostart` | Start at Windows login (HKCU Run) |
| `--tray` / `--minimized` | Record tray choices in `install.json` |
| `--launch` | Launch the program after install |
| `--silent` | No prompts or windows |
| `--json` | Machine-readable result |
| `--dry-run` | Print the plan; change nothing |
| `--verbose` / `--debug` / `--trace` | Logging verbosity |
| `--help` / `--version` | Usage / version |

Running the copied `Uninstall.exe` with no arguments asks for confirmation,
then uninstalls.

## Build

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
cargo clippy --target x86_64-pc-windows-gnu --all-targets -- -D warnings
cargo build --release --target x86_64-pc-windows-gnu
```

`scripts/build-release.ps1` stages `dist/` with the demo (SampleApp)
installer as `CrimsonInstall-v0.1.1-x64-Setup.exe`, a Portable.zip of the
template source + demo installer, and `SHA256SUMS.txt`.

## Sample payload honesty note

The sample payload's main file is `SampleApp.bat` (a script that says hello)
plus text files — a template cannot ship a meaningful sample `.exe` built
for every project. Real projects drop their real `.exe` into `payload/` and
set `exe_name` to it; shortcuts then point at the real program.

## Status

v0.1.1. Windows runtime behaviour (actual install, UAC prompt, shortcut
creation, uninstall on a real PC) is **Unverified** — see `QUALITY.md`.
