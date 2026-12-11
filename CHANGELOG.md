# Changelog

All notable changes to CrimsonInstall, written for the people who use it.
Newest first.

## [Unreleased]

- **Setup has new fonts.** Headings use Barlow. Options and buttons use Source Sans 3. Windows fonts remain in use for high contrast and for languages that need them.
- **Setup text fits at higher display scales.** The window, text, and buttons grow together. Setup adjusts when you move it to another screen and keeps its controls in view.

- **You can use Setup with the keyboard on every page.** Press Tab and
  Shift+Tab to move between options and buttons. Press Space to select
  or clear an option, and Enter to select a button. Use the arrow keys
  to choose who the app is for. Before this fix the keyboard worked only
  on the progress page.
- **Screen readers now announce options as check boxes and radio
  buttons, and say whether each one is selected.** Before this fix they
  read every option as a button with no state. Options look the same.
- **Component options now show a check box.** Before this fix they
  looked like plain buttons and did not show whether they were selected.
- **A post-install step that Setup already found is shown as
  unavailable.** It is a statement, not a choice, so it is skipped when
  you press Tab.

- **Setup shows how much data it has processed.** The bar moves as Setup
  copies large files. Setup names the steps it cannot measure. The bar
  does not show completion before Setup completes its work.
- **Select Details to see what Setup is doing.** Scroll through the
  current messages or select text to copy it.
- **Setup uses a dark crimson accent.** Buttons use white text and show
  a border when you select them with the keyboard.
- **Setup shows progress and Details for all users.** This view opens
  after you give Windows permission. The first Setup window shows the
  result. If you open the app there, it uses your original Windows permissions.

- **Setup updates the copy you already have.** It shows the installed
  version and folder. To change who can use the app, uninstall the
  current copy first. Setup does not move app data.

## [0.15.0] - 2026-12-09

- **Uninstall tasks now run.** The `Uninstall.exe` copy placed at
  install time now carries the project config. Before this fix the
  copy held no config. It fell back to the template config. A
  `pre_uninstall` or `post_uninstall` task never ran, and `--clean`
  did not see the project data folders. The copy still leaves the
  payload out, so it stays small.

## [0.14.0] - 2026-12-09

- **The installer window now asks before a downgrade.** Run an older
  installer over a newer install. The window shows the installed
  version and the installer version. It asks one question. A yes
  installs the older version. A no changes nothing on disk.
- **The command line does not change.** `--install --silent` still
  refuses a downgrade without `--force`. No prompt appears in a
  headless run.

## [0.13.0] - 2026-12-05

- **Uninstall is now all-or-nothing for the registry.** If an uninstall
  fails partway through, the registry entries it had already removed
  (file associations, context menus) are put back exactly as they were,
  instead of leaving a half-removed state behind.
- **One installer at a time.** While an install or uninstall is running,
  a lock file in the install folder blocks a second copy from starting
  on the same folder, so two installers can no longer trip over each
  other.
- **Smarter `--verify`.** `--verify --repair-if-needed` now checks the
  installed files and, only if something is missing or changed, puts the
  correct files back automatically — one command to check *and* fix.
- **Uninstall feedback.** `--uninstall --feedback "<text>"` writes your
  note into the uninstall log (for example why the program was removed).
- **High-contrast mode.** When Windows high-contrast is on, the
  installer window follows it and uses the system colors, so text stays
  readable.
- **Progress shows an estimated time remaining** next to the file being
  installed.
- **Not in this release:** an ARM64 installer binary (needs a build
  runner with the MSVC ARM64 workload — the release workflow already
  tries, best-effort), binary delta patches and per-component registry
  tracking (deliberately deferred to keep the format simple), and signed
  update manifests (no certificate available; the update channel stays
  SHA-256-verified over HTTPS).

## [0.12.1] - 2026-12-05

- **Fixed: a write error during extraction now also restores the old
  files.** Cancel and post-extraction failures already put previous file
  contents back; a mid-extraction write error (e.g. disk full, locked
  file) used to exit without restoring files already replaced in that
  run. Every extraction error now restores the old version.

## [0.12.0] - 2026-12-05

- **Optional components.** A project can now split its files into named
  groups (`[[component]]` in installer.toml). The installer window shows
  each group as a checkbox, and `--components a,b` picks them from the
  command line. Only the selected groups' files get installed, and the
  choice is remembered in the install record.
