# AI Packaging Contract — CrimsonInstall Packager Mode

**Schema version: v0.6.0** (bundle format version 2; version 1 bundles
remain readable). This document is the exact contract for an AI operator
packaging any of SEAN's Windows projects with CrimsonInstall. Follow it
literally; report results in the terms it defines.

Patterns in this contract — the
`<Name>-v<Version>-x64-Setup.exe` asset naming, the verify-after-pack
discipline, the `extract` command, per-user default scope, and the
declared Windows-version floor — follow SEAN's DevTools library
(`docs/08-packaging-seanpak.md`, `docs/09-release-and-verification.md`
in github.com/SeanShaffer88/DevTools).

## What you need

1. **The stub.** One prebuilt CrimsonInstall exe. The release asset
   `CrimsonInstall-v<ver>-x64-Setup.exe` **is** the stub — the same file
   is also the SampleApp demo installer (it carries the demo project as
   its build-time embedded fallback). Locally it also lives in the
   CrimsonInstall repo at `dist/CrimsonInstall-v<ver>-x64-Setup.exe`.
   A stub must carry **no appended bundle**: check with
   `crimsoninstall inspect <stub>` → `bundle: no`. If it says yes, run
   `crimsoninstall strip <file> --out <clean-stub.exe>` first.
2. **The pack tool.** The same exe. `pack` / `inspect` / `strip` are pure
   byte operations, so they work on any OS the binary runs on — including
   the host-built CLI binary on a Linux build VM (`cargo build` produces
   `target/debug/crimsoninstall` / `target/release/crimsoninstall`,
   which packs Windows stubs identically). No Rust toolchain is needed
   at packaging time when you already have a stub + a pack-capable binary.
3. **The project**: a payload folder (the program's files, with the main
   exe at its root) and a manifest (`installer.toml`, schema below).

No other prerequisites. No network, no signing, no external crates.

## Manifest schema (`installer.toml`)

Flat `key = value` lines; `#` comments; strings in double quotes.

| Field | Type | Default | Meaning |
|---|---|---|---|
| `program_name` | string (required, non-empty) | `SampleApp` | Display name; also the install folder name and Apps & Features name |
| `version` | string | `1.0.0` | Project version shown in the installer and `install.json` |
| `tagline` | string | *(empty)* | One line under the program name; also the shortcut description |
| `exe_name` | string (required, non-empty) | `SampleApp.bat` | Payload file (relative to payload root) that shortcuts and Launch point at |
| `publisher` | string | `Sean Shaffer` | Publisher recorded in `install.json` / Apps & Features |
| `license_file` | string | `license.txt` | License file name; at pack time it is resolved relative to the manifest (unless `--license` is given) and embedded as the license shown by the installer |
| `default_scope` | `user` \| `system` | `user` | Pre-selected install scope (`user` = `%LocalAppData%\Programs\<Prog>`, no UAC; `system` = `%ProgramFiles%\<Prog>`, UAC) |
| `show_autostart` | bool | `false` | Show the "start at login" checkbox |
| `show_tray` | bool | `false` | Show the "run in system tray" checkbox |
| `show_minimized` | bool | `false` | Show the "start minimized to tray" checkbox |
| `built_by` | string | `Built by Sean Shaffer` | View 1 header line; empty string hides it |
| `window_title` | string | `<Program> Setup` | Window title |
| `icon_file` | string (path) | `assets/icon.ico` | Project `.ico` (resolved relative to the manifest in pack mode). Template mode: embedded by `build.rs`. Pack mode (v0.6.0+): stamped into the stub's PE resources at pack time, replacing the stub icon at every size the `.ico` provides |
| `install_dir_name` | string | `program_name` | Install folder name (may differ from the display name) |
| `default_desktop` | bool | `true` | Initial state of the Desktop shortcut checkbox |
| `default_start_menu` | bool | `true` | Initial state of the Start Menu checkbox |
| `default_autostart` | bool | `false` | Initial state of the auto-start checkbox |
| `default_tray` | bool | `false` | Initial state of the tray checkbox |
| `default_minimized` | bool | `false` | Initial state of the minimized checkbox |
| `min_windows_build` | integer | `0` | Minimum Windows build (e.g. `22000` for Windows 11); `0` = no check. Install refuses below it with a clear message |
| `success_message` | string | *(empty)* | Shown on the Done view instead of the default text |
| `failure_message` | string | *(empty)* | Shown on the failure/cancelled view |
| `compression` | `store` \| `deflate` | `store` | Payload compression. `deflate` = hand-rolled DEFLATE (archive format v2, per-entry flag; v1 archives still unpack) |

