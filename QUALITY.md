# QUALITY.md — CrimsonInstall v0.17.0

Honest self-assessment. Claims are labelled Verified / Partially Verified /
Unverified; nothing here inflates past the evidence.

| Area | State | Evidence |
|---|---|---|
| Config parsing (hand-written TOML subset) | Verified | Host tests incl. rejection of malformed input, all v0.3.0 keys, `[[extra_shortcut]]` sections, and serialize→parse round-trips (template + bundle serializers) |
| Payload archive pack/unpack (v1 + v2) | Verified | Round-trip tests incl. subfolders, empty files, truncation and `..` traversal rejection; v2 per-entry store/deflate flags; a v1 fixture built by the old writer still unpacks; edge tests (`tests/edge_tests.rs`) cover paths past MAX_PATH and ~2,000 bytes, a 255-byte single component, Unicode filenames (CJK, composed + combining accents, emoji, RTL scripts) round-tripping byte-exact and extracting to disk, 10,000-file archives, an empty archive, and the store fallback for incompressible data. Format/host logic field-verified too: deep custom install dirs exercise the long-path warning on a real PC |
| DEFLATE (hand-rolled inflate + fixed/dynamic-Huffman LZ77 encoder) | Verified | Three Python-zlib fixtures (dynamic Huffman, level-9 binary, stored blocks) embedded with provenance inflate correctly; Rust-encoded output decompresses under Python zlib (checked in the release gate and verified in the sandbox on skewed text, long zero runs, all 256 byte values, Fibonacci-frequency data, 100 KB random, and empty/tiny inputs) and round-trips in tests; the encoder's dynamic block is asserted via the BTYPE bits, and the 15-bit tree length limit is exercised by Fibonacci-frequency fixtures |
| Older-installer guard (`legacy_uninstall_keys`) | Partially Verified | Host tests over a memory registry (HKCU, HKLM, WOW6432Node; owned copy still updates); not run against a real older install by this repository |
| Scope path resolution | Verified | Host tests for user/system/custom paths |
| CLI parse + elevated-relaunch arg round-trip | Verified | Lossless round-trip test incl. quoted path with a space |
| Reconfigurability (different config → different project) | Verified | Test installs two different projects with the same operations, checks files + `install.json`, uninstalls one |
| Embedded sample payload/config coherence | Verified | Test checks the built-in payload contains `exe_name` and the license is embedded |
| Packager hashes (SHA-256, CRC-32) | Verified | Known-answer vectors incl. the FIPS "abc" SHA-256 and the CRC-32 check value |
| Pack / inspect / strip / extract | Verified | Host tests: round-trip on a fake stub, refusal to pack a bundled stub, pack → strip byte-identity via the CLI on the `--no-stamp` path, usage errors exit 2; extract writes payload only (no `install.json`, no `.crimson/`); plus live proof packs on this machine (`dist/proof/`) with `inspect --json` output saved |
| PE resource stamping (pack mode) | Verified (host) | Synthetic-PE fixtures + the real stub: RT_VERSION replaced with the project's six VERSIONINFO strings (mirroring `build.rs`), RT_ICON/RT_GROUP_ICON replaced from a fixture `.ico` with per-size byte equality, RT_MANIFEST preserved byte-for-byte, section-growth shift of `.reloc` verified, stamping idempotent, strip → pack byte identity on the stamped path, `inspect` reads the stamped identity back (version strings, icon sizes, custom flag) |
| Slim Uninstall.exe (packed installs) | Verified (host) | Install-from-packed-bytes test: the copied `Uninstall.exe` is byte-identical to the stamped stub prefix and smaller than the packed exe; uninstall from it completes on the host model; non-packed bytes fall back to a full copy |
| Bundle fallback | Verified | Corrupt-CRC bundle is rejected by the resolver (host test); startup then uses the embedded project. Bundle format v2 accepted; v1 bundles still resolve |
| Installs from packed bundles | Verified (host) | Tests pack projects and install from the packed bytes through the existing operations; `.crimson/` metadata entries are never extracted; `install.json` (incl. `files[]` and `extra_shortcuts[]`) matches each project |
| Install plan as data | Verified | Tests assert the plan's files, shortcut specs, registry writes and Run entry without Windows; `--dry-run` returns the plan and creates nothing |
| Cancellation | Verified (host) | Test flips the cancel flag after the second of six files via the after-file hook: install fails as cancelled, this run's files are removed, no `install.json` |
| Collision + disk space | Verified (host) | `classify_target` Fresh/Ours/Foreign tests; foreign target refuses without force and proceeds with it; `space_ok`/`required_space` tested with injected free-space values, and a zero-free-space install is refused |
| Downgrade prompt (window) | Verified (host) | One pure check, `downgrade_installed_version`, feeds both the install guard and the window prompt; tests pin the decision (newer installed version prompts, equal and older do not, repair does not, a missing record or a record without a version does not). The window flow itself is Windows-only and Unverified on a real PC |
| Progress reporting | Verified (host) | Callback test asserts per-file "N of M" descriptions and a final 100% |
| Uninstall plan | Verified (host) | Plan rebuilt from `install.json` lists files, shortcut names and the Run entry; will/won't-remove text renders; uninstall removes the payload files |
| File associations (config, plan, capture/removal logic) | Verified (host) | Parser tests (defaults, normalization, duplicate/invalid rejection, serializer round-trip); plan tests assert the five `Software\Classes` writes per association under HKCU and HKLM with resolved icon/command; install/uninstall post-conditions run against an in-memory `RegistryStore` model: previous default captured in `install.json` and restored, ProgId tree removed when created-by-us, changed pre-existing ProgId kept, third-party-claimed default left alone, upgrade carries the original previous default; pack rejects an association target missing from the payload (library + CLI), and a packed project installs its associations identically |
| Context verbs (config, plan, capture/removal logic) | Verified (host) | Parser tests (defaults incl. target inheriting the association's target, order-independent resolution, unknown-extension / reserved-`open` / duplicate / two-defaults rejection, serializer round-trip); plan tests assert the `shell\<verb>` label/Icon/command writes under HKCU and HKLM and the shell-default write for a default verb; install/uninstall post-conditions run against the in-memory `RegistryStore` model: verb keys registered, previous shell default captured in `install.json` and restored, pre-existing and third-party-changed verbs left alone, upgrade carries the original previous shell default; pack rejects a verb target missing from the payload, and a packed project installs its verbs identically |
| File associations + context verbs on a real PC (registration, Open With listing, right-click menu, Explorer refresh, restore) | Verified | SEAN's field verification run on a real Windows PC (per the run-sheet's Run 5): registration, Open With listing, right-click menus, and restore-on-uninstall all behaved as designed. The documented platform limit stands: Windows 10/11's hash-protected `UserChoice` governs the default handler and cannot be set programmatically — registration + Open With listing is what the installer controls |
| Packed exe on Windows | Verified | Packed installers were run on a real Windows PC in SEAN's field verification: GUI, install, and uninstall from a packed exe behaved as designed |
| Gate (fmt, clippy host + windows-gnu + arm64-msvc, host tests, windows-gnu release build) | Verified | Run locally + CI for v0.13.0, all green (169 host tests); CI also cross-checks the Rust DEFLATE encoder against Python zlib (`scripts/crosscheck-deflate.py`) |
| Release binary | Partially Verified | windows-gnu release build; PE imports are Windows system DLLs only (incl. the OS `msvcrt.dll`); `.rsrc` present with icon + manifest + VERSIONINFO whose strings match `installer.toml` (checked in the gate) |
| GUI rendering on a real PC | Verified | v0.1.0 FIELD-EVIDENCED by SEAN's screenshot 2026-12-01 (the white-label-box defect was fixed in v0.1.1). SEAN's field verification run confirmed the fix and exercised every later GUI addition on a real PC: license view, warning view, Cancel + rollback, result buttons, and the v0.7.0 "Associate file types" checkbox |
| Actual install / shortcuts / Run key / Apps & Features on a real PC | Verified | SEAN's field verification run executed the run-sheet (`docs/FIELD_VERIFICATION.md` + `scripts/field-verify.ps1`): COM shortcut creation, the Run key, and the Apps & Features entry all checked out on his PC |
| UAC elevation flow | Verified | Live prompt/accept observed in SEAN's field verification: system-scope install from a non-elevated process relaunches elevated and completes |
| Uninstall on a real PC (incl. self-delete scheduling) | Verified | Field-observed in SEAN's verification run: registry/shortcut removal and the reboot-scheduled self-delete behaved as designed |
| `--version` prints the installer version (`crimsoninstall 0.10.1` from Cargo.toml), not the embedded demo project version | Verified | Host run of the built binary |

