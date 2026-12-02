# QUALITY.md — CrimsonInstall v0.6.0

Honest self-assessment. Claims are labelled Verified / Partially Verified /
Unverified; nothing here inflates past the evidence.

| Area | State | Evidence |
|---|---|---|
| Config parsing (hand-written TOML subset) | Verified | Host tests incl. rejection of malformed input, all v0.3.0 keys, `[[extra_shortcut]]` sections, and serialize→parse round-trips (template + bundle serializers) |
| Payload archive pack/unpack (v1 + v2) | Verified | Round-trip tests incl. subfolders, empty files, truncation and `..` traversal rejection; v2 per-entry store/deflate flags; a v1 fixture built by the old writer still unpacks; edge tests (`tests/edge_tests.rs`) cover paths past MAX_PATH and ~2,000 bytes, a 255-byte single component, Unicode filenames (CJK, composed + combining accents, emoji, RTL scripts) round-tripping byte-exact and extracting to disk, 10,000-file archives, an empty archive, and the store fallback for incompressible data. Format/host logic only — Windows' own behaviour with >260-char paths at install time remains field-Unverified |
| DEFLATE (hand-rolled inflate + fixed-Huffman LZ77 encoder) | Verified | Three Python-zlib fixtures (dynamic Huffman, level-9 binary, stored blocks) embedded with provenance inflate correctly; Rust-encoded output decompresses under Python zlib (checked in the release gate) and round-trips in tests; text fixture shrinks to under a quarter |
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
| Progress reporting | Verified (host) | Callback test asserts per-file "N of M" descriptions and a final 100% |
| Uninstall plan | Verified (host) | Plan rebuilt from `install.json` lists files, shortcut names and the Run entry; will/won't-remove text renders; uninstall removes the payload files |
| File associations (config, plan, capture/removal logic) | Verified (host) | Parser tests (defaults, normalization, duplicate/invalid rejection, serializer round-trip); plan tests assert the five `Software\Classes` writes per association under HKCU and HKLM with resolved icon/command; install/uninstall post-conditions run against an in-memory `RegistryStore` model: previous default captured in `install.json` and restored, ProgId tree removed when created-by-us, changed pre-existing ProgId kept, third-party-claimed default left alone, upgrade carries the original previous default; pack rejects an association target missing from the payload (library + CLI), and a packed project installs its associations identically |
| Context verbs (config, plan, capture/removal logic) | Verified (host) | Parser tests (defaults incl. target inheriting the association's target, order-independent resolution, unknown-extension / reserved-`open` / duplicate / two-defaults rejection, serializer round-trip); plan tests assert the `shell\<verb>` label/Icon/command writes under HKCU and HKLM and the shell-default write for a default verb; install/uninstall post-conditions run against the in-memory `RegistryStore` model: verb keys registered, previous shell default captured in `install.json` and restored, pre-existing and third-party-changed verbs left alone, upgrade carries the original previous shell default; pack rejects a verb target missing from the payload, and a packed project installs its verbs identically |
| File associations + context verbs on a real PC (registration, Open With listing, right-click menu, Explorer refresh, restore) | Unverified | Registry writes go through the same plan/store path as the Apps & Features entry, but no association or verb has been registered on a real Windows PC yet; the field run-sheet's Run 5 covers both. Note the documented platform limit: Windows 10/11's hash-protected `UserChoice` governs the default handler and cannot be set programmatically — registration + Open With listing is what the installer controls |
| Packed exe on Windows | Unverified | A packed installer's GUI/install run on a real PC has not been observed |
| Gate (fmt, clippy host + windows-gnu, host tests, windows-gnu release build) | Verified | Run locally for v0.6.0, all green |
| Release binary | Partially Verified | windows-gnu release build; PE imports are Windows system DLLs only (incl. the OS `msvcrt.dll`); `.rsrc` present with icon + manifest + VERSIONINFO whose strings match `installer.toml` (checked in the gate) |
| GUI rendering on a real PC | Partially Verified | v0.1.0 FIELD-EVIDENCED by SEAN's screenshot 2026-12-01: window, charcoal background, crimson Continue button and all View 1 text render on his Windows PC — with the defect that every text label sat on a white rectangular box (wrong-HDC bug in the colour handlers, fixed in v0.1.1). The v0.1.1 fix itself is Unverified until SEAN runs it. All v0.3.0 GUI additions (license view, warning view, Cancel, result buttons) are likewise Unverified on a real PC |
| Actual install / shortcuts / Run key / Apps & Features on a real PC | Unverified | Code paths compile and are unit-isolated, but COM shortcut creation and registry writes have not run on SEAN's PC. **A complete field run-sheet is prepared** — `docs/FIELD_VERIFICATION.md` + `scripts/field-verify.ps1` — and this row stays Unverified until it is run and its results table filled in |
| UAC elevation flow | Unverified | Relaunch code compiles; the live prompt/accept flow has not been observed |
| Uninstall on a real PC (incl. self-delete scheduling) | Unverified | Filesystem removal is host-tested; registry/shortcut removal and reboot-scheduled self-delete are not field-observed (covered by the prepared run-sheet) |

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
- The DEFLATE encoder is fixed-Huffman-only (one block, greedy
  chain-1 LZ77, 32 KB window): compression ratio trails zlib/7-Zip,
  roughly zlib level 1–3 on text and sometimes worse on mixed/binary
  payloads. Incompressible entries are stored verbatim, so deflate
  mode never meaningfully expands a file. The decoder is complete.
  A crate or a larger hand-rolled encoder was weighed and deferred;
  the reasoning is documented in `src/deflate.rs` and the README's
  Design decisions.
- Sample payload is a `.bat` demo, by design (see README).
- Cancel is checked between files, not mid-file; template-scale
  payloads extract near-instantly per file.
- The uninstaller removes the install folder's contents; user data a
  program created elsewhere is the program's own responsibility.
- Binaries are unsigned, per SEAN's standing rule (no signing unless
  required).