Multiple executables — repeated sections (this is the implemented
syntax; it is **not** TOML array-of-tables):

```toml
[[extra_shortcut]]
exe = "Helper.exe"        # payload-relative path
name = "Helper"           # shortcut display name
desktop = true            # optional, default false
start_menu = true         # optional, default false
```

Extras receive shortcuts only (the primary `exe_name` stays the Launch
target), are recorded in `install.json` under `extra_shortcuts`, and
their shortcuts are removed on uninstall.

File associations — repeated sections (same repeated-section syntax,
**not** TOML array-of-tables), since v0.4.0:

```toml
[[file_association]]
extension = ".sax"            # required; normalized to lowercase with
                              # leading dot; body must be alphanumeric
prog_id = "SecondApp.Sax"     # optional; default <Program>.<Capitalized
                              # extension>, sanitized to [A-Za-z0-9._-]
description = "SecondApp Document"  # optional; default "<Program> File"
target = "SecondApp.bat"      # optional; payload-relative file that
                              # opens the document; default = exe_name.
                              # MUST exist in the payload — pack refuses
                              # the project otherwise
icon = "SecondApp.bat,0"      # optional; default "<target>,0"; the file
                              # part is expanded to its absolute install
                              # path at install time
command_args = "\"%1\""       # optional; default "\"%1\""; the open
                              # command is "<abs target>" + command_args
```

Registration is scope-aware: per-user installs write under
`HKCU\Software\Classes`, system installs under
`HKLM\Software\Classes` (extension default → ProgId, an
`OpenWithProgids` entry, and the ProgId's description / `DefaultIcon` /
`shell\open\command`). Associations are always applied when declared
(there is no checkbox). `install.json` records each association's
`previous_default` and `created_progid`; uninstall removes the Open
With entry, removes the ProgId only while it is still ours, and
restores the previous handler only while the current default is still
ours — upgrades keep the original pre-first-install handler.

**Honest Windows limit (state this when reporting):** on Windows
10/11 the *default* handler is governed by the user's hash-protected
`UserChoice` key, which cannot be set programmatically. This
registration lists the program in **Open With** everywhere and makes
it the default where Windows honours legacy defaults; an existing
`UserChoice` wins. CrimsonInstall does not attempt UserChoice hash
hacks.

Context verbs — repeated sections, since v0.5.0. A verb attaches a
right-click menu entry to the ProgId of an already-declared
`[[file_association]]` (sections are resolved after all associations,
so file order does not matter; a verb naming an undeclared extension
is a config error):

```toml
[[context_verb]]
extension = ".sax"            # required; must match a declared
                              # [[file_association]] extension
name = "edit"                 # required verb id, [A-Za-z0-9_-];
                              # unique per ProgId (case-insensitive);
                              # "open" is RESERVED (the association's
                              # own verb) and is a config error
label = "Edit with SecondApp" # optional menu text, stored verbatim
                              # ("&" marks the accelerator key);
                              # default "Open with <Program>"
target = "SecondApp.bat"      # optional; payload-relative; default =
                              # the association's target. MUST exist
                              # in the payload — pack refuses otherwise
icon = "SecondApp.bat,0"      # optional; default "<target>,0"; the
                              # file part is expanded to its absolute
                              # install path at install time
command_args = "--edit \"%1\""  # optional; default "\"%1\""; the verb
                              # command is "<abs target>" + command_args
default = false               # optional; true makes this verb the
                              # ProgId's default (double-click) verb.
                              # At most ONE default per ProgId
```