- **Tasks before and after install/uninstall.** `[[task]]` sections can
  now run at four points: before installing, after installing, before
  uninstalling, and after uninstalling. A before-install task that
  fails stops the install before anything is written.
- **Safe built-in task actions.** A task can also use a `verb` instead of
  running a program: `mkdir`, `copy`, `delete`, `registry_set`,
  `registry_delete`, or `shortcut`. File actions are locked inside the
  install folder and registry actions only touch HKCU/HKLM — a task can
  never reach outside them.
- **ARM64 support in CI.** Every build is compile-checked for Windows
  ARM64 (`aarch64-pc-windows-msvc`), and the release workflow tries to
  produce a ready-to-run `*-arm64-Setup.exe` (best-effort until a runner
  image ships the MSVC ARM64 workload).
- **Optional update check.** `crimsoninstall update --manifest <https-url>`
  (add `--check-only` to just look) downloads a small update manifest
  over HTTPS only, tells you whether a newer version exists (it will not
  downgrade you), and if you ask it to, downloads the new installer to
  your temp folder after checking its SHA-256 checksum. It never runs
  during a normal install, and it never runs the downloaded file for you.

## [0.11.1] - 2026-12-05

- **Fixed: a failed upgrade no longer damages the old version.** If an
  upgrade failed partway through (or you pressed Cancel), the installer
  used to delete the files it had just written — which, on an upgrade,
  could leave the previously installed version broken. It now puts the
  old files back exactly as they were, so a failed upgrade leaves the
  old version working.

## [0.11.0] - 2026-12-05

- **Safer installs.** If anything goes wrong after the files are copied
  (writing the install record, registry entries, shortcuts, startup
  entry), the installer now undoes everything it just did instead of
  leaving a half-finished install behind.
- **Faster upgrades.** When you reinstall over an existing install, files
  that haven't changed are left alone instead of being rewritten.
- **Cancel works mid-file.** Pressing Cancel now stops even a large file
  partway through, not just between files.
- **Keep your data.** New `--keep-data` flag: uninstalling (or cleaning)
  can now leave the program's data folders untouched.
- **ARM64 is checked in CI.** Every build is now also compile-checked for
  Windows on ARM64 (Copilot+ PCs). A ready-to-run ARM64 installer is not
  shipped yet — that needs a build machine with the ARM64 toolchain.
- **Smaller installers.** The built-in compressor now matches smarter
  (lazy matching), so compressed payloads come out smaller — smaller than
  standard zlib at its default level on our test files — with still zero
  external dependencies.
- **No more cut-off text.** On the final screen, a long install path now
  ends with "…" instead of being chopped off.

## [0.10.1] - 2026-12-05

- **Linux build of the command-line tool.** Releases now include a Linux
  tarball (`CrimsonInstall-v<ver>-x64-linux.tar.gz`) for the non-GUI
  commands (pack, inspect, strip, extract, hash), with its checksum in
  SHA256SUMS.txt.
- **Docs touch-up.** The README's Status section was four versions out of
  date; it now reflects reality.
- **Cleaner builds on any machine.** Code checks now pass on non-Windows
  machines too; the Windows build checks are unchanged.

## [0.10.0] - 2026-12-05

- **Close running copies of the program.** When installing over or
  uninstalling a program that is currently running from the install
  folder, the installer asks first and then closes it (politely at
  first, forcefully after 5 seconds).
- **Knows about the program's data folders.** New `data_dirs` setting:
  folders where the program keeps its own data. `--clean` removes them,
  and the interactive uninstall asks, showing how much space they use.
- **Cleans up files the program created elsewhere.** New
  `uninstall_remove` setting: e.g. a Send To shortcut the program made —
  removed on every uninstall.
- **Uninstall prompts in the installer's language.** The language chosen
  during install is remembered and used for uninstall prompts.
- **Works better with package managers.** The Apps & Features entry now
  includes a quiet uninstall command, so tools like winget can remove the
  program without prompts.
- **Better contrast.** The accent colour was tuned to a readable red
  (`#ff8172`) with dark text on the main buttons and checkboxes.

## [0.9.0] - 2026-12-04

