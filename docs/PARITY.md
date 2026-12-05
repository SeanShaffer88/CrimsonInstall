# PARITY.md — brief → implementation

| Brief requirement | Implementation | Where |
|---|---|---|
| Native Windows 11 x64, static, zero runtime deps | Rust + windows-sys 0.59 only; `+crt-static` for windows-gnu (`.cargo/config.toml`) | `Cargo.toml` |
| Charcoal + red, compact centered single window | `#1A1A1E` bg, `#ff8172` owner-draw primaries with charcoal captions, centered 540×430, minimal chrome + DWM dark title bar | `src/main.rs` gui |
| Single-view transitions, no sidebar | Control groups shown/hidden in the same window | `src/main.rs` gui |
| Header "Built by Sean Shaffer" | View 1 header static, crimson | View 1 |
| Dynamic program name/version/tagline | Generated constants from `installer.toml` | `build.rs`, `src/config.rs` |
| License accessible from the welcome screen | **Read License** button swaps to the in-window reader; the v0.1.0 editor hyperlink was removed in v0.7.1 at SEAN's direction | View 1 / license view |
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

| Packager mode (v0.2.0): one command packages any project, no recompile | Appended bundle (archive + `.crimson/config.toml` / `.crimson/license.txt` + 32-byte CRC footer) read at startup with embedded fallback; `pack` / `inspect` / `strip` subcommands; AI contract in `docs/AI_PACKAGING.md` | `src/bundle.rs`, `src/config.rs`, `tests/pack_tests.rs` |

Deviations: none from the brief. Chrome choice (minimal chrome over
borderless) is justified in the README, as the brief allowed.

## v0.3.0 suggestion batch → implementation

| Suggestion | State | Where |
|---|---|---|
| 1. Field verification | **Prepared only** — run-sheet + post-condition script written; runtime stays Unverified until a person runs it | `docs/FIELD_VERIFICATION.md`, `scripts/field-verify.ps1` |
| 2. Integration tests + plans as data + dry-run asserts | Implemented — plan exposes files/shortcuts/registry/Run as data; tests assert post-conditions, dry-run touches nothing | `src/lib.rs` (`build_install_plan`), `tests/v03_tests.rs` |
| 3. Cancel during extraction | Implemented — AtomicBool checked between files, rollback of this run's files, GUI Cancel button, cancel test via after-file hook | `src/install.rs`, `src/main.rs`, `tests/v03_tests.rs` |
| 4. Configurable header + window title | Implemented — `built_by` (empty hides), `window_title` | `src/lib.rs`, `build.rs`, GUI |
| 5. Custom icon | Implemented for template mode (`icon_file`); pack mode keeps the stub's icon (documented) | `build.rs`, `docs/AI_PACKAGING.md` |
| 6. Progress detail | Implemented — callback carries file/files/bytes; GUI detail line, CLI `--verbose` lines, `--json` final summary only | `src/install.rs`, `src/main.rs` |
| 7. Post-install actions | Implemented — Launch now / Open install folder / View log; failure view View log + Copy log path | GUI View 3 |
| 8. License viewer | Implemented — Read License swaps to a read-only in-window view with Back; the editor hyperlink was removed in v0.7.1 | GUI View 1 / license view |
| 9. Richer installer.toml | Implemented — `install_dir_name`, `default_*`, `min_windows_build` (GetVersionExW check), `success_message` / `failure_message`; parser + serializer + schema doc updated | `src/lib.rs`, `src/bundle.rs`, `build.rs` |
| 9b. File associations / extra registered files | **Implemented in v0.4.0** — see the v0.4.0 section below | `src/lib.rs`, `src/install.rs`, `src/win.rs`, `tests/v04_tests.rs` |
| 10. Multiple executables | Implemented — `[[extra_shortcut]]` repeated-section syntax (chosen over full array-of-tables); extras get shortcuts only, recorded in `install.json`, removed on uninstall; parse/plan/uninstall tests | `src/lib.rs`, `src/install.rs` |
| 11. Optional compression | Implemented — hand-rolled inflate + LZ77 encoder that writes both a fixed-Huffman and a dynamic-Huffman block and keeps the smaller (length-limited trees, canonical codes, RFC 1951 16/17/18 code-length RLE); archive v2 per-entry flag; v1 compat fixture test; Python-zlib fixtures embedded with provenance; Rust→Python direction checked in the gate and cross-checked in the sandbox; bundle format v2 accepts v1 | `src/deflate.rs`, `src/lib.rs`, `src/bundle.rs`, `tests/deflate_tests.rs` |
| 12. Collision + disk space | Implemented — `classify_target` (Fresh/Ours/Foreign), GUI warning view, CLI `--force`; `GetDiskFreeSpaceExW`, required = total × 1.1, pure `space_ok` tested with injected values | `src/lib.rs`, `src/install.rs`, `src/win.rs`, GUI |
| 13. Uninstall confirmation + `--log` | Implemented — GUI confirm lists will/won't-remove from `install.json`; `--uninstall --dry-run` prints the same; `--log <path>` global | `src/main.rs`, `src/cli.rs` |
| 14. PE VERSIONINFO | Implemented — `build.rs` generates it from the config (description, product, versions padded to 4 parts, company, original filename); gate greps the built exe | `build.rs` |
| 15. Program-named demo copy | Implemented — `build-release.ps1` also stages `<ProgramName>-v<Version>-x64-Setup.exe`; canonical 3-asset shape unchanged | `scripts/build-release.ps1` |
| 16. Portable mode | Implemented — `extract <exe> --to <dir> [--json]` + `--extract` parity; payload only | `src/bundle.rs`, `src/main.rs` |
| 17. Signing note | Implemented — README "Unsigned by design" | `README.md` |
| 18. README walkthrough + Gotchas | Implemented — "How I use this for my own projects", "Gotchas" | `README.md` |
| 19. Version 0.3.0 + CHANGELOG | Implemented | repo-wide |