Registration writes `ProgId\shell\<name>` (default value = label,
plus an `Icon` value) and `ProgId\shell\<name>\command` under the
association's scope root; a default verb also sets the ProgId
`shell` key's default value to the verb name. `install.json` records
each verb (`created`, `was_default`) and the ProgId's
`previous_shell_default`; uninstall removes verbs whose command is
still what was written, leaves changed ones alone, and restores the
previous default verb only while the current shell default is still
ours.

## The one command

```sh
crimsoninstall pack \
  --manifest <project>/installer.toml \
  --payload  <project>/payload \
  --stub     <stub.exe> \
  --out      <Name>-v<Version>-x64-Setup.exe \
  --json
```

- Output naming is mandatory: `<Name>-v<Version>-x64-Setup.exe`, where
  Name/Version are the project's, from its manifest.
- Flag overrides (applied over the manifest, and the *merged* result is
  what gets embedded): `--name`, `--version`, `--exe`, `--tagline`,
  `--license <file>`, `--scope user|system`, `--autostart`,
  `--no-autostart`, `--tray`, `--minimized`.
- **Stamping (v0.6.0, default):** before appending the bundle, `pack`
  stamps the project's identity into a copy of the stub's PE resources:
  `RT_VERSION` is replaced with the project's VERSIONINFO
  (FileDescription "<Program> Setup", ProductName, File/ProductVersion
  from the manifest version, CompanyName = publisher,
  OriginalFilename = the output file name), and when the manifest sets
  `icon_file`, the project's `.ico` replaces the stub's icon at every
  size it provides. Everything else (notably the manifest) is preserved
  byte-for-byte; the PE checksum is zeroed. `--no-stamp` skips stamping
  and packs the pristine stub.
- `pack` refuses a stub that already carries a bundle, writes the output,
  then **verifies its own output** (footer, CRC, archive listing, config
  round-trip) before reporting success; on verification failure it
  deletes the output and exits 3.
- Exit codes: `0` ok · `2` usage error · `3` verification failed ·
  `4` I/O error. With `--json`, stdout is one JSON object with `out`,
  `size`, `sha256`, `stub_size`, `stamped_stub_size`, `stamped`
  (`{"version": bool, "icon": bool}`), `program_name`, `version`,
  `payload` (path + size per file).

## Verification you must run and report

After packing, always:

```sh
crimsoninstall inspect <Name>-v<Version>-x64-Setup.exe --json
```

Report: `bundle: true`, the config `program_name` / `version` /
`exe_name`, `crc_ok: true`, the payload listing (paths + sizes), and the
output's `sha256`. `inspect` also reads the stamped identity back from
the PE resources: `version_info` (the VERSIONINFO strings — expect the
project's name/version/publisher and the output file name as
OriginalFilename) and `icon` (`sizes`, and `custom: true` when a project
icon was stamped — `custom` is judged against the running binary's own
stub icon and is `null` when no reference is available). A packed
installer whose inspect output disagrees with the manifest is a failed
pack — do not ship it.

## How it works (so you can reason about failures)

- Layout: `[stub PE][bundle archive][32-byte footer]`. The bundle is the
  payload archive plus two virtual entries: `.crimson/config.toml`
  (the merged manifest) and `.crimson/license.txt`.
- At startup the installer reads its own tail: valid magic + length +
  CRC → the bundle's config/payload/license win. Anything invalid → it
  silently falls back to the stub's build-time embedded project.
- Install extraction skips `.crimson/` entries — they are metadata,
  never program files.
- The installer copies itself into the install folder as
  `Uninstall.exe`. **Size note (v0.6.0):** a packed installer copies
  only its stub prefix — the stamped stub, everything before the
  bundle — so the uninstaller stays stub-sized. Uninstall never reads
  the bundle (it works from `install.json` and the registry).
  Template-mode installs (no bundle) copy the whole file, as before.
- `strip` removes a bundle and returns the stub the file was packed
  from — the **stamped** stub for a default pack (stamping is
  idempotent: strip → pack reproduces the packed file byte-for-byte).
  For a `--no-stamp` pack, strip restores the pristine stub
  byte-for-byte (proven by test: pack → strip is an identity there).

Languages — since v0.9.0. The installer window ships its own text in
English, Spanish, French, German, Italian, Portuguese (Brazil), Russian,
Japanese, Korean and Simplified Chinese:

