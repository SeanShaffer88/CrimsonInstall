## TL;DR

CrimsonInstall is SEAN's reusable native Windows installer template: one
compact charcoal + crimson window (Welcome & License → Options → Progress →
Done), written in Rust with `windows-sys` only, statically linked, no runtime
dependencies. To package a different project you edit **one file**
(`installer.toml`) and swap the contents of **`payload/`** — no code changes.

**Packager mode (v0.2.0):** no rebuild is needed at all. One prebuilt stub
(the `CrimsonInstall-v<ver>-x64-Setup.exe` asset *is* the stub — it is also
the SampleApp demo installer) packages any project with a single command:

```sh
crimsoninstall pack --manifest <project>/installer.toml \
  --payload <project>/payload --stub <stub.exe> \
  --out <Name>-v<Version>-x64-Setup.exe --json
crimsoninstall inspect <Name>-v<Version>-x64-Setup.exe --json
```

The packer appends the project's config + payload as a bundle to a copy of
the stub; at startup the installer validates the bundle (magic + CRC) and
uses it, falling back to its embedded project if anything is off. The full
AI operator contract — manifest schema, verification steps, known
limitations — is [`docs/AI_PACKAGING.md`](docs/AI_PACKAGING.md), with a
worked example at `examples/second-project/`. `strip` removes a bundle
and returns the (stamped, see v0.6.0) stub it was packed from.

**v0.3.0 adds:** optional DEFLATE compression (hand-rolled inflate +
fixed-Huffman/LZ77 encoder, archive format v2, v1 still readable),
cancellable installs with rollback, collision + disk-space guards, a
richer `installer.toml` (header/title/icon, default checkbox states,
minimum Windows build, custom success/failure messages, extra shortcut
executables), PE VERSIONINFO from the project config, a portable
`extract` mode, and a prepared field-verification run-sheet
([`docs/FIELD_VERIFICATION.md`](docs/FIELD_VERIFICATION.md)).

**v0.4.0 adds file associations:** `[[file_association]]` sections in
`installer.toml` register the program for its file types under
`Software\Classes` (HKCU per-user / HKLM system), record the previous
handler in `install.json`, and uninstall restores it — see the
UserChoice note under Gotchas for the honest Windows limit.

**v0.5.0 adds right-click verbs:** `[[context_verb]]` sections attach
extra commands ("Edit with …", "Print", …) to an association's ProgId
— `shell\<verb>` label + icon + command under the same scope root. A
verb marked `default = true` becomes the double-click action. Verbs
are recorded in `install.json` and removed on uninstall with the same
care rules as associations; the previous default verb is restored.

**v0.6.0 completes the roadmap:** `pack` stamps the project's
VERSIONINFO (and its `icon_file` icon, when set) into the stub's PE
resources before appending the bundle, so a packed exe carries the
project's own identity in Explorer and file Properties;
`pack --no-stamp` keeps the pristine stub. Packed installs now copy
only the stub prefix as `Uninstall.exe` (uninstall never reads the
bundle), and the repo gains a root `LICENSE` (same MIT text as
`license.txt`) for GitHub license detection.

## Unsigned by design

