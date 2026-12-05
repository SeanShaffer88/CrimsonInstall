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
- Release shape: exactly one `*-x64-Setup.exe` + one `*-Portable.zip` + one `*-linux.tar.gz` (CLI-only) + `SHA256SUMS.txt`; no MSI (arm64 exe pending runner toolchain)
- Budgets: single exe, no runtime dependencies, no telemetry/cloud, no network code
- Special rules: no `unwrap`/`expect` in production paths; scoped tooltips only; Per-Monitor DPI v2 manifest embedded via build.rs windres; merge/tag/release only at SEAN's explicit say-so
- Known limitations live at: `QUALITY.md` · Parity mapping: `docs/PARITY.md`