```toml
languages = "en,es,fr,de,it,pt-BR,ru,ja,ko,zh-Hans"  # offered in the window
tagline.de = "Dateien ablegen, Aktion wählen"        # per-language override
success_message.ja = "準備ができました。"
```

With two or more `languages`, the welcome view shows a language button
(native names in a menu); the window starts in the Windows display
language when it is offered, else the first one listed. `tagline`,
`success_message`, `failure_message` and `window_title` accept
`.<lang>` overrides; an unsupported code is a config error. CLI:
`--lang <code>`. Uninstall prompts stay English.

Post-install steps — repeated sections, since v0.9.0. A step runs a
program from the payload after a successful install (never on
`--dry-run` or `--extract`):

```toml
[[post_install]]
run = "MyApp.exe"                 # required; payload-relative, no ".."
args = "language {lang}"          # raw arguments; {lang} = the installer
                                  # language, {install_dir} = the folder
wait = true                       # optional, default true

[[post_install]]
run = "MyApp.exe"
args = "ffmpeg install --gui --language {lang}"
label = "Download and install FFmpeg"         # makes the step OPTIONAL:
label.de = "FFmpeg herunterladen und installieren"  # a checkbox
found_label = "FFmpeg is already installed"   # shown when detected
detect_paths = "%LOCALAPPDATA%\\Tools\\ffmpeg.exe;C:\\ffmpeg\\bin\\ffmpeg.exe"
detect_on_path = "ffmpeg.exe"     # also look in every PATH folder
default = true                    # initial checkbox state
```

A step without `label` always runs. One with a `label` is a checkbox on
the Options view (it takes a row left free by hidden autostart / tray /
minimized options; a step that does not fit runs per `default`). When
`detect_paths` (`;`-separated, `%VAR%` expanded; write `\\` for a
backslash) or `detect_on_path` finds a file, the step is skipped and the
window shows `found_label` instead of the checkbox. A step that fails to
start or exits non-zero does not undo the install: it is logged, and the
Done view says a step did not finish. CrimsonInstall itself still has no
network code: a step that downloads something is the payload program's
own work.

CLI: `--optional all|none|<i,j>` picks the optional steps (0-based over
all `[[post_install]]` sections). Without it, a `--silent` install runs
only the required steps; an interactive one follows `default`. The GUI's
elevated relaunch passes `--lang` and `--optional` along. `--json`
results gain `language` and `post_install_failures`.

Optional components — repeated sections, since v0.12.0. A component is a
named, optional subset of payload files; the Options view shows one
checkbox per component and the CLI takes `--components a,b`. Only the
selected components' files are installed, and the selection is recorded
in `install.json` as `components[]` (uninstall and `--verify` respect
it). Files no component claims are the implicit "core" and always
install:

```toml
[[component]]
id = "docs"                   # required; unique; [a-z0-9_-]
label = "Documentation"       # checkbox text (label.<lang> overrides);
                              # default = the id
default = true                # pre-checked when no --components is given
files = "docs/**;README.txt"  # ";"-separated payload-relative globs
                              # (* within a segment, ** across, ? one char)
depends = "core-extras"       # optional; other component ids pulled in
                              # transitively (must exist; no self-dep)
```

A payload file may be claimed by at most one component — a double claim
is a config error at plan/pack time.

Task phases and sandboxed verbs — since v0.12.0. `[[task]]` generalizes
`[[post_install]]` to four phases and adds whitelisted in-installer
actions (`verb`) that need no payload program:

```toml
[[task]]
phase = "pre_install"         # pre_install | post_install |
                              # pre_uninstall | post_uninstall
                              # (default post_install)
verb = "registry_set"         # instead of run: mkdir | copy | delete |
                              # registry_set | registry_delete | shortcut
root = "HKCU"                 # registry verbs: HKCU or HKLM only
key = "Software\MyApp"
name = "Installed"
value = "1"

[[task]]
phase = "post_install"
verb = "mkdir"
path = "data/cache"           # file verbs are confined to the install
                              # folder; ".." and absolute paths are refused
```

