# Crimstall

Build a small Windows setup program from a reusable template.

Crimstall is the new name for CrimsonInstall. The repository, `crimsoninstall` command, and published file names keep the old name for compatibility. Existing build scripts do not need to change.

**On this page:** [Start here](#start-here) · [Guide](#help-and-reference)

## Start here

Start with the example if you want to package your own app. This is a developer template, not an installer users need to add to Windows.

[Downloads](https://github.com/SeanShaffer88/CrimsonInstall/releases)

## Help and reference

<details>
<summary>Usage and troubleshooting</summary>

## TL;DR

Crimstall is a reusable Windows installer for small tools. One
window, three steps: Welcome & License → Options → Progress → Done.
It is written in Rust, uses only the `windows-sys` crate, and has no
runtime dependencies.

To use it for a new project, you change one file (`installer.toml`)
and replace the files in `payload/`. No code changes.

There are two ways to build an installer:

- **Template mode:** edit `installer.toml`, swap the payload, rebuild.
- **Pack mode (v0.2.0+):** no rebuild. A prebuilt stub exe takes any
  project's config and payload and produces its Setup.exe in one
  command:

```sh
crimsoninstall pack --manifest <project>/installer.toml \
  --payload <project>/payload --stub <stub.exe> \
  --out <Name>-v<Version>-x64-Setup.exe --json
crimsoninstall inspect <Name>-v<Version>-x64-Setup.exe --json
```

The stub is the `CrimsonInstall-v<ver>-x64-Setup.exe` release asset.
Packing appends the project as a bundle to a copy of the stub. At
startup the installer checks the bundle (magic + CRC) and uses it; if
the bundle is missing or damaged, it falls back to the project built
into the stub. The full pack-mode contract is in
[`docs/AI_PACKAGING.md`](docs/AI_PACKAGING.md), with a worked example
in `examples/second-project/`.

What each version added is in `CHANGELOG.md`. In short: v0.3.0 added
optional DEFLATE compression, cancellable installs, and a portable
`extract` mode; v0.4.0 added file associations; v0.5.0 added
right-click menu verbs; v0.6.0 made `pack` stamp the project's name,
version, and icon into the packed exe; v0.7.0 added a built-in
`--verify` check, version awareness with a downgrade guard, an
"Associate file types" opt-out, `hash`, `--log-to-install-dir`, and
long-path warnings; `paf-tree` now emits PNG icon frames and an
optional `installer.ini`.

## Unsigned

The output is not signed. Windows SmartScreen will warn on first run;
click *More info → Run anyway*. This is a deliberate choice: these
installers are for SEAN's own projects on his own machines, and a
self-signed certificate would not remove the warning.

## Example

A tray tool called TrayNote, with a helper program:

- `payload/` holds the files exactly as they should land on disk:
  `TrayNote.exe`, `TrayNoteHelper.exe`, `data/default-notes.txt`.
- `installer.toml` sets `program_name`, `exe_name`, and any extras,
  such as `compression = "deflate"`, `default_tray = true`, and an
  `[[extra_shortcut]]` entry for the helper.
- After install, the install folder contains `install.json`. It
  records the install choices (scope, shortcuts, autostart, tray,
  minimized) and the list of installed files. The installed program
  reads its own choices from that file at startup. The uninstaller
  reads the file list from it.

## How this compares to Inno Setup, NSIS, and WiX

CrimsonInstall does one narrow job: putting SEAN's own small Windows
tools onto his own machines. The established installers are better
than it at almost everything else.

**Inno Setup** is the right default for most people. It has decades
of use behind it, much stronger compression (LZMA2), a scripting
engine for custom install logic, support for components, tasks, and
languages, and an answer for nearly every edge case. If you need any
of that, use Inno.

**NSIS** has a smaller stub, a mature scripting language, and a large
plugin ecosystem. It has been hardened over years of use in awkward
cases (locked files, programs in use, downgrades) that a young
installer has not met yet.

**WiX** builds real MSI packages: deployment through Group Policy,
Intune, or SCCM, transactional rollback, and patching. Anything
going to a managed fleet of PCs belongs in WiX. CrimsonInstall does
not make MSI packages at all.

**Where CrimsonInstall is better — a short list:**

- One config file. No scripting language and no XML to learn.
- Pack mode: a new project's Setup.exe needs no rebuild and no
  toolchain. It can be driven end to end by a script.
- Every action the window can do is also a command-line command.
  The install plan exists as data before anything is written to
  disk or the registry, so it can be tested and previewed.
- Zero dependencies. The whole installer, compression included, is
  small enough to read and audit in one sitting.
- It looks and behaves like SEAN's other tools, because it is one.

**Where CrimsonInstall is worse — plainly:**

- Weaker compression than zlib/7-Zip at high settings (greedy
  chain-1 matching; see Design decisions).
- No MSI, no enterprise deployment, no languages other than English,
  no component or task system.
- Young and little-tested in the real world. Parts of its Windows
  behaviour are still unverified on a real PC (see Status). Inno,
  NSIS, and WiX have millions of installs behind them.
- Windows only, and maintained by one person.

For SEAN's small tools, those losses do not bite. For most other
installers, they might.

## What the installer does

- **Welcome & License:** shows the program name, version, and tagline
  from `installer.toml`. The license can be read inside the window
  (the **Read License** button).
- **Options:** install for the current user
  (`%LocalAppData%\Programs\<Prog>`, no admin needed) or for all
  users (`%ProgramFiles%\<Prog>`). A custom folder can be picked.
  Checkboxes cover Desktop and Start Menu shortcuts, file-type
  association (when the project declares any), plus any per-project
  options the config enables (start at login, run in tray, start
  minimized). If the target folder holds another program's files,
  the installer stops and asks first; reinstalling the same version
  is an upgrade, and a downgrade needs `--force`. A damaged install
  of ours can be restored with `--repair` (payload re-extracted over
  the existing folder, no uninstall round-trip). Before extracting,
  it checks free disk space and, if the config sets one, the minimum
  Windows build.
- **Progress:** follow the file count and amount of data during copying.
  Setup names other steps instead of estimating their progress. Select
  **Details** to scroll through or copy recent messages while Setup runs.
  **Cancel** stops copying and rolls back the changes made in this run.
  For an install for all users, the progress view opens after Windows
  gets your permission.
- **Done:** offers Launch, Open install folder, and View log. On
  failure it offers View log and Copy log path.
- **Shortcuts and registration:** `.lnk` shortcuts are made with
  hand-written COM code. Start-at-login uses the HKCU `Run` key.
  The program gets an Apps & Features entry (HKCU or HKLM, matching
  the install scope). The uninstaller is the installer itself,
  copied into the install folder as `Uninstall.exe`.
- **File associations (v0.4.0):** each `[[file_association]]` section
  registers a file type under `Software\Classes` and lists the
  program in **Open With**. `install.json` records the handler that
  was there before; uninstall restores it and removes only what this
  install created.
- **Right-click verbs (v0.5.0):** each `[[context_verb]]` section
  adds a right-click menu entry to a file type. A verb marked
  `default = true` becomes the double-click action. Uninstall
  removes the verbs it added and restores the previous default.
- **Components (v0.12.0):** `[[component]]` sections in `installer.toml`
  (id, label, default, `files` globs, `depends`) become checkboxes in the
  Options view; only selected components' files are installed, and the
  selection is recorded in `install.json`.
- **Task phases (v0.12.0):** `[[task]]` sections with
  `phase = "pre_install" | "post_install" | "pre_uninstall" | "post_uninstall"`.
- **Elevation:** if the user picks all-users install without admin
  rights, the installer relaunches itself elevated with the chosen
  options passed as command-line arguments.
- **Logging:** a session log goes to `%TEMP%\<Prog>-install.log` (or
  into the install folder itself with `--log-to-install-dir`). It
  lists file names and sizes only, never file contents. There is no
  telemetry and no network use.
- **Verify (`--verify`):** re-checks an install against its
  `install.json` — every payload file present with matching CRC, the
  uninstaller in place, the uninstall/Run registry entries, and the
  shortcuts. Exit code 0 when everything passes.

## Gotchas

- **Long paths:** a deep custom install folder plus deep payload
  paths can pass the classic 260-character limit. The default
  per-user location avoids this.
- **Antivirus false positives:** a custom archive format, hand-made
  shortcuts, and a program that copies itself as `Uninstall.exe` can
  trip heuristic scanners on unsigned builds. All the code is in
  this repo.
- **Uninstall self-delete:** `Uninstall.exe` cannot delete itself
  while it runs, so it schedules its own deletion at the next
  reboot. Until then the install folder may hold only
  `Uninstall.exe`. That is expected.
- **File associations and UserChoice:** on Windows 10/11 the default
  program for a file type is set by the user's `UserChoice` registry
  key. That key is protected by a hash and cannot be set by a
  program; CrimsonInstall does not try. Registration puts the
  program in **Open With** and makes it the default only where
  Windows still honours the older rules. If a `UserChoice` already
  exists, it wins, and the user picks the new program once through
  *Open with → Choose another app → Always*.

## Reuse in 3 steps

1. Replace everything in `payload/` with your program's files.
2. Edit `installer.toml`: `program_name`, `version`, `tagline`,
   `exe_name`, `publisher`, `default_scope`, and which checkboxes
   appear (`show_autostart`, `show_tray`, `show_minimized`).
3. Rebuild with `cargo build --release --target
   x86_64-pc-windows-gnu`, or use pack mode. The result is your
   project's installer.

## Design decisions

- **Normal window, not borderless.** The window keeps its title bar,
  system menu, and minimize button, with a dark title bar. A
  borderless window would have to rebuild keyboard, screen-reader,
  and snap behaviour that Windows provides free.
- **One window, three views.** The views are groups of controls
  shown and hidden in a single window. There is no wizard sidebar.
- **Operations first.** All install logic lives in `src/install.rs`
  and `src/lib.rs` as operations that can be tested without the
  window. The window and the command line are thin layers over them.
- **Compression stays dependency-free and auditable.** The DEFLATE
  decoder is complete: it reads stored, fixed-Huffman, and
  dynamic-Huffman blocks. The encoder tokenizes the input with
  lazy matching over hash chains (depth 128, 32 KB window), then writes both a
  fixed-Huffman and a dynamic-Huffman block — the dynamic tables are
  built from the payload's actual symbol frequencies, with
  length-limited trees and run-length-coded code lengths — and keeps
  the smaller serialization. Skewed data that the fixed table handled
  poorly now compresses in the zlib mid-level neighbourhood; high-
  setting zlib/7-Zip still win on mixed or binary payloads thanks to
  lazy matching and block splitting. A compression crate was
  considered and rejected: a new dependency adds code this project
  cannot audit line by line, and the hand-rolled encoder is
  cross-checked against Python zlib in the tests. The full reasoning
  is in `src/deflate.rs`. The archive format did not change; an
  entry that will not compress is still stored as-is.
- **Colours:** charcoal `#1A1A1E` background, dark crimson `#951B22`
  accents. Per-Monitor DPI v2, set in the embedded manifest.

## Sample payload

The sample payload is a `SampleApp.bat` script that says hello, plus
text files. A template cannot ship a real sample program for every
project. Real projects put their real `.exe` in `payload/` and set
`exe_name` to it.

## Status

v0.17.0. Uninstall keeps files that Setup did not install. If the
installed-file list is missing or damaged, use Setup to repair the app.
Setup scales its controls and text together and shows real install progress.
The installer has been field-verified on a real Windows PC —
install, UAC elevation, shortcuts, file associations, uninstall, failed-upgrade
restore, components, task phases, and the update channel (run-sheet runs 1–10)
— and end to end under Wine; see `QUALITY.md` for the per-area evidence. A field run-sheet
is ready at [`docs/FIELD_VERIFICATION.md`](docs/FIELD_VERIFICATION.md)
with an automated checker (`scripts/field-verify.ps1`, incl. scripted runs 7–10).

Design notes for the next big capabilities (components/tasks, a sandboxed
task DSL, and an opt-in update channel) are in
[`docs/EXTENSIBILITY.md`](docs/EXTENSIBILITY.md). Pack,
inspect, strip, and extract are verified on the build host,
including two proof packs in `dist/proof/`.

</details>

<details>
<summary>Build, tests and automation</summary>

## Command line

Everything the window can do can be done from the command line:

| Command | Effect |
|---|---|
| *(no args)* | Open the installer window |
| `--install` | Install without the window |
| `--uninstall` | Remove the recorded installed files and keep other files |
| `--clean` | Same as `--uninstall` (also removes data folders) |
| `--keep-data` | On uninstall/clean, keep the program's data folders |
| `--components a,b` | Install only these `[[component]]`s (default: config defaults) |
| `update --manifest <url> [--check-only]` | Check/download an update (HTTPS + SHA-256 only) |
| `--scope user\|system` | Install scope |
| `--dir <path>` | Custom install directory |
| `--desktop` / `--no-desktop` | Desktop shortcut on/off |
| `--start-menu` / `--no-start-menu` | Start Menu shortcut on/off |
| `--associate` / `--no-associate` | Register (or not) the declared file associations |
| `--autostart` | Start at Windows login (HKCU Run) |
| `--tray` / `--minimized` | Record tray choices in `install.json` |
| `--launch` | Launch the program after install |
| `--silent` | No prompts or windows |
| `--json` | Machine-readable result |
| `--dry-run` | Print the plan; change nothing |
| `--verify [--dir <path>]` | Check an installed program against its `install.json` (files + CRC, registry, shortcuts) |
| `--force` | Install into a non-empty folder that is not ours; also allows a deliberate downgrade |
| `--repair` | Re-extract the payload over our existing install (no uninstall round-trip, no downgrade guard) |
| `--log <path>` | Session log path (default `%TEMP%\<Prog>-install.log`) |
| `--log-to-install-dir` | Also write the session log into the install folder (`install.log`) |
| `--verbose` / `--debug` / `--trace` | Logging verbosity |
| --help / --version | Usage / version |
| `--third-party-notices` | Read the licenses for the included fonts |
| `pack …` | Build a bundled Setup.exe from a stub (see `docs/AI_PACKAGING.md`) |
| `inspect <exe>` | Report a file's bundle, config, payload list, and SHA-256 |
| `strip <exe> --out <stub>` | Remove a bundle, returning the stub it was packed from |
| `extract <exe> --to <dir>` | Write payload files only — no registry, shortcuts, or uninstaller |
| `paf-tree …` | Generate a PortableApps.com Format directory tree; `--invoke-installer` hands it to the official PA.c Installer and reports the `.paf.exe` (see `docs/AI_PACKAGING.md`) |
| `hash <file>… [--json]` | SHA-256 sums for arbitrary files, SHA256SUMS format (`<hex>  <path>`) |

Running `Uninstall.exe` with no arguments asks for confirmation,
lists what will and will not be removed, then uninstalls.

## Build

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
cargo clippy --target x86_64-pc-windows-gnu --all-targets -- -D warnings
cargo build --release --target x86_64-pc-windows-gnu
```

`scripts/build-release.ps1` stages `dist/` with the demo installer,
a Portable.zip, and `SHA256SUMS.txt`.

</details>