- **The installer window speaks 10 languages.** English, Spanish,
  French, German, Italian, Brazilian Portuguese, Russian, Japanese,
  Korean, and Simplified Chinese are built in. If a project offers two or
  more, the welcome screen gets a language button, and the window opens
  in your Windows display language when available. The tagline and the
  success/failure messages can be translated per language, and there is
  a `--lang <code>` flag for scripts.
- **Run something after install — optionally.** `[[post_install]]` steps
  run a program from the payload after a successful install. A step with
  a label becomes a checkbox; `detect_paths` / `detect_on_path` skip the
  step (and say so) when what it provides is already on the machine. A
  failed step is reported but does not undo the install. New
  `--optional all|none|<i,j>` flag; silent installs run optional steps
  only when named. The installer itself still makes no network calls.
- **More of the window is translated** (progress, result, and warning
  text), and `--json` install results now include the language and any
  post-install failures.

## [0.8.1] - 2026-12-02

- **PortableApps.com trees now build completely, and can't hang forever.**
  The generated folder was missing up to three things the official
  PortableApps.com Installer checks for, which could stall it for ~30
  minutes. Now: the root launcher `.exe` slot is filled, the 16px and
  32px icons are always produced, the license lands where the installer
  actually reads it (`EULA.txt`), `icon_file` is required, the `start`
  path is validated against the payload, and `--invoke-installer` runs
  under a timeout (default 10 minutes) instead of waiting forever.

## [0.8.0] - 2026-12-02

- **Repair mode (`--repair`).** Re-copies the payload over an existing
  install of ours to fix a damaged or tampered install — no uninstall
  round-trip. Downgrades are allowed in repair mode (you're restoring
  files, not changing versions); every other safety check still applies.
- **Smarter compression.** The built-in compressor now builds its
  Huffman tables from the payload's actual byte frequencies, so lopsided
  content compresses much better than before — on par with mid-level zlib
  on our test files. Still fully hand-rolled, still zero dependencies, and
  the archive format is unchanged (old archives still install).
- **Safer decompression.** The decompressor now refuses to expand beyond
  a set limit, so a maliciously crafted archive can't force a huge
  memory allocation.
- **Release process hardened.** Release builds now derive the version from
  Cargo.toml (one source of truth) and compute SHA256SUMS.txt with the
  installer's own `hash` command. CI now runs the full documented gate,
  including the Windows release build, with read-only permissions.
  Workflow actions are pinned to exact commit hashes.
- **Releases are tag-only.** Push a version tag and CI builds the assets
  and publishes the release with this changelog's section as the notes.
  Nothing is uploaded by hand anymore.
- **Honest docs.** docs/AI_PACKAGING.md now says plainly that the packed
  bundle's CRC is a corruption check, not a security guarantee — verify
  SHA256SUMS.txt out of band. `scripts/field-verify.ps1` now uses the
  built-in `--verify` as its core.

## [0.7.1] - 2026-12-02

Three real-world bugs fixed (found by running a packed installer on an
actual PC), plus welcome-screen changes:

- **Checkboxes and scope buttons now actually work.** They were built
  with conflicting styles, so no check mark was ever shown and every
  option was silently read as "off" — meaning choices like the Desktop
  shortcut and install scope were ignored. Clicks now update the visible
  state, with a clear crimson mark.
- **Packed installers show the project icon again.** The icon was stored
  correctly but Windows couldn't find it (resource entries in the wrong
  order), so packed installers showed the generic icon. Fixed, with a
  test that reads the raw bytes back.
- **Welcome screen layout.** The tagline no longer gets cut off at the
  window edge; it sits under the program name and can wrap to two lines.
- **License button renamed to "Read License"** and widened so the words
  fit; the old external link is gone.
- **Accent colour deepened** to `#AC1E36` (the old one read as pink).

## [0.7.0] - 2026-12-02

(First shipped in v0.7.1 above.)

- **Built-in verification (`--verify`).** Check an installed program
  against its install record: every file present and unmodified
  (checksummed), the uninstaller in place, registry entries, startup
  entry, file associations, and shortcuts. `--json` for scripts; exit
  code 0 only when everything passes.
- **Version awareness.** Upgrades and same-version reinstalls are
  described in the output; a downgrade is refused unless you pass
  `--force`. Version comparison understands that 1.9 < 1.10.