DevTools library check (SEAN's direction, 2026-12-01): the local
DevTools clone was searched for DEFLATE/compression, CRC/SHA,
installer/COM patterns and field-test harnesses — it is a
docs/contracts library with no reusable code for those pieces, so they
are hand-rolled as briefed. Patterns that WERE followed and credited:
asset naming + verify discipline and the `extract` command precedent
(`docs/08-packaging-seanpak.md`), release verification discipline
(`docs/09-release-and-verification.md`).

## v0.4.0 file associations → implementation

| Spec item | State | Where |
|---|---|---|
| `[[file_association]]` sections (extension/prog_id/description/target/icon/command_args, derived defaults, extension normalization + validation, duplicate rejection) | Implemented | `src/lib.rs` (`FileAssociation::resolve`, `parse_config`), `build.rs` (template mode), `src/bundle.rs` (serializer round-trip) |
| Scope-aware `Software\Classes` registration (HKCU user / HKLM system): ext default → ProgId, OpenWithProgids, ProgId description / DefaultIcon / shell\open\command | Implemented — flows through the install plan as data (`associations` list + registry writes, plan JSON included) | `src/lib.rs` (`association_plans`, `association_registry_writes`), `src/install.rs` |
| Honest UserChoice limit (no hash hacks) | Documented in code + README Gotchas + FEATURES + AI_PACKAGING | `src/lib.rs` doc comment, `README.md`, `docs/AI_PACKAGING.md` |
| SHChangeNotify(SHCNE_ASSOCCHANGED) after registration + removal | Implemented | `src/win.rs` (`assoc_changed`), `src/install.rs` platform |
| install.json `associations[]` (previous_default, created_progid); careful uninstall (OpenWithProgids always removed; ProgId tree only when created-by-us or content unchanged; previous default restored only while still ours); upgrade carry-forward of the original previous_default | Implemented — pure logic over a `RegistryStore` trait; Windows impl in `src/win.rs`, in-memory model drives host tests | `src/lib.rs` (`capture_association_records`, `remove_associations`), `src/install.rs`, `tests/v04_tests.rs` |
| Uninstall confirmation lists associations (GUI text + `--uninstall --dry-run` text/JSON) | Implemented | `src/lib.rs` (`uninstall_plan_text` / `uninstall_plan_json`) |
| Target existence validated against the payload at pack time and plan time | Implemented | `src/lib.rs` (`validate_association_targets`), `src/bundle.rs` (`build_packed`), plan builder |
| GUI: static "Will associate: …" line on the Configuration view, no new checkboxes | Implemented | `src/main.rs` gui (View 2) |
| Field verification for associations | Prepared — run-sheet Run 5 + optional `field-verify.ps1` checks driven by `install.json`; runtime stays Unverified | `docs/FIELD_VERIFICATION.md`, `scripts/field-verify.ps1` |

DevTools check for v0.4.0: searched the local DevTools clone for
file-association / `Software\Classes` / OpenWithProgids / UserChoice
material — none present (docs/contracts library, no code), so the
feature is hand-rolled on the existing in-repo patterns; nothing to
credit beyond the standing packaging/verification patterns above.

## v0.5.0 context verbs → implementation

| Spec item | State | Where |
|---|---|---|
| `[[context_verb]]` sections (extension/name/label/target/icon/command_args/default, derived defaults, resolved after all associations regardless of file order, undeclared-extension error) | Implemented | `src/lib.rs` (`ContextVerb::resolve`, `parse_config`), `build.rs` (template mode), `src/bundle.rs` (serializer round-trip) |
| Verb-id rules: sanitized `[A-Za-z0-9_-]`, `open` reserved, case-insensitive uniqueness per ProgId, at most one default per ProgId | Implemented — parser + build.rs reject violations | `src/lib.rs`, `build.rs`, `tests/v05_tests.rs` |
| Scope-aware registration: `ProgId\shell\<name>` label + `Icon`, `shell\<name>\command`; default verb sets the ProgId `shell` default value | Implemented — flows through the install plan as data (`associations[].verbs` + registry writes, plan JSON included); SHChangeNotify as for associations | `src/lib.rs` (`association_plans`, `association_registry_writes`), `src/install.rs` |
| install.json `associations[].verbs[]` (name, created, was_default) + `previous_shell_default`; careful uninstall (verbs first; removed while their command still matches what we wrote, changed ones left + logged; previous shell default restored only while still ours); upgrade carry-forward of the original previous_shell_default | Implemented — pure logic over the `RegistryStore` trait, in-memory model drives host tests | `src/lib.rs` (`capture_association_records`, `remove_associations`), `src/install.rs`, `tests/v05_tests.rs` |
| Uninstall confirmation lists verbs + default-verb restore (GUI text + `--uninstall --dry-run` text/JSON) | Implemented | `src/lib.rs` (`uninstall_plan_text` / `uninstall_plan_json`) |
| Verb target existence validated against the payload at pack time and plan time | Implemented | `src/lib.rs` (`validate_association_targets`), `src/bundle.rs` (`build_packed`), plan builder |
| GUI: static "Right-click: …" line on the Configuration view (buttons shift down when shown), no new checkboxes | Implemented | `src/main.rs` gui (View 2) |
| Field verification for verbs | Prepared — run-sheet Run 5 extended + optional `field-verify.ps1` verb checks driven by `install.json`; runtime stays Unverified | `docs/FIELD_VERIFICATION.md`, `scripts/field-verify.ps1` |

DevTools check for v0.5.0: searched the local DevTools clone for
context-menu / verb / `shell\` registration material — none present
(docs/contracts library, no code), so the feature is hand-rolled on
the v0.4.0 in-repo patterns; nothing to credit beyond the standing
packaging/verification patterns above.

## v0.6.0 roadmap completion → implementation

**The roadmap is complete.** Every item SEAN specified across
v0.1.0–v0.5.0 is implemented, and the limitations carried since
v0.2.0 are closed:

| Spec item | State | Where |
|---|---|---|
| PE resource stamping in pack mode: RT_VERSION always (same six strings as `build.rs`), RT_GROUP_ICON + RT_ICON from `icon_file` when set, everything else (incl. RT_MANIFEST) preserved byte-for-byte, growth shifts following sections, checksum zeroed | Implemented — pure-Rust PE resource editor, no new crates | `src/peres.rs`, `src/bundle.rs` (`stamp_stub`, `build_packed_stamped`), `tests/v06_tests.rs` |
| `inspect` reports stamped identity (VERSIONINFO strings read back, icon sizes, custom-icon flag vs the running binary's stub icon); pack `--json` gains `stamped` + `stamped_stub_size` | Implemented | `src/bundle.rs` (`stamped_summary`, `stamped_json`), `src/peres.rs` (`resource_summary`, `parse_version_strings`) |
| `strip` returns the stamped stub; stamping idempotent (strip → pack byte identity); `pack --no-stamp` restores the pristine-stub pack → strip identity | Implemented | `src/bundle.rs`, `tests/v06_tests.rs` |
| Root `LICENSE` with the identical MIT text as `license.txt` (both files stay) | Implemented | `LICENSE` |
| Slim `Uninstall.exe` for packed installs: stub prefix only, full-copy fallback, template mode unchanged | Implemented | `src/bundle.rs` (`uninstaller_bytes`), `src/install.rs`, `tests/v06_tests.rs` |
| Field verification for stamped identity | Prepared — run-sheet Run 6 (Explorer icon + file Properties); runtime stays Unverified | `docs/FIELD_VERIFICATION.md` |
