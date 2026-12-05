# Changelog

## [Unreleased]

- **Fix: failed upgrades now restore, not delete.** The post-extraction
  rollback (and cancel) journaled only "what this run wrote" and deleted
  it — on an upgrade that removed files the old install needed. Both now
  restore the previous file contents (including the old install.json and
  Uninstall.exe), so a failed upgrade leaves the old app intact.

- **Components (`[[component]]`):** optional payload subsets with
  checkboxes in the Options view and `--components a,b` on the CLI.
  Component-owned files install only when selected; the selection is
  recorded in `install.json` (`components[]`), drives uninstall/verify,
  and survives the elevated relaunch. Globs (`*`/`**`/`?`), `depends`,
  per-language labels, and validation (unique ids, no double-claimed
  files) included.
- **Task phases (`[[task]]`):** `[[post_install]]` generalized to
  `pre_install` / `post_install` / `pre_uninstall` / `post_uninstall`
  phases. Pre-install tasks abort the install before anything is
  written; pre/post-uninstall tasks run around removal.
- **Opt-in update channel:** `update --manifest <https-url> [--check-only]`
  fetches a JSON manifest (`version`/`url`/`sha256`) over HTTPS (WinHTTP,
  http refused), compares versions (downgrades refused), downloads to
  %TEMP% and verifies SHA-256 before anything is used. Never runs during
  a normal install; never executes the download automatically.

## [0.11.0] - 2026-12-05

- **Transactional installs:** any failure after extraction (install.json,
  registry writes, shortcuts, Run entry) now rolls back everything this run
  created — files, install.json, registry values (restored to their previous
  state), associations, shortcuts and the Run entry.
- **Delta upgrades:** reinstalling over our own install skips payload files
  whose content is unchanged (byte/CRC-32 compared), so upgrades rewrite
  only what actually changed.