## v0.16.0 verification

- **Display scaling and fonts: Partially Verified.** Native Windows tests replay
  150%, 200%, and 100% scale changes on a hidden wizard and check text, control
  size, and selected options. Windows tests also check the three font faces,
  changes between languages, and system-font fallback. Run 13 covers the
  remaining physical mixed-DPI test.
- **All-users progress: Verified in a Windows 11 VM on the progress-change
  revision.** Permission acceptance and refusal, Details, the final result,
  and launching the app without elevation were checked. This is not an
  all-users execution test of the final release file.
- **Screen-reader behavior: Partially Verified.** Setup uses the Windows check
  box and radio button roles. A live Narrator walkthrough is Run 12.

## v0.9.0–v0.10.1 delta

- Installer languages (10 built in) and `[[post_install]]` steps: Verified (host) — parser, selection, placeholder, and serializer tests in `tests/v09_tests.rs`; step execution arg expansion and failure reporting tested.
- v0.10.0 `close_running`, `data_dirs`, `uninstall_remove`, quiet uninstall command: Verified (host) — path-expansion/safety tests (`safe_paths`) and Apps & Features entry tests in `tests/v10_tests.rs`; real-PC behaviour not yet re-run since v0.10.0 (see `docs/FIELD_VERIFICATION.md`).
- Linux CLI release asset (`CrimsonInstall-v<ver>-x64-linux.tar.gz`): Verified — release workflow run for v0.10.1 built it on ubuntu-latest and published it with its SHA-256 in `SHA256SUMS.txt`; CLI subcommands exercised on the Linux host in this repo's gate.
- CI DEFLATE cross-check: Verified — new CI step emits Rust-encoded vectors (`CRIMSON_CROSSCHECK_DIR`) and inflates them with Python zlib via `scripts/crosscheck-deflate.py` (7 vectors: text, skewed, all-bytes, 70 KB patterned, zeros, empty, tiny).

