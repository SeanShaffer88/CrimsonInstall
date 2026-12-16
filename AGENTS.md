# CrimsonInstall — Project Rules

Prompt in force: The Elite Software Master Prompt v1.1 · Adaptive Engineering Contract V4.0
Purpose in one line: Reusable native Windows custom installer — template mode (edit `installer.toml` + `payload/`, rebuild) and packager mode (v0.2.0: `pack` appends a bundle to a prebuilt stub, no rebuild; AI contract in `docs/AI_PACKAGING.md`).
Tier: t1b (GUI/tray-class utility) — see `.project-tier`.

## Project Manifest

- Tier: t1b
- Stack: Rust, windows-sys 0.59 ONLY external crate; `+crt-static` for `x86_64-pc-windows-gnu` (`.cargo/config.toml`)
- Frozen foundation: operations-first — all install logic in `src/install.rs` + pure logic in `src/lib.rs` / `src/cli.rs` / `src/config.rs`; GUI in `src/main.rs` is a thin surface; Windows platform calls isolated in `src/win.rs`
- Config: `installer.toml` at repo root is the ONLY per-project file (plus `payload/` contents and `license.txt`); `build.rs` hand-parses it — no toml crate, no zip crate, ever, without SEAN's approval for a new dependency
- Build: `cargo build --release --target x86_64-pc-windows-gnu`
- Full gate: `cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test && cargo clippy --target x86_64-pc-windows-gnu --all-targets -- -D warnings && cargo build --release --target x86_64-pc-windows-gnu`
- Release shape: exactly one `*-x64-Setup.exe` + one `*-arm64-Setup.exe` + one `*-Portable.zip` + one `*-linux.tar.gz` (CLI-only) + `SHA256SUMS.txt`; no MSI
- Budgets: single exe, no runtime dependencies, no telemetry/cloud, no network code
- Special rules: no `unwrap`/`expect` in production paths; scoped tooltips only; Per-Monitor DPI v2 manifest embedded via build.rs windres; merge/tag/release only at SEAN's explicit say-so
- Known limitations live at: `QUALITY.md` · Parity mapping: `docs/PARITY.md`

<!-- toolbox-contract:begin -->
## Toolbox handoff

Use the [shared Toolbox guide](https://github.com/SeanShaffer88/aitools/blob/main/docs/LOCAL-TOOLBOX.md) before planning a build, test, package check, or release check. Use the project's own instructions and pinned tool versions first.

- On a configured Windows workbench, run the local Toolbox status check and use the relevant Headroom preflight before a large job. For GateRunner, preview the project gate, review its commands and checkout, then run the reviewed gate. Without the workbench, use the same repository-native commands and report which Toolbox checks were not run.
- Delegate only named, reviewed checks. Pass the checkout and revision, the files or fixture, the expected result, and the evidence to return. Use Toolbox handoff for supported offline evidence checks. Do not give another worker release, publish, credential, or cleanup authority through a handoff.
- Reuse PublishPilot for release-file verification, PortableProfiles for portable launcher checks, and the project's documented tools for native tests. A helper result is evidence for that check only; it cannot waive any required project or release gate.
<!-- toolbox-contract:end -->