- **Mid-file cancel:** extraction writes in 1 MiB chunks and checks the
  cancel flag between chunks, so a large file can be interrupted mid-write
  (the partial file is removed with the rest of the run's files).
- **`--keep-data`:** uninstall/clean flag to leave the program's data
  folders untouched.
- **ARM64 compile gate:** CI now type-checks the crate for
  `aarch64-pc-windows-gnullvm` on every run (ARM64 Windows binary asset
  pending a runner toolchain).
- **Stronger DEFLATE:** the encoder now uses lazy matching with hash chains
  (depth 128, 32 KB window) instead of greedy chain-1 — beats zlib level 6
  on the cross-check vectors; still dependency-free.
- **GUI:** the Done-view detail line (e.g. "Installed to …") ends with an
  ellipsis instead of clipping when the path is too long.

## [0.10.1] - 2026-12-05

- Release assets now include a Linux build of the command-line tool
  (`CrimsonInstall-v<ver>-x64-linux.tar.gz`; pack/inspect/strip/extract/hash
  work on Linux, the GUI is Windows-only), with its SHA-256 appended to
  `SHA256SUMS.txt`.
- README Status section refreshed (was stale at v0.6.0).
- `cargo clippy --all-targets -- -D warnings` is now clean on non-Windows
  hosts; the Windows gate is unchanged.

## [0.10.0] - 2026-12-05

- **`close_running`**: copies of the program running from the install
  folder are closed before installing over it or uninstalling it (the
  window asks first; WM_CLOSE, then ended after 5 seconds).
- **`data_dirs`**: the program's own data folders. `--clean` removes
  them, and the interactive uninstall asks (showing their size).
- **`uninstall_remove`**: files the program created outside its folder
  (e.g. its own Send To shortcut), removed on every uninstall.
- Uninstall prompts are translated, in the language recorded in
  `install.json` (new `language` field).
- Apps & Features entries get a `QuietUninstallString` for package
  managers such as winget.

- Updated the installer accent to red `#ff8172`, with charcoal primary
  button captions and checkbox marks for readable contrast.

## [0.9.0] - 2026-12-04

- **Installer languages.** The window's own text is built in for 10
  languages (en, es, fr, de, it, pt-BR, ru, ja, ko, zh-Hans). A manifest
  lists the ones to offer with `languages = "..."`; with two or more,
  the welcome view gets a language button, and the window starts in the
  Windows display language when it is offered. `tagline`,
  `success_message`, `failure_message` and `window_title` take
  `key.<lang>` overrides. New CLI flag `--lang <code>`.
- **`[[post_install]]` steps.** Run a payload program after a
  successful install, with `{lang}` / `{install_dir}` in its arguments.
  A step with a `label` is an optional checkbox; `detect_paths` /
  `detect_on_path` skip it (and say so) when what it provides is already
  on the machine. A failed step is logged and reported without undoing
  the install. New CLI flag `--optional all|none|<i,j>`; silent installs
  run optional steps only when named. Still no network code in
  CrimsonInstall itself.
- Progress, result and warning texts in the window are now translated
  too; `--json` install results include `language` and
  `post_install_failures`.

## [0.8.1] - 2026-12-02

- **`paf-tree` trees are now installer-complete, and `--invoke-installer`
  can no longer hang forever.** Analysis of the official PortableApps.com
  Installer 3.9.22 (its builder source ships inside its own package)
  showed why a `paf-tree` tree could stall a CI packaging step for ~30
  minutes: run from the command line the installer builds unattended
  only when the tree is complete — every missing piece is an interactive
  prompt or a logged error, and a logged error parks the wizard on its
  finish page instead of exiting. The old tree missed up to three of
  its checks. Fixes:
  - The root launcher slot is filled: `<AppID>.exe` at the tree root is
    a copy of the `[Control] Start` executable (the installer requires
    an `.exe` there). A differing file already in that slot (a real
    launcher) is left alone on `--force` re-runs.
  - `appicon_16.png` and `appicon_32.png` are always emitted: PNG
    frames pass through as before, and the required sizes are derived
    from the best available frame (PNG or BMP/DIB at 8/24/32bpp,
    decoded and scaled with the crate's own PNG codec) when the icon
    has no PNG frame at that size. An icon whose frames cannot supply
    them fails with the reason instead of emitting a rejected tree.
  - `icon_file` is now required for `paf-tree` (the installer will not
    build without `appicon.ico`).
  - The license text is written to `App/AppInfo/EULA.txt` — the slot
    the installer actually reads — instead of the inert `License.txt`.
    A manifest that explicitly names an unreadable `license_file` is
    now a hard error rather than a silent skip.
  - `[paf] start` must point into the payload (`App\<BaseAppName>\...`)
    at a file the payload actually contains; anything else fails fast
    with the reason.
  - `--invoke-installer` runs under `--installer-timeout-secs`
    (default 600; 0 = wait forever): on timeout the installer is
    killed and the error names the installer's checklist. An installer
    that exits successfully but produces no new `.paf.exe` is now an
    io error too, not a quiet success.

## [0.8.0] - 2026-12-02

- **Repair mode (`--repair`):** re-extracts the payload over an
  existing install of ours without the uninstall round-trip — for
  restoring a damaged or tampered install folder. Repair skips the
  v0.7.0 downgrade guard (the payload is restored as-is, version
  history is irrelevant) but keeps every other guard: a foreign
  target is still refused, registry/shortcut/association handling
  and the uninstall key are re-asserted as in a normal install, and
  a fresh target behaves exactly like `--install`.

- **Dynamic-Huffman DEFLATE encoder:** the encoder now builds a
  dynamic Huffman block from the payload's actual symbol frequencies
  (length-limited tree construction, canonical codes, RFC 1951
  16/17/18 run-length coding of code lengths), serializes both a
  fixed-Huffman and a dynamic-Huffman block, and keeps the smaller
  one. Skewed payloads that the fixed table handled poorly now
  compress as well as mid-level zlib; matching stays greedy chain-1
  LZ77 with a 32 KB window and the archive format is unchanged.
  Rust-encoded output is cross-checked against Python zlib in the
  tests and was verified against `zlib.decompress` on skewed text,
  long zero runs, all 256 byte values, Fibonacci-frequency data
  (exercising the 15-bit length limit), 100 KB of random data, and
  empty/tiny inputs during development.

- **Release-script polish:** `scripts/build-release.ps1` derives the
  release version from `Cargo.toml` instead of a hardcoded string
  (one source of truth; a version bump no longer needs a script
  edit), and computes `SHA256SUMS.txt` with the installer's own
  `hash` subcommand (falling back to `Get-FileHash` when the exe
  cannot run in the staging environment).

- **CI runs the full documented gate.** `ci.yml` previously ran only
  the host side, so a commit could pass CI and still break the
  release target. CI now also runs clippy and the release build for
  `x86_64-pc-windows-gnu` — the exact gate in `AGENTS.md` — and the
  workflow runs with `contents: read` permissions only.
- **Inflate output cap.** `inflate` decoded into an unbounded buffer,
  so a crafted compressed entry could force a huge allocation. The
  decoder now fails as soon as output passes a limit: archive entries
  are capped at their declared original length, and the general entry
  point has a hard 1 GiB ceiling.
- **Workflow actions are SHA-pinned.** `actions/checkout` (v4.4.0)
  and `softprops/action-gh-release` (v2.6.2) are pinned by commit
  SHA instead of a moving tag in both workflows.
- **Docs:** `docs/AI_PACKAGING.md` now states plainly that a packed
  bundle's CRC-32 is not an integrity guarantee — distribute over a
  trusted channel or verify `SHA256SUMS.txt` out-of-band. This
  changelog's v0.7.0 section was also retitled (it had been left
  under Unreleased).
- **`scripts/field-verify.ps1` runs the built-in `--verify` as its
  post-condition core** (pass `-Installer <Setup-exe>`): files + CRC
  against the embedded payload, uninstall registry key, Run entry and
  associations come from the installer itself; the script keeps the
  checks `--verify` cannot do (shortcut target resolution, uninstall
  shortcut, extra shortcuts, context verbs) and the `-Uninstall`
  residue scan. Without `-Installer` it falls back to the old
  existence-level manual checks.
- **Releases are tag-only from now on.** Pushing a version tag is
  the whole release process: CI builds the assets and creates the
  release, titled `CrimsonInstall v<version>` with this version's
  changelog section as the notes (the workflow fails if the section
  is missing). Nothing is uploaded by hand — at v0.7.1 the workflow
  rebuilt and replaced the hand-uploaded assets after the fact,
  which changed the shipped packager's hash and broke a downstream
  pin that had been verified against the hand-built file.

## [0.7.1] - 2026-12-02

Three field bugs fixed (all found by running the ChatJimmy Tray
v0.2.2 installer, which v0.6.0 packed), plus welcome-screen changes
SEAN directed. The fixes are ported onto the v0.7.0 work above.

- **Checkboxes and scope radios now work.** They were created with
  owner-draw and auto-check styles together, and the two style values
  overlap: the result was a plain push button, which keeps no checked
  state. The installer never showed a check mark, and — worse — it
  read every option as off at install time, so choices like Desktop
  shortcut and the install scope were silently ignored. The
  "Associate file types" switch added in the v0.7.0 work had the
  same bug. The checked state now lives in the program, clicks
  update it, and the marks are drawn bold: a solid crimson dot in
  the chosen radio, a white check on crimson in a checked box.
- **Packed installers show the project icon again.** Stamping rebuilt
  the PE resource directory in the wrong order (icon type ended up
  last instead of first). Windows searches that directory in order
  and missed the icon, so packed installers showed the generic
  Windows icon in the title bar and taskbar even though the icon
  bytes were correct. Directories are now written in the required
  order — named entries first, then ID entries ascending — with a
  test that reads the raw bytes back and checks every directory. The
  window also sets its big and small icons explicitly.
- **Welcome screen layout.** The tagline no longer shares one line
  with the version, where long taglines were cut off at the window
  edge. The tagline now sits under the program name in smaller text
  and can wrap to two lines; the version is on its own line under
  the tagline.
- **"View License Agreement" link removed; "Read here" renamed.**
  The welcome screen's license link is gone, and the button that
  opens the license inside the window is now called **Read License**
  (and is wider, so the words fit).
- **Darker crimson.** The accent colour is now `#AC1E36` (was
  `#DC2645`, which read as pink).

## [0.7.0] - 2026-12-02

No separate v0.7.0 release was cut: this feature set first shipped
in the v0.7.1 release above.

- **Built-in verify (`--verify`, new `src/verify.rs`):** the
  `scripts/field-verify.ps1` post-condition checklist is now a
  host-testable operation in the binary. `--verify [--dir <path>]`
  re-checks an installed program against its `install.json` (with
  `--json` for machines): install folder, record identity, every
  payload file present with matching CRC against the embedded
  payload, `Uninstall.exe`, the uninstall registry key and its
  values, the autostart Run entry, each recorded association (ext
  default, OpenWithProgids, ProgId open command), and the recorded
  shortcuts. Checks that cannot run on the current platform are
  reported as skipped, never as failures. Exit 0 only when nothing
  failed.

- **Version awareness:** `install.json` records `installer_version`
  (the CrimsonInstall build that performed the install) alongside the
  project version. Reinstalling over an existing install of ours is
  now version-aware: upgrades and same-version reinstalls are
  described in the log and CLI output (`Upgraded <prog> from X to
  Y`), while a **downgrade is refused** without `--force` (`downgrade
  refused: version X is installed and this installer is Y`).
  Comparison is numeric-aware (`1.9` < `1.10`, `2.0` == `2.0.0`).

- **Association opt-out:** the Options view's static "Will associate:"
  line is now a real **"Associate file types"** checkbox (same slot,
  no layout shift; shown only when the project declares
  associations), and the CLI gains `--associate` / `--no-associate`.
  The manifest key `default_associate` seeds the initial state. With
  the opt-out, no association or verb registry writes are planned,
  performed, or recorded — and an association config slip cannot
  block the install.

- **Small wins:**
  - `hash <file>... [--json]` — SHA-256 sums for arbitrary files in
    SHA256SUMS format (`<hex>  <path>`).
  - `--log-to-install-dir` — after a successful install, the session
    log is also written into the install folder as `install.log`
    (uninstall sweeps the whole folder, so nothing lingers).
  - Long-path pre-check: when the resolved install dir would push the
    deepest payload file past the classic 260-char MAX_PATH limit, a
    warning is printed and logged before extraction begins.

- **PAF additions (`paf-tree`):** PNG frames of the project icon are
  extracted from the `.ico` as `App/AppInfo/appicon_<N>.png` (the PA.c
  Platform renders PNG frames directly; BMP/DIB frames stay in the
  .ico). Two new `[paf]` keys, `close_exe` and `close_name`, generate
  an optional `App/AppInfo/installer.ini` with a `[CheckRunning]`
  section (`CloseEXE=` + optional `CloseName=`) telling the official
  installer which running executable to close; it is omitted when
  `close_exe` is unset or names the same executable as `Start`.

- **`paf-tree --invoke-installer <PortableApps.comInstaller.exe>`:**
  after generating the PAF tree, the official PortableApps.com
  Installer is run on it right away (it receives the tree directory as
  its only argument) and the command reports the `*.paf.exe` files it
  produced next to the tree — only ones new since the invocation, since
  the installer owns its output naming. A failing installer is an io
  error (exit 4); the generated tree stays valid on disk. The worked
  example (`examples/second-project/`) now carries a `[paf]` section
  (category, description, homepage, the four `[License]` flags) and its
  header comment shows the `paf-tree` command.

- **PortableApps.com Format tree mode (`paf-tree`, new `src/paf.rs`):**
  a new subcommand turns `installer.toml` + a payload folder into a
  PortableApps.com Format directory tree (`App\AppInfo\appinfo.ini`,
  `App\<BaseAppName>\` payload, empty `Data\`, root `help.html`, plus
  `appicon.ico` and `License.txt` when the project provides them),
  ready for the official PortableApps.com Installer — which is itself
  scriptable (`PortableApps.comInstaller.exe <dir>` builds
  `<dir>_<PackageVersion>.paf.exe`). No new dependencies: the `.paf.exe`
  is deliberately not reproduced here, since it is an NSIS installer
  owned by the PA.c toolchain. The `[paf]` manifest section carries the
  PA.c-specific fields (name, appid, base_app_name, category,
  description, homepage, language, the four `[License]` flags,
  package_version, start) with per-project defaults derived from the
  existing config; unknown `[paf]` keys are errors. CLI overrides mirror
  `pack` (`--name --version --exe --appid --category --description
  --homepage --language --package-version`); `--force` writes into an
  existing directory while leaving foreign files alone, without it an
  existing output directory is a verification failure. Tree generation
  verifies itself (appinfo.ini read-back, payload file count). Apps
  that keep settings next to their exe work as-is; apps that write into
  `%APPDATA%` still need the official PortableApps.com Launcher, which
  is documented rather than imitated.

- **Edge-case tests (`tests/edge_tests.rs`):** archive round-trips and
  on-disk extraction for paths beyond the 260-char MAX_PATH, a
  ~2,000-byte path, and a 255-byte single component; Unicode filenames
  (Japanese, Chinese, Korean, composed and combining accents, emoji,
  Arabic/Hebrew, Greek, Cyrillic, mixed scripts) round-tripping
  byte-exact and extracting to disk; Unicode program names surviving
  `install.json` verbatim; 10,000-file archives in v1 and v2
  (store + deflate), 2,000 files extracted to disk, an empty archive,
  and the per-entry store fallback for incompressible data. The
  shipped sample payload is unchanged and stays small.
- **DEFLATE encoder limitation documented plainly:** fixed-Huffman
  only, one block, greedy chain-1 LZ77, 32 KB window — ratio trails
  zlib/7-Zip. Documented in `src/deflate.rs`, the README's Design
  decisions, and QUALITY.md's known limitations, together with the
  weighed-and-deferred options (a `miniz_oxide`/`flate2` dependency,
  or a larger hand-rolled dynamic-Huffman encoder) and the reasoning.
- **README:** new "How this compares to Inno Setup / NSIS / WiX for
  small tools" section — where each established installer wins, the
  narrow list where CrimsonInstall wins, and where it plainly loses.
  The README was then rewritten in plain English at SEAN's direction:
  shorter sentences, no bloat, no unnecessary commentary; the facts
  and the honesty stayed.

## [0.6.0] - 2026-12-01

Roadmap completion: pack-mode PE resource stamping, a root `LICENSE`,
and a slim `Uninstall.exe` for packed installs. This closes the last
known limitations carried since v0.2.0.

- **PE resource stamping in pack mode (new `src/peres.rs`):** `pack`
  now stamps the project's identity into the stub *before* appending
  the bundle, with a pure-Rust PE resource editor (no new crates).
  `RT_VERSION` is always replaced with the same `VS_VERSIONINFO`
  `build.rs` generates for template mode (FileDescription
  "<Program> Setup", ProductName, File/ProductVersion from the
  project version, CompanyName = publisher, OriginalFilename = the
  packed output's file name). When the manifest sets `icon_file`, the
  project's `.ico` (resolved relative to the manifest) replaces the
  stub's `RT_GROUP_ICON` + `RT_ICON` entries at every size the `.ico`
  provides (image bytes copied as stored — PNG or BMP/DIB, never
  decoded). All other resources, notably `RT_MANIFEST`, are preserved
  byte-for-byte; section growth shifts following sections correctly;
  the PE checksum is zeroed. `icon_file` is no longer template-only.
- **`inspect` reports the stamped identity:** the VERSIONINFO strings
  read back from the PE, plus the icon's size list and whether it is a
  custom (stamped) icon — compared against the running binary's own
  stub icon (text + `--json`: `version_info`, `icon.custom`,
  `icon.sizes`). Pack's `--json` gains `stamped` +
  `stamped_stub_size`.
- **`strip` semantics, honestly restated:** strip removes the bundle
  and returns the **stamped** stub (that is the stub the packed file
  was built from). Stamping is idempotent — strip → pack reproduces
  the packed file byte-for-byte. The new **`pack --no-stamp`** flag
  packs the pristine stub, and on that path pack → strip remains an
  exact byte identity with the original stub.
- **Slim `Uninstall.exe` for packed installs:** a packed installer now
  copies only its stub prefix (the stamped stub — everything before
  the bundle) as `Uninstall.exe`; uninstall reads `install.json` + the
  registry and never the bundle. Template-mode installs copy the whole
  file as before, and any failure falls back to a full copy — an
  install never fails over this.
- **Root `LICENSE`:** the repo gains a root `LICENSE` file with the
  identical MIT text as `license.txt`, so GitHub detects the license.
  Both files stay: `license.txt` is what the template embeds/ships.

## [0.5.0] - 2026-12-01

Right-click context-menu verbs for file associations.

- **`[[context_verb]]` sections in `installer.toml`** (repeated,
  mirroring `[[file_association]]`; resolved after all associations,
  so section order in the file does not matter): `extension`
  (required; must name a declared `[[file_association]]`), `name`
  (required verb id, `[A-Za-z0-9_-]`; **`open` is reserved** — it is
  the association's own verb), `label` (menu text, stored verbatim —
  `&` is the accelerator marker; default "Open with <Program>"),
  `target` (default the association's target; must name a payload
  file — checked at pack time and at install-plan time), `icon`
  (default `"<target>,0"`), `command_args` (default `"%1%"`),
  `default` (bool; at most one per ProgId). Verb ids are unique per
  ProgId, case-insensitively; violations are clear config errors in
  the library parser, in `build.rs` (template mode) and at pack time.
- **Registration:** scope-aware, same root as the association —
  `ProgId\shell\<name>` default value = label, `Icon` value,
  `shell\<name>\command` = `"<abs target>" + command_args`. A
  `default = true` verb also sets the ProgId `shell` key's default
  value, so double-click runs it instead of `open`. Everything flows
  through the install plan as data (plan JSON associations gain a
  `verbs` list) and the session log; `SHChangeNotify` fires as for
  associations.
- **install.json + uninstall:** each association record gains
  `verbs[]` (`name`, `created`, `was_default`) and
  `previous_shell_default`. Uninstall removes verbs first: a verb
  tree is removed while its current command still matches what we
  wrote; a verb a third party changed is left alone and logged. When
  the removed verb was the default, the previous shell default is
  restored (or our value deleted when there was none) — only while
  the current shell default is still our verb's name. Upgrades carry
  the original `previous_shell_default` forward, never our own verb.
  The v0.4.0 association removal (ProgId tree, previous handler)
  runs afterwards, unchanged. The uninstall confirmation (GUI +
  `--uninstall --dry-run` text/JSON) lists verbs to remove and the
  default-verb restore.
- **GUI:** the Configuration view gains a static "Right-click:
  <Label> (.ext)" line when verbs are declared (no new checkboxes);
  the Back/Install buttons shift down to make room.
- **Internals:** the in-memory `RegistryStore` model now reports a
  key as existing when it only has subkeys/values below it, matching
  the real registry (verb keys are usually parents of their
  `command` subkey). Field run-sheet Run 5 gains verb checks;
  `field-verify.ps1` gains optional verb checks driven by
  `install.json`.

## [0.4.0] - 2026-12-01

File associations — this closes the v0.3.0 "planned, not built" item
(PARITY row 9b).

- **`[[file_association]]` sections in `installer.toml`** (repeated,
  mirroring `[[extra_shortcut]]`): `extension` (required; normalized
  to lowercase with leading dot, validated), `prog_id` (default
  `<Program>.<CapitalizedExt>`, sanitized to `[A-Za-z0-9._-]`),
  `description` (default "<Program> File"), `target` (default the
  program's `exe_name`; must name a payload file — checked at pack
  time and at install-plan time), `icon` (default `"<target>,0"`),
  `command_args` (default `"%1"`).
- **Registration:** scope-aware `Software\Classes` writes (HKCU for
  per-user installs, HKLM for system) — extension default → ProgId,
  `OpenWithProgids` listing, ProgId description / DefaultIcon /
  `shell\open\command`; `SHChangeNotify(SHCNE_ASSOCCHANGED)` after
  registration and removal. Everything flows through the install plan
  as data (plan JSON gains an `associations` list) and the session log.
  **Honest limit:** on Windows 10/11 the default handler is governed
  by the hash-protected `UserChoice` key, which cannot be set
  programmatically — the registration lists the program in Open With
  everywhere and makes it the default where Windows honours legacy
  defaults; an existing `UserChoice` wins. No UserChoice hash hacks.
- **install.json + uninstall:** each association records
  `previous_default` and `created_progid`. Uninstall removes the
  OpenWithProgids value, removes the ProgId tree only when we created
  it or its content still matches what we wrote, and restores the
  previous default only while the current value is still ours —
  anything another program claimed since install is left alone and
  logged. Upgrades carry the ORIGINAL pre-first-install
  `previous_default` forward. The uninstall confirmation (GUI +
  `--uninstall --dry-run`) lists associations to remove/restore.
- **GUI:** the Configuration view shows a static "Will associate:
  .ext" line when the project declares associations (no new
  checkboxes — associations are config-declared, always applied).
- **Internals:** registry access now flows through a `RegistryStore`
  trait (real registry on Windows, in-memory model in host tests), so
  association capture/removal is fully host-tested; the field
  run-sheet gains an association run and `field-verify.ps1` optional
  association checks.

## [0.3.0] - 2026-12-01

SEAN's suggestion batch, by his headings:

- **Reliability & verification:** field-verification run-sheet prepared
  (`docs/FIELD_VERIFICATION.md` + `scripts/field-verify.ps1` — runtime
  stays Unverified until run); install operations now expose the full
  plan as data (files, shortcut specs, registry writes, Run entry) with
  post-condition, dry-run and uninstall-plan tests; extraction is
  cancellable (AtomicBool between files, GUI Cancel button, rollback of
  the current run's files, no partial state).
- **Usability & polish:** `built_by` / `window_title` config; `icon_file`
  (template mode); progress detail (current file, N of M, bytes,
  percentage) in GUI + `--verbose`; Done view gains Open install folder
  + View log, failure view gains Copy log path; license Read here view
  inside the window; richer `installer.toml` (`install_dir_name`,
  `default_*` states, `min_windows_build`, `success_message` /
  `failure_message`); `[[extra_shortcut]]` multiple executables;
  optional `compression = "deflate"` (hand-rolled DEFLATE, archive v2,
  v1 compatible, bundle format v2). File associations / extra
  registered files: documented as planned, not built.
- **Robustness:** collision handling (foreign target → GUI
  Overwrite/Abort, CLI `--force`; own previous install upgrades in
  place); disk-space check (payload × 1.1 via GetDiskFreeSpaceExW);
  uninstall confirmation lists will/won't-remove (GUI + `--dry-run`);
  global `--log <path>`.
- **Build & distribution:** PE VERSIONINFO generated from the project
  config; `build-release.ps1` also stages a program-named demo copy;
  portable `extract` mode (payload only); README gains "Unsigned by
  design", a "How I use this for my own projects" walkthrough, and
  "Gotchas".

## [0.2.0] - 2026-12-01

- Packager mode: one command packages any project from a prebuilt stub —
  no Rust recompile per project. `crimsoninstall pack --manifest
  <installer.toml> --payload <dir> --stub <exe> --out
  <Name>-v<Version>-x64-Setup.exe [--json]` appends a bundle (payload
  archive + `.crimson/config.toml` + `.crimson/license.txt`, closed by a
  32-byte footer with magic, length and a hand-rolled CRC-32) to a copy
  of the stub, then verifies its own output before reporting success.
  Flag overrides: `--name --version --exe --tagline --license --scope
  --autostart --no-autostart --tray --minimized`. Exit codes
  0/2/3/4 (ok/usage/verify/io); `--json` reports size + hand-rolled
  SHA-256.
- The installer reads an appended bundle at startup (magic + length +
  CRC all validated) and uses its config/payload/license; any mismatch
  falls back to the build-time embedded project — template mode is
  unchanged. Install extraction skips the virtual `.crimson/` entries.
- `crimsoninstall inspect <Setup.exe> [--json]` reports bundle presence,
  config, payload listing, CRC state and file SHA-256;
  `crimsoninstall strip` removes a bundle and restores the stub
  byte-for-byte (pack → strip identity is tested).
- `docs/AI_PACKAGING.md`: the AI operator contract (stub, manifest
  schema, the one command, mandatory inspect verification, known
  limitations). Worked example at `examples/second-project/`.
- Verified on the build host: hash vectors (SHA-256/CRC-32), pack /
  inspect / strip round-trips on a fake stub, corrupt-CRC rejection,
  and installs of two different projects performed from packed bundle
  bytes through the existing operations. A packed exe's Windows GUI /
  install runtime is Unverified.

## [0.1.1] - 2026-12-01

- Fixed the white boxes behind every text label in the installer window
  (SEAN's field screenshot of v0.1.0): the `WM_CTLCOLORSTATIC` /
  `WM_CTLCOLORBTN` handlers passed the control HWND (`lparam`) to
  `SetBkMode` / `SetTextColor` instead of the HDC (`wparam`), so the
  transparent-background and white-text calls silently failed and labels
  painted over the default opaque white background. All labels now render
  white text directly on the charcoal background; the license link is a
  light crimson-pink, still with no background box.
- Checkbox and radio captions are owner-drawn (themed comctl32 v6
  button-family controls ignore `WM_CTLCOLOR*` for their captions):
  white caption on charcoal, charcoal glyph box/circle with a crimson
  mark when checked. Back / Browse / Launch are owner-drawn the same
  way; the path edit field is white text on charcoal.
- All text is larger (~+35%): program name 32pt bold, header 14pt,
  version/tagline 14pt, license link 13pt underlined, body and captions
  12pt, primary buttons 15pt bold — all DPI-scaled point sizes, with
  control rects adjusted to fit the 540×430 window.
- Windows runtime of the fix is Unverified until SEAN runs v0.1.1.

## [0.1.0] - 2026-12-01

- Initial release of the reusable CrimsonInstall template.
- Three-view single window (Welcome & License, Installation &
  Configuration, Progress/Completion), charcoal + crimson, minimal chrome
  with DWM dark title bar, Per-Monitor DPI v2.
- `installer.toml` as the single per-project configuration file; `build.rs`
  hand-parses it (no toml crate), embeds the license, and packs `payload/`
  into a length-prefixed archive (no zip crate).
- Per-user / system-wide scopes, custom path + Browse, Desktop / Start Menu
  shortcuts via hand-rolled IShellLinkW COM vtables, conditional
  autostart / tray / minimized options, HKCU Run autostart, `install.json`
  choice recording, Apps & Features registration, self-copy uninstaller.
- Conditional UAC elevation by elevated relaunch with lossless serialized
  install arguments (round-trip tested).
- Full CLI parity, background-thread progress, session log, sample
  SampleApp payload (`SampleApp.bat` + text files).
- Windows runtime Unverified (no real-PC install pass yet).

