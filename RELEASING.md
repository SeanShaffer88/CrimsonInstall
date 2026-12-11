# RELEASING.md — how to cut a CrimsonInstall release

Releases are tag-driven: pushing a `vX.Y.Z` tag runs
`.github/workflows/release.yml`, which builds the assets, stages them,
and publishes the GitHub release. This file is the checklist around that.

## 1. Pre-flight (local gate)

Run the full gate on a clean tree and make sure it is green:

```powershell
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
cargo clippy --target x86_64-pc-windows-gnu --all-targets -- -D warnings
cargo clippy --target aarch64-pc-windows-msvc --all-targets -- -D warnings   # needs: rustup target add aarch64-pc-windows-msvc
cargo build --release --target x86_64-pc-windows-gnu
```

CI (`.github/workflows/ci.yml`) runs the same checks plus the DEFLATE
cross-check against Python zlib (`scripts/crosscheck-deflate.py`).

## 2. Docs pass

- `CHANGELOG.md`: move the `## [Unreleased]` entries under a new
  `## [X.Y.Z] - <today>` heading. Plain English, user-facing — no
  internal jargon, no "refactored the parser".
- `README.md` Status line and `QUALITY.md` header: bump to the new
  version, and record what is Verified vs Partially Verified.
- `docs/FIELD_VERIFICATION.md`: add/adjust runs for anything new.
- `docs/AI_PACKAGING.md`: update the schema if `installer.toml` gained
  keys or `install.json` gained fields.

## 3. Version bump

- `Cargo.toml` `version = "X.Y.Z"` (the installer's own `--version`
  prints this).
- Commit everything on `main`.

## 4. Tag and push

```powershell
git tag vX.Y.Z
git push origin vX.Y.Z
```

The tag push triggers the release workflow: build-linux (ubuntu),
build-arm64 (windows-latest, best-effort `continue-on-error` until a
runner ships the MSVC ARM64 workload), and stage (windows-latest), which
assembles `dist/`, writes `SHA256SUMS.txt`, and publishes the release
with the assets listed in AGENTS.md ("Release shape").

## 5. Verify the release

The release workflow checks each Windows Setup file's architecture, app
icon, version resource, and Per-Monitor V2 manifest before staging it.
The ARM64 gate uses the Windows SDK resource compiler in the MSVC
environment. A successful compile without these resources does not
qualify for the release.

- `gh release view vX.Y.Z` (or the Releases page): all expected assets
  present — `*-x64-Setup.exe`, `*-arm64-Setup.exe` (when the arm64 job
  succeeded), `*-Portable.zip`, `*-x64-linux.tar.gz`, `SHA256SUMS.txt`.
- Download `SHA256SUMS.txt` and check one asset's hash locally.
- Run `scripts/field-verify.ps1` on a real Windows PC against the
  released exe (see `docs/FIELD_VERIFICATION.md`); attach
  `crimson-verify.log` to any failure report.

## 6. Tag-move gotchas (learned the hard way)

- Force-pushing a moved tag does **not** retrigger the release
  workflow. To re-publish: `git push origin :refs/tags/vX.Y.Z` then
  `git push origin vX.Y.Z` (delete + re-push).
- The `gh` CLI in some environments cannot delete releases or dispatch
  workflows (403) — use git tag delete/push instead.
- The arm64 asset is best-effort by design; a missing
  `*-arm64-Setup.exe` is not a release blocker (documented in
  QUALITY.md). It turns green automatically once a runner image ships
  the "MSVC v143 C++ ARM64 build tools" workload.

## 7. SemVer quick reference for this project

- **Patch** (`0.12.x`): bug fixes, no new config keys or CLI flags.
- **Minor** (`0.x.0`): new features — components, tasks, verbs, update
  channel, new CLI flags, new `install.json` fields.
- **Major**: only if the bundle/installer format or CLI breaks
  compatibility (none so far; bundle v1 readers still work).
