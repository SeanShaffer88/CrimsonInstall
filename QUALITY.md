# QUALITY.md — CrimsonInstall v0.1.1

Honest self-assessment. Claims are labelled Verified / Partially Verified /
Unverified; nothing here inflates past the evidence.

| Area | State | Evidence |
|---|---|---|
| Config parsing (hand-written TOML subset) | Verified | Host tests incl. rejection of malformed input and bad scope/booleans |
| Payload archive pack/unpack | Verified | Round-trip tests incl. subfolders, empty files, truncation and `..` traversal rejection |
| Scope path resolution | Verified | Host tests for user/system/custom paths |
| CLI parse + elevated-relaunch arg round-trip | Verified | Lossless round-trip test incl. quoted path with a space |
| Reconfigurability (different config → different project) | Verified | Test installs two different projects with the same operations, checks files + `install.json`, uninstalls one |
| Embedded sample payload/config coherence | Verified | Test checks the built-in payload contains `exe_name` and the license is embedded |
| Gate (fmt, clippy host + windows-gnu, host tests) | Verified | Run locally for v0.1.1, all green |
| Release binary | Partially Verified | windows-gnu release build; PE imports are Windows system DLLs only (incl. the OS `msvcrt.dll`); `.rsrc` section present with icon + manifest; feature strings present |
| GUI rendering on a real PC | Partially Verified | v0.1.0 FIELD-EVIDENCED by SEAN's screenshot 2026-12-01: window, charcoal background, crimson Continue button and all View 1 text render on his Windows PC — with the defect that every text label sat on a white rectangular box (wrong-HDC bug in the colour handlers, fixed in v0.1.1). The v0.1.1 fix itself is Unverified until SEAN runs it |
| Actual install / shortcuts / Run key / Apps & Features on a real PC | Unverified | Code paths compile and are unit-isolated, but COM shortcut creation and registry writes have only run in CI-grade checks, not on SEAN's PC |
| UAC elevation flow | Unverified | Relaunch code compiles; the live prompt/accept flow has not been observed |
| Uninstall on a real PC (incl. self-delete scheduling) | Unverified | Filesystem removal is host-tested; registry/shortcut removal and reboot-scheduled self-delete are not field-observed |

## Known limitations

- Sample payload is a `.bat` demo, by design (see README).
- Mid-extract cancel is not offered; extraction of template-scale payloads
  is near-instant and the window stays responsive.
- The uninstaller removes the install folder's contents; user data a
  program created elsewhere is the program's own responsibility.
- Binaries are unsigned, per SEAN's standing rule (no signing unless
  required).
