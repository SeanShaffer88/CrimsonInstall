# EXTENSIBILITY.md — design for components/tasks, scripting, and self-update

Status: implemented in the v0.12.0 unreleased cycle (components, task phases, update channel). The sandboxed verb DSL (section 3) remains a proposal — tasks currently run payload programs only.

The current core is already close to the right shape: `installer.toml` →
`InstallerConfig` → `build_install_plan` (pure data) → `perform_install_full`
(operations). Everything below extends that pipeline instead of replacing it.

## 1. Component system

Goal: let one payload carry optional parts the user can pick (or skip)
in the Options view and via CLI.

### Config schema (installer.toml)

```toml
[[component]]
id = "docs"                  # [a-z0-9_-], unique
label = "Documentation"       # GUI checkbox text (i18n override via label.<lang>)
default = true                # pre-checked
files = ["docs/**"]           # payload-relative globs this component owns
depends = ["core"]            # other component ids
```

Rules: ids unique; `depends` must reference declared components (no cycles);
a payload file may belong to at most one component (ambiguity = config error);
the implicit `core` component owns all unlisted files and is always installed.

### Plan changes

- `build_install_plan` gains `components: Vec<ComponentPlan>` (id, label,
  selected, file list) and filters `files` by the active selection.
- Selection input: GUI checkboxes + CLI `--components a,b` / `--no-components a`
  (explicit list overrides config defaults; `depends` auto-includes).
- `install.json` gains `components: ["core", "docs"]` so uninstall and
  `--verify` know which component owns each file.
- Uninstall removes only files of installed components; `--verify` checks them.

### Why this shape

Components stay *data*: the plan is still JSON-serializable, `--dry-run`
shows the resulting file list, and tests drive everything through the
in-memory `RegistryStore`/temp-dir model. No new concepts beyond "a named
subset of files".

## 2. Task system (superset of [[post_install]])

`[[post_install]]` already exists; generalize to ordered tasks with phases:

```toml
[[task]]
phase = "pre_install" | "post_install" | "pre_uninstall" | "post_uninstall"
run = "<payload exe>"          # must be in payload
args = "--register {install_dir}"
when = "always" | "component:<id>" | "first_install_only"
optional = true                # checkbox in GUI; CLI --optional
```

Semantics: pre_install tasks run before extraction (after collision/space
checks, inside the transaction — a hard failure rolls back nothing yet but
aborts cleanly); post_install failures are logged and reported (current
behaviour, kept); pre_uninstall tasks run before removal; post_uninstall
after. `when` gives the component linkage without a scripting language.

## 3. Scripting engine — recommended against; use the task pipeline

A real scripting engine (Inno/NSIS-style Pascal) contradicts the project's
core promise: *the whole installer is small enough to audit line by line*.
A sandboxed DSL is the middle ground, and it is all the task system needs:

- Whitelisted verbs only: `copy`, `move`, `delete`, `mkdir`, `registry_set`,
  `registry_delete`, `shortcut`, `run` (payload exe only, args are
  data, never shell-interpreted), `env_set`.
- No loops, no conditionals beyond `when`, no string interpolation beyond
  `{install_dir}` / `{lang}` / `{component:<id>}` placeholders.
- Every verb maps to an existing operation in `install.rs`, so each one is
  already tested; the DSL is just a declarative list of them.

If a project ever needs more, the answer is a real scripting engine in
Inno/NSIS, not a growing DSL here.

## 4. Update channel / self-update (opt-in, network only when invoked)

Hard rule preserved: **no network code runs unless the user passes an
explicit flag or sets `update_manifest_url` in installer.toml.**

### Flow

1. `crimsoninstall update --manifest <url>` (or `--check-update` for a
   dry report): fetch a small JSON manifest over HTTPS only (WinHTTP;
   http:// refused; host allow-list optional via config `update_allowed_hosts`).
2. Manifest: `{ "version": "0.12.0", "url": "https://…/Setup.exe", "sha256": "…" }`.
   When binaries are signed, add `"signature"` and verify before anything else.
3. Compare versions with the existing `compare_versions`; a downgrade is refused
   without `--force`.
4. Download to `%TEMP%`, verify SHA-256, then hand the new installer the
   current options (`--install --scope …`) — i.e. the new Setup.exe performs
   the upgrade of the *program*, not of itself; the installer binary itself
   is replaced via `MoveFileEx(MOVEFILE_DELAY_UNTIL_REBOOT)` or left for the
   next manual run. Never execute downloaded code without hash/signature
   verification; never update silently during a normal install.

### Code shape

New module `src/update.rs` (WinHTTP via windows-sys
`Win32_Networking_WinHttp`), thin CLI wiring in `cli.rs`/`main.rs`, and host
tests for manifest parsing/version comparison only — the network path is
field-verified, like the rest of the Windows behaviour.

## 5. Rollout order

1. Components (config → plan → GUI/CLI → install.json → uninstall/verify).
2. Task phases (generalize `[[post_install]]`).
3. Sandboxed task verbs if a real need appears.
4. Update channel (manifest parse + version compare first, download last).