- **File associations can be opted out.** New "Associate file types"
  checkbox on the Options screen plus `--associate` / `--no-associate`.
- **Small wins.** `hash <file>...` prints SHA-256 sums in standard
  format; `--log-to-install-dir` keeps a copy of the session log in the
  install folder; long install paths that would exceed Windows' 260-char
  limit now produce a warning before anything is written.
- **PortableApps.com support (`paf-tree`).** Turn a project into a
  PortableApps.com Format folder that the official PA.c Installer can
  pack, with `--invoke-installer` to run it immediately. Icon PNG frames
  and an optional `installer.ini` are included.
- **Much stronger edge-case testing** (very long paths, Unicode file
  names, 10,000-file payloads) and a plain-English README section
  comparing CrimsonInstall honestly with Inno Setup, NSIS, and WiX.

## [0.6.0] - 2026-12-01

- **Packed installers look like the real project.** `pack` now stamps the
  project's name, version, and icon into the installer's file properties
  and icon, so it shows up correctly in Explorer and the title bar.
- **`inspect` shows the stamped identity** (version info and icon sizes).
- **`pack --no-stamp`** packs the untouched stub when you want byte-exact
  reproducibility.
- **Smaller uninstaller for packed installs.** Packed installers now copy
  just the lean stub as Uninstall.exe instead of the whole file.
- **GitHub now detects the MIT license** (a root LICENSE file was added).

## [0.5.0] - 2026-12-01

- **Right-click menu entries for your file types.** `[[context_verb]]`
  sections add entries like "Edit with …" to the right-click menu of a
  declared file type. One verb can be the double-click default. Uninstall
  removes the entries it added and restores what was there before.

## [0.4.0] - 2026-12-01

- **File associations.** `[[file_association]]` sections register your
  program for a file extension: it appears in Open With and becomes the
  default where Windows allows. Uninstall restores the previous default.
  Honest limit: on Windows 10/11, the user's own "always open with"
  choice always wins — that protection is built into Windows and cannot
  be overridden by any program.

## [0.3.0] - 2026-12-01

- **Cancellable installs with cleanup.** Cancel stops the install and
  removes what was already written — no partial install left behind.
- **Safety checks.** The installer refuses to overwrite a folder that
  belongs to a different program (unless you confirm), checks free disk
  space first, and warns about paths that are too long for Windows.
- **Optional compression** (`compression = "deflate"`) to shrink the
  installer, with a fully hand-rolled, dependency-free compressor.
- **Better progress and results.** Shows the current file and percentage;
  the final screen offers Launch, Open install folder, and View log.
- **More configuration.** Custom window title, header line, icon,
  install folder name, default checkbox states, minimum Windows version,
  custom success/failure messages, and shortcuts for extra executables
  (`[[extra_shortcut]]`).
- **Uninstall confirmation** lists exactly what will and won't be removed.

## [0.2.0] - 2026-12-01

- **Pack mode: package any project without rebuilding.** One command
  appends a project's config and files to a prebuilt installer stub:
  `crimsoninstall pack --manifest installer.toml --payload payload/
  --stub stub.exe --out Setup.exe`. The installer checks the appended
  bundle (magic + length + CRC) at startup and falls back to its built-in
  project if it's missing or damaged.
- **Inspect, strip, and extract packed installers.** `inspect` shows what
  a packed file contains and its SHA-256; `strip` returns the original
  stub; `extract` pulls out just the payload files.
- **AI packaging contract** documented in docs/AI_PACKAGING.md, with a
  worked example in examples/second-project/.

## [0.1.1] - 2026-12-01

- **Fixed white boxes behind all text** in the installer window (found
  from a real screenshot): labels now render correctly on the dark
  background.
- **Bigger, clearer text** throughout the window.
- **Owner-drawn buttons and checkboxes** so every control matches the
  dark theme.

## [0.1.0] - 2026-12-01

- Initial release: a reusable single-window Windows installer template.
  One window, three steps (welcome & license, options, progress), dark
  charcoal-and-crimson theme, per-user or all-users installs, Desktop and
  Start Menu shortcuts, optional autostart/tray/minimized, an uninstaller
  registered in Apps & Features, full command-line parity, and a sample
  payload.