CrimsonInstall's output is **unsigned** — SEAN's standing rule is no code
signing unless something actually requires it. There is no certificate,
so Windows SmartScreen will warn on first run ("Windows protected your
PC") and the user clicks *More info → Run anyway*. That is expected, not
a defect: these installers are for SEAN's own projects and his own
machines, and a self-signed cert would not remove the warning anyway.

## How I use this for my own projects

A real-shaped example — a tray utility called TrayNote with a helper:

1. **Payload** (`payload/` in template mode, or the `--payload` folder in
   pack mode) holds the program exactly as it should land on disk:

   ```text
   payload/
     TrayNote.exe
     TrayNoteHelper.exe
     data/default-notes.txt
   ```

2. **Manifest** extras beyond the basics:

   ```toml
   program_name = "TrayNote"
   exe_name = "TrayNote.exe"
   compression = "deflate"
   default_tray = true
   default_minimized = true
   [[extra_shortcut]]
   exe = "TrayNoteHelper.exe"
   name = "TrayNote Helper"
   desktop = false
   start_menu = true
   ```

3. **Pack** (no rebuild; `pack` already names the output per-project):

   ```sh
   crimsoninstall pack --manifest TrayNote/installer.toml \
     --payload TrayNote/payload --stub CrimsonInstall-v0.3.0-x64-Setup.exe \
     --out TrayNote-v1.0-x64-Setup.exe --json
   ```

4. **What the install records** — `install.json` in the install folder:

   ```json
   {
     "program_name": "TrayNote",
     "scope": "user",
     "autostart": true,
     "tray": true,
     "start_minimized": true,
     "files": ["TrayNote.exe", "TrayNoteHelper.exe", "data/default-notes.txt"],
     "extra_shortcuts": [{"exe": "TrayNoteHelper.exe", "name": "TrayNote Helper"}]
   }
   ```

5. **The installed app reads its own flags at startup.** TrayNote looks
   for `install.json` next to its exe and reads `tray` /
   `start_minimized` (the autostart Run entry passes `--minimized` when
   start-minimized was chosen):

   ```json
   { "tray": true, "start_minimized": true }
   ```

   Two booleans are all the app needs; no registry probing, no config
   file of its own.

## Gotchas

- **DPI scaling:** the manifest declares Per-Monitor DPI v2, so the
  window is crisp on mixed-DPI multi-monitor setups — but control sizes
  are fixed pixels, so at 300% scaling the 540×430 window is physically
  large. That is deliberate (compact installer), not a bug.
- **Long paths:** install dirs under deep custom paths can exceed the
  classic 260-char limit for the payload's deepest files. Prefer the
  default per-user location; Windows' long-path opt-in also helps.
- **Antivirus false positives:** a hand-rolled archive format + hand-
  rolled COM shortcut code + a binary that copies itself as
  `Uninstall.exe` can trip heuristic scanners. The code is all in this
  repo; expect the occasional false positive on unsigned builds.
- **Stub icon/metadata in pack mode:** since v0.6.0, `pack` **stamps**
  the project's VERSIONINFO — and its `icon_file` icon, when the
  manifest sets one — into the stub's PE resources before appending
  the bundle, so a packed exe shows the project's identity. Two
  honest edges: `strip` returns the *stamped* stub (stamping is
  idempotent, so strip → pack reproduces the packed file exactly;
  use `pack --no-stamp` when you need the pristine stub back
  byte-for-byte), and the stamped exe's PE checksum is zeroed
  (the binaries are unsigned; a stale checksum would be worse).
- **Self-delete happens at reboot:** `Uninstall.exe` cannot delete
  itself while running, so it schedules deletion with
  `MoveFileEx(MOVEFILE_DELAY_UNTIL_REBOOT)`. The install folder may
  contain only `Uninstall.exe` until the next reboot — that is the
  design, not leftover residue.
- **Cancel rolls back only this run's files:** cancelling mid-extract
  removes the files extracted in that run; files from a previous install
  of the same program are left alone.
- **File associations vs. UserChoice (Windows 10/11):** the *default*
  handler for an extension is governed by the user's `UserChoice`
  registry key, which is hash-protected and **cannot** be set
  programmatically — CrimsonInstall does not attempt UserChoice hash
  hacks. The `Software\Classes` registration makes the program the
  default where Windows still honours legacy defaults and lists it in
  **Open With** everywhere; if a `UserChoice` already exists for the
  extension, it wins, and the user picks the new handler once via
  *Open with → Choose another app → Always*. That is a Windows rule,
  not an installer defect.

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

- **View 1 — Welcome & License:** configurable header (`built_by`, default
  "Built by Sean Shaffer"; empty hides it), the program
  name / version / tagline from `installer.toml`, a *View License
  Agreement* link that writes the embedded license to
  `%TEMP%\<Prog>-license.txt` and opens it in the user's default text editor,
  plus a **Read here** button that shows the license in a read-only view
  inside the window with a Back button.
- **View 2 — Options:** per-user (`%LocalAppData%\Programs\<Prog>`, no admin)
  or system-wide (`%ProgramFiles%\<Prog>`), a custom-path field with Browse,
  Desktop / Start Menu shortcut checkboxes (initial states from
  `default_desktop` / `default_start_menu`), and the conditional per-project
  checkboxes enabled in `installer.toml` (auto-start at login, run in tray,
  start minimized to tray). If the target folder already holds someone
  else's files (no `install.json` of ours), a warning view asks
  Overwrite / Abort first; our own previous install upgrades in place.
- **View 3 — Progress → Done:** extraction runs on a background thread with a
  progress bar and an "Extracting <file> — N of M" detail line; the window
  never freezes. **Cancel** stops mid-extract and rolls back this run's
  files. Completion offers **Launch now**, **Open install folder** and
  **View log**; the failure view offers **View log** and **Copy log path**.
  Before extraction the installer checks free disk space (payload × 1.1)
  and, when `min_windows_build` is set, the running Windows build.
- **Backend:** embedded payload extraction (length-prefixed archive built by
  `build.rs`; no zip crate), `.lnk` shortcuts via hand-rolled `IShellLinkW`
  COM vtables, auto-start via the HKCU `Run` key, tray/minimized choices
  recorded in `install.json` inside the install folder, and an Apps &
  Features entry (HKCU or HKLM, matching scope) whose uninstaller is the
  installer binary itself in `--uninstall` mode.
- **File associations (v0.4.0):** each `[[file_association]]` section
  registers an extension under `Software\Classes` in the scope's root:
  the extension's default value points at a ProgId with a description,
  a `DefaultIcon`, and a `shell\open\command`; an `OpenWithProgids`
  entry lists the program in **Open With**. `install.json` records the
  handler that was there before (`previous_default`) and whether the
  ProgId key was created by us; uninstall removes the Open With entry,
  removes the ProgId only when it is still ours, and restores the
  previous handler — anything another program claimed in the meantime
  is left alone. The Options view shows a "Will associate: …" line
  when a project declares associations.
- **Context verbs (v0.5.0):** each `[[context_verb]]` section adds a
  right-click menu entry to an association's ProgId:
  `shell\<name>` carries the menu label and an `Icon`, and
  `shell\<name>\command` the command line (`"<abs target>"` + args).
  `default = true` makes the verb the ProgId's double-click action
  (the `shell` key's default value). `install.json` records each verb
  (`created`, `was_default`) and the ProgId's previous shell default;
  uninstall removes each verb whose command is still what we wrote,
  leaves changed ones alone, and restores the previous default verb.
  The Options view adds a "Right-click: …" line when verbs exist.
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
| `--dry-run` | Print the plan; change nothing (uninstall prints the will/won't-remove list) |
| `--force` | Install into a non-empty folder that isn't ours |
| `--log <path>` | Session log path (default `%TEMP%\<Prog>-install.log`) |
| `--verbose` / `--debug` / `--trace` | Logging verbosity |
| `--help` / `--version` | Usage / version |
| `pack …` | Packager mode: build a bundled Setup.exe from a stub (see `docs/AI_PACKAGING.md`) |
| `inspect <exe>` | Report a file's bundle, config, payload listing and SHA-256 |
| `strip <exe> --out <stub>` | Remove a bundle, returning the stub it was packed from (stamped, unless packed with `--no-stamp`) |
| `extract <exe> --to <dir>` | Portable mode: payload files only — no registry, shortcuts or uninstaller |
| `--extract --to <dir>` | Same portable extraction for the embedded project |

Running the copied `Uninstall.exe` with no arguments asks for confirmation
— listing what will and will not be removed — then uninstalls.

## Build

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
cargo clippy --target x86_64-pc-windows-gnu --all-targets -- -D warnings
cargo build --release --target x86_64-pc-windows-gnu
```

`scripts/build-release.ps1` stages `dist/` with the demo (SampleApp)
installer as `CrimsonInstall-v0.6.0-x64-Setup.exe`, a Portable.zip of the
template source + demo installer, `SHA256SUMS.txt`, and a program-named
copy of the demo (`SampleApp-v1.0.0-x64-Setup.exe`) showing the naming
`pack` produces per project.

## Sample payload honesty note

The sample payload's main file is `SampleApp.bat` (a script that says hello)
plus text files — a template cannot ship a meaningful sample `.exe` built
for every project. Real projects drop their real `.exe` into `payload/` and
set `exe_name` to it; shortcuts then point at the real program.

## Status

v0.6.0. Windows runtime behaviour (actual install, UAC prompt, shortcut
creation, file-association registration, uninstall on a real PC) is
**Unverified** — see `QUALITY.md`;
a complete field run-sheet is prepared at
[`docs/FIELD_VERIFICATION.md`](docs/FIELD_VERIFICATION.md) with an
automated post-condition checker (`scripts/field-verify.ps1`).
Pack / inspect / strip / extract are verified on the build host,
including two proof packs in `dist/proof/` (SampleApp and the
second-project example, the latter with `compression = "deflate"`, each
with its `inspect --json` output).