A `pre_install` task that fails aborts the install before anything is
written. `{install_dir}` and `{lang}` expand in verb params. `run`/`args`
still work as in `[[post_install]]`; an entry needs `run` XOR `verb`.

Replacing an older installer — since v0.17.0:

```toml
legacy_uninstall_keys = "{GUID}_is1"   # `;`-separated key names under
                        # ...\CurrentVersion\Uninstall, not paths
```

While a listed key is registered (this account or the whole machine) and
Setup owns no copy, every install is refused with uninstall-first
guidance. `--force` does not bypass it. A copy Setup already installed
keeps updating.

Running copies, program data and stray files — since v0.10.0:

```toml
close_running = true    # close copies running from the install folder
                        # before installing over it or uninstalling it
data_dirs = "%APPDATA%\\MyApp;%LOCALAPPDATA%\\MyApp"   # the program's
                        # own settings/caches/downloads
uninstall_remove = "%APPDATA%\\Microsoft\\Windows\\SendTo\\MyApp.lnk"
                        # files the program creates outside its folder
```

`close_running`: the window asks first ("MyApp is running. Close it and
continue?"); command-line installs and uninstalls close without asking.
Closing posts `WM_CLOSE` to the program's top-level windows, waits up to
5 seconds, then ends the process. `data_dirs`: `--clean` deletes them;
the interactive uninstall (Uninstall.exe, or Apps & Features) asks, with
the total size; `--silent` uninstalls keep them. `uninstall_remove`
files go on every uninstall. Both lists accept only absolute paths at
least two folders deep after `%VAR%` expansion (an unknown variable or
`C:\ProgramData` is dropped, never deleted). The uninstall prompts use
the language recorded in `install.json` (`language`, new in v0.10.0).
Apps & Features also gets a `QuietUninstallString`
(`Uninstall.exe --uninstall --silent`), which package managers use.

## Known limitations (state these, don't hide them)

- A packed exe's identity is the **stamped** one (v0.6.0): project
  VERSIONINFO always, project icon when `icon_file` is set — without
  `icon_file` the packed exe keeps the stub's icon. `strip` returns
  the stamped stub, not the pristine one (use `pack --no-stamp` when
  byte-exact stub recovery matters). Stamping zeroes the PE checksum
  (the binaries are unsigned).
- A packed install into a non-empty folder that isn't a previous
  install of the same project needs the user's Overwrite confirmation
  (GUI) or `--force` (CLI); a previous install of ours upgrades in
  place.
- An installer older than the installed version is a downgrade. The
  window asks first: it shows the installed version and the installer
  version, and a yes installs the older version. A no changes nothing.
  The CLI still refuses a silent downgrade without `--force`. No
  prompt appears in a headless run.
- Output is **unsigned** (SEAN's standing rule: no signing unless
  required). Windows SmartScreen will warn on first run.
- **No integrity guarantee beyond the bundle CRC.** The CRC-32 on a
  packed bundle catches accidents, not tampering: it is not
  cryptographic, so anyone who can substitute a packed exe can also
  recompute the CRC and swap the payload. Distribute packed
  installers over a channel you trust, or verify the release's
  `SHA256SUMS.txt` out-of-band before running one.
- The packed exe's Windows GUI/install behaviour is field-verified
  (packed installs were run on a real Windows PC); pack / inspect /
  strip themselves are verified on the build host.

## Portable mode: `extract`

```sh
crimsoninstall extract <Setup.exe> --to <dir> [--json]
crimsoninstall --extract --to <dir>        # embedded project, no bundle file
```

Extracts the payload only — no registry writes, no shortcuts, no
uninstaller, no `install.json`. This is the portable / run-once path
for a project: unpack it anywhere and run the exe in place.

## PortableApps.com Format: `paf-tree`

```sh
crimsoninstall paf-tree --manifest <project>/installer.toml \
  --payload <project>/payload --out <AppNamePortable> \
  [--name X --version Y --exe Z --appid A --category C --description D
   --homepage U --language L --package-version X.Y.Z.W] [--force] [--json]
crimsoninstall paf-tree … --invoke-installer <PortableApps.comInstaller.exe> \
  [--installer-timeout-secs 600]
```

With `--invoke-installer`, the official installer is run on the tree
right away (it receives the tree directory as its only argument) and
the command reports the `*.paf.exe` files it produced next to the tree
— only ones new since the invocation; the installer owns its output
naming. If the installer fails, that is an io error (exit 4) and the
generated tree stays valid on disk. An installer that exits
successfully but produces no new `.paf.exe` is likewise an io error.

**The unattended contract.** Run from the command line, the official
installer (PortableApps.com Installer **3.9.22** is the tested
version) builds without a GUI and exits on success — but only when
the tree is complete. Its builder source shows every missing piece
becomes either an interactive prompt or a logged error, and a logged
error parks the wizard on its finish page instead of exiting; on a
headless CI runner the process then waits forever. The tree must
therefore contain, and `paf-tree` guarantees or refuses to build:

- an `.exe` at the tree root (the launcher slot — filled with a copy
  of the `Start` executable named `<AppID>.exe`)
- `help.html` at the tree root
- `App/AppInfo/appicon.ico`, `appicon_16.png` and `appicon_32.png`
- `appinfo.ini` with `[Details] Name` / `AppID` and `[Version]
  DisplayVersion` / `PackageVersion`
- a `[Control] Start` whose target file exists in the tree (it must
  point into the payload area, `App\<BaseAppName>\...`)

Because a blocked installer hangs silently, `--invoke-installer`
runs it under a timeout: `--installer-timeout-secs N`, default **600**
(0 = wait forever). On timeout the installer is killed and the error
names the checklist above. Keep the timeout bounded in CI — an
incomplete tree otherwise surfaces only when the CI job itself is
killed hours later (this exact hang cost a release run ~30 minutes
before it was caught by hand).

Generates a **PortableApps.com Format directory tree**, not a `.paf.exe`:

```text
<AppNamePortable>/
  <AppID>.exe                   copy of the Start executable (root
                                launcher slot the installer requires)
  App/AppInfo/appinfo.ini       generated from installer.toml + [paf]
  App/AppInfo/appicon.ico       copied from icon_file (validated)
  App/AppInfo/appicon_<N>.png   PNG frames of that icon; the required
                                16/32 sizes are derived when absent
  App/AppInfo/installer.ini     generated when [paf] close_exe is set
  App/AppInfo/EULA.txt          copied from license_file, when the
                                manifest names one and it exists
  App/<BaseAppName>/...         the payload, unmodified
  Data/                         empty; where the app should write settings
  help.html                     minimal, generated
```

The `.paf.exe` itself is an NSIS installer produced by the official
PortableApps.com Installer — CrimsonInstall does not replace it. The
tree it consumes is the deliverable here, and the PA.c Installer is
scriptable from the command line:

```sh
PortableApps.comInstaller.exe <AppNamePortable>
#   → <AppNamePortable>_<PackageVersion>.paf.exe
```

Name the output directory after the AppID — the PA.c Installer derives
the `.paf.exe` filename from it.

The `[paf]` section of `installer.toml` (all keys optional; unknown
keys are errors) carries the PA.c-specific fields:

```toml
[paf]
name = "SecondApp Portable"    # default: "<program_name> Portable"
appid = "SecondAppPortable"    # default: "<program_name>Portable"; letters/digits/-/_ only
base_app_name = "SecondApp"    # default: program_name; the App\<base> folder
category = "Utilities"         # omitted when empty
description = "Does things"    # default: tagline; omitted when empty
homepage = "https://example.com"   # omitted when empty
language = "Multilingual"      # default: Multilingual
shareable = true               # [License] flags; all default to false — set them honestly
open_source = true
freeware = true
commercial_use = true
package_version = "2.5.0.0"    # default: version zero-padded to 4 numeric parts
start = "App\\SecondApp\\SecondApp.bat"   # default: App\<base>\<exe_name>
close_exe = "App\\SecondApp\\helper.bat"  # executable the official installer
                              # should close before installing (package-root-
                              # relative); generates App/AppInfo/installer.ini
close_name = "SecondApp Helper" # friendly name (CloseName=); optional
```

Overrides from the CLI beat the `[paf]` section, and `--name`/`--version`/
`--exe` change the underlying project config first (same override order
as `pack`). `--force` writes into an existing directory, creating and
overwriting CrimsonInstall's own files and leaving anything else there
alone; without it, an existing output directory is a verification
failure (exit 3).

Icon handling: `icon_file` is **required** for `paf-tree` — without
it there is no `appicon.ico`, and the installer will not build. The
validated `.ico` is copied as `appicon.ico`, and every PNG frame
inside it is also written as `appicon_<width>.png` (width 0 in the
ICO directory = 256). The two sizes the installer checks for,
`appicon_16.png` and `appicon_32.png`, are **derived** when the icon
has no PNG frame at that size: the best frame (exact size first,
then smallest larger, then largest smaller; PNG or BMP/DIB) is
decoded and scaled with the crate's own PNG codec. DIB frames at 8,
24 and 32bpp convert; a frame in any other depth, or an icon with no
usable frame at all, is a verification failure (exit 3) naming the
gap — `paf-tree` never emits a tree the installer would reject or
prompt on. `installer.ini` is written only when `close_exe` is set
and does not name the same executable as `Start` (the official
installer already checks that one); it carries a `[CheckRunning]`
section with `CloseEXE=` and, when set, `CloseName=`.

License handling: the manifest's license text lands in
`App/AppInfo/EULA.txt`, the slot the official installer reads the
license agreement from. A manifest that explicitly sets
`license_file` to a file that cannot be read is a verification
failure; a project that never ships the default `license.txt` simply
gets no `EULA.txt` (the installer does not require one).

Two honest limits:

- **Settings portability.** A real PAF app must keep its settings
  inside `Data\`. Apps that already write settings next to their exe
  work as-is (`Start` points straight at the payload exe). Apps that
  write into `%APPDATA%` need the official PortableApps.com Launcher
  (a separate NSIS-based tool); CrimsonInstall does not replace it.
- **Verification is structural.** `paf-tree` verifies the tree it
  wrote (appinfo.ini read-back, payload file count, and the files
  the installer checks for: root `.exe`, icon set, `Start` target)
  on the build host. What it does not do is run the PA.c Installer
  for you (use `--invoke-installer` for that), so whether the final
  `.paf.exe` behaves well in the PA.c Platform still depends on the
  official toolchain on a real Windows PC.
- **The root `<AppID>.exe` is a copy, not a launcher.** It fills the
  launcher slot with the app itself, which is right for apps that
  are portable by design. An app that needs the real PortableApps.com
  Launcher (settings redirection) can replace that file with a
  generated launcher afterwards; `paf-tree --force` leaves a root
  `<AppID>.exe` whose bytes differ from the `Start` executable
  untouched.

## Worked example

The repo carries a complete second project at `examples/second-project/`
(manifest + license + a small payload; its manifest sets
`compression = "deflate"`). Packaging it:

```sh
crimsoninstall pack \
  --manifest examples/second-project/installer.toml \
  --payload  examples/second-project/payload \
  --stub     dist/CrimsonInstall-v0.6.0-x64-Setup.exe \
  --out      SecondApp-v2.5-x64-Setup.exe --json
crimsoninstall inspect SecondApp-v2.5-x64-Setup.exe --json
```

Expected inspect result: `bundle: true`, program `SecondApp`, version
`2.5`, exe `SecondApp.bat`, payload listing `SecondApp.bat` and
`data/note.txt`, `crc_ok: true`, and `version_info` showing
ProductName `SecondApp`, FileVersion `2.5` (the example sets
`icon_file`, so the packed exe is stamped with its icon).

The same example carries a `[paf]` section, so it also demonstrates
PAF tree mode:

```sh
crimsoninstall paf-tree \
  --manifest examples/second-project/installer.toml \
  --payload  examples/second-project/payload \
  --out      SecondAppPortable --json
```

Expected `appinfo.ini`: AppID `SecondAppPortable`, Category
`Utilities`, `Shareable=true` / `OpenSource=true` / `Freeware=true` /
`CommercialUse=true` (all set in the example's `[paf]` section),
`PackageVersion=2.5.0.0`, `Start=App\SecondApp\SecondApp.bat`.