## Wine 11.23 verification run (2026-12-02, v0.8.0)

With no Windows machine available, the **released** `CrimsonInstall-v0.8.0-x64-Setup.exe`
(SHA-256 `1dfdcda8…449cbc5`, matching the release's SHA256SUMS.txt) was exercised end to
end under Wine 11.23 (win64, Kron4ek build) in a real `WINEPREFIX`. This is a full Windows
API surface — real registry (`HKCU`), real COM `IShellLinkW` shortcut creation, real PE
loading — but it is **not bare metal**: GUI rendering was not exercised (no display in the
sandbox), and Wine does not process `MoveFileEx(MOVEFILE_DELAY_UNTIL_REBOOT)` at
`wineboot`, so the post-uninstall self-delete remains a real-PC-only check.

| Check | Result |
|---|---|
| `--version`, `--help`, `--dry-run --json` (3 files planned) | Pass |
| Install (silent, per-user): 3 payload files, `install.json` correct (installer_version 0.8.0), `Uninstall.exe` self-copy (631,296 B) | Pass |
| Registry: HKCU uninstall entry complete (DisplayName, DisplayVersion, UninstallString, DisplayIcon, NoModify/NoRepair, Publisher, InstallLocation); HKCU `Run` entry for autostart | Pass |
| Shortcuts: Start Menu + Desktop `.lnk` created via COM `IShellLinkW` under Wine | Pass |
| `--verify --json`: 11 passed / 0 failed (CRC on all files, registry, Run entry, both shortcuts) | Pass |
| Tamper (overwrite + delete) → `--verify` fails with 2 precise failures | Pass |
| `--repair` restores both files byte-exact; downgrade guard skipped in repair mode; foreign target still refused | Pass |
| Downgrade guard: forged newer `install.json` refused with the exact message; `--force` proceeds | Pass |
| Uninstall: `ok:true`, registry/Run/shortcuts removed, only `Uninstall.exe` left (documented reboot-pending state) | Pass |
| `--clean`: same removal path, all post-conditions met | Pass |
| Embedded portable `--extract --to`: 3 payload files, no registry/uninstaller side effects | Pass |
| `pack`: second project (deflate, associations, verbs, extra shortcut) packed from the released exe as stub; VERSIONINFO stamped (`icon:false` without `icon_file`) | Pass |
| `inspect` packed exe: `bundle:true`, crc_ok, stamped VERSIONINFO strings, icon sizes | Pass |
| `extract` packed exe: payload byte-identical to source (md5-verified) | Pass |
| `strip` → `pack` (same `--out` name): byte-identical reproduction (idempotence confirmed live); different `--out` name differs only in the stamped `OriginalFilename` | Pass |
| `hash` subcommand: output matches host `sha256sum` exactly | Pass |
| Packed SecondApp install: 13/13 `--verify` checks incl. association checks | Pass |
| Associations under HKCU `Software\Classes`: `.sap` default, `OpenWithProgids`, ProgId description + `DefaultIcon` + `shell\open\command`, `shell\print` verb + command | Pass |
| Packed SecondApp tamper/repair, uninstall: ProgId tree, `.sap` key, verb keys and uninstall entry all removed; session log records "removed context verb print (.sap)" / "removed file association .sap" | Pass |
| `paf-tree`: full PAF tree (appinfo.ini with correct fallbacks — Name/AppID/PackageVersion 3.1.0.0/Start, License flags defaulting false, help.html, `App\<Prog>\` payload); `--json` reports `invoked:false` | Pass |
| Session logs written to `%TEMP%\<Prog>-install.log` (names/lengths only) | Pass |
| Full test suite as Windows binaries: `cargo test --target x86_64-pc-windows-gnullvm` (llvm-mingw 23.1.6) executed under Wine — **124 passed, 0 failed** | Pass |
| GUI rendering (no display in sandbox) | Not exercised |
| Post-uninstall reboot self-delete (`MoveFileEx` processing) | Wine-gray-zone: `wineboot` did not process the pending rename; pre-reboot state matches docs. Real-PC check from SEAN's field run still stands |
| `paf-tree --invoke-installer` (official PA.c Installer) | Not exercised: the official installer is not available in the sandbox |

Method notes: wine prefix at a user prefix (`WINEPREFIX`), all paths per-user; the FreeType
warning on Wine's stderr is cosmetic (GUI font loading only). No toolchain config was
committed for the gnullvm test run — it was provided purely via environment variables.

## v0.12.x delta (field-verified 2026-12-05, runs 7–10 of docs/FIELD_VERIFICATION.md passed)

- Components (`[[component]]`, GUI checkboxes + `--components`, `install.json` `components[]`): Verified — parser/glob/validation/selection/plan tests plus field Run 8 (GUI checkboxes, CLI selection, upgrade semantics, `--verify`).
- Task phases (`[[task]]` pre/post install/uninstall): Verified — parse/round-trip tests plus field Run 9 (pre_install abort, uninstall tasks in the log).
- Sandboxed task verbs (`mkdir`/`copy`/`delete`/`registry_set`/`registry_delete`/`shortcut`): Verified (host) — execution tests incl. `..` escape refusal; field Run 9. `guard_target` now rejects `..`/absolute/colon explicitly (`components()` does not normalize `..`).
- Transactional rollback restoring prior content (cancel, extraction write error, post-extraction failure): Verified — host regression tests (cancel-during-upgrade, write-error-during-extraction) plus field Run 7 (failed upgrade restores the old version byte-identical).
- Update channel (`update --manifest <https-url> [--check-only]`): Verified (host) for manifest parsing, version decisions, SHA-256 download verification with an injected fetcher; HTTPS-only WinHTTP fetch exercised in field Run 10 (check-only, download+verify, tamper refusal, http refusal).
- ARM64: compile-gated in CI (`aarch64-pc-windows-msvc`); the release's arm64 exe is best-effort (`continue-on-error`) until a runner image ships the MSVC ARM64 workload — a self-hosted runner with "MSVC v143 C++ ARM64 build tools" makes it green automatically.

## v0.13.0 delta

- Transactional uninstall (registry journal + restore on failure): Verified (host) — `tests/journal_tests.rs` covers journal set/delete/tree-delete restore, the rollback helper, and an end-to-end uninstall through the journal.
- Install/uninstall lock file (`.crimson-lock` with PID liveness): Verified (host) — lock acquired/released on all paths incl. error returns; `win::process_alive` for stale-lock detection.
- `--verify --repair-if-needed`, `--feedback`, GUI progress ETA, high-contrast mode: implemented; host-verified where testable (CLI flags, ETA formatting), GUI bits field-check via Run 11 of `docs/FIELD_VERIFICATION.md`.
- Runs 7–10 automation in `scripts/field-verify.ps1` (`-Runs` + `-OldInstaller`/`-NewInstaller`/`-Components`/`-UpdateManifest`): written, syntax-balanced; run on a real PC during the next field pass.
- `RELEASING.md`: release checklist incl. the tag delete+re-push gotcha.

## v0.16.0 delta — keyboard and screen reader

- Keyboard on every page (dialog-manager Tab / Shift+Tab, arrow keys
  between the scope radios, Space, Enter on the focused button): Partially
  Verified — a local test build (x86_64-pc-windows-msvc with the release
  manifest) on Windows 11 moved focus through each page's controls in order
  by posted key messages, Enter on Continue opened the options page, Space
  toggled a check box and the arrows switched scope. Real keystrokes with a
  person at the keyboard: Run 12 of `docs/FIELD_VERIFICATION.md`.
- Check boxes / radio buttons are now `BS_CHECKBOX` / `BS_RADIOBUTTON`
  (custom-drawn) mirroring State through `BM_SETCHECK`: Partially Verified —
  MSAA (`oleacc`) on the same build reports role "check box" / "radio
  button" with the checked state, and the state change after Space; `main`
  reported "push button" with no state for the same controls. Narrator
  itself not yet run (Run 12). Painting unchanged in the default theme
  (screenshot compared); components, post-install rows and the
  association row were not exercised by the sample project.

## Known limitations

- Packager mode (v0.6.0, closed limitations): a packed exe's identity
  is stamped at pack time — project VERSIONINFO always, project icon
  when `icon_file` is set (without one, the stub icon stays) — and a
  packed install's `Uninstall.exe` is the stub prefix only, not the
  whole Setup.exe. Remaining honest edges: `strip` returns the
  *stamped* stub rather than the pristine one (use `pack --no-stamp`
  for byte-exact stub recovery), and stamping zeroes the PE checksum
  (binaries are unsigned).
- File associations cannot override a user's `UserChoice` default
  handler on Windows 10/11 (hash-protected by design; no workaround
  attempted) — the program is registered and listed in Open With, and
  becomes the default only where Windows honours legacy defaults.
- The DEFLATE encoder matches greedily (chain 1, 32 KB window, one
  block for the whole input) between a fixed-Huffman and a
  dynamic-Huffman serialization; dynamic tables close the old
  fixed-only ratio gap on skewed data, but high-setting zlib/7-Zip
  still compress mixed/binary payloads smaller (lazy matching, block
  splitting). Incompressible entries are stored verbatim, so deflate
  mode never meaningfully expands a file. The decoder is complete.
  A compression crate was weighed and rejected; the reasoning is
  documented in `src/deflate.rs` and the README's Design decisions.
- Sample payload is a `.bat` demo, by design (see README).
- Cancel is checked between files and mid-file (1 MiB chunks); a
  multi-hundred-MB single file can still take up to one chunk to stop.
- Uninstall removes paths in a verified install record and installer
  bookkeeping. It keeps untracked files, including optional logs written
  by older installers. It refuses a missing, invalid, or moved record
  and does not follow links or junctions inside the install tree.
  This does not change the separate, explicit data cleanup option.
- Binaries are unsigned, per SEAN's standing rule (no signing unless
  required). The update channel therefore verifies downloads by SHA-256
  over HTTPS only; signed manifests are not available without a
  certificate (deferred until SEAN has one).
- No ARM64 release binary yet: the release workflow's arm64 job is
  best-effort (`continue-on-error`) until a runner image ships the MSVC
  ARM64 workload; CI compile-gates `aarch64-pc-windows-msvc` meanwhile.
- No binary delta patches: upgrades skip byte-identical files but still
  carry the full payload (deliberate — keeps the bundle format simple).
- Registry/shortcut removal on uninstall is tracked per association, not
  per component (deferred — components share the app-level entries).
- Uninstall is transactional for file association registry changes;
  files already deleted cannot be undeleted, so a failure restores associations and
  reports the error rather than pretending success.
