# Features

- Single-window installer, three views in one window (Welcome & License →
  Installation & Configuration → Progress/Completion), no wizard sidebar.
- Charcoal `#1A1A1E` + crimson `#DC2645` theme, DWM dark title bar,
  Per-Monitor DPI v2 manifest.
- "Built by Sean Shaffer" header; program name/version/tagline populated
  from `installer.toml`.
- License as a link that opens the plain-text license in the user's default
  text editor (written to `%TEMP%` first) — never an embedded scroll box.
- Per-user install (`%LocalAppData%\Programs\<Prog>`, no UAC) and
  system-wide install (`%ProgramFiles%\<Prog>`, UAC via elevated relaunch
  with serialized options).
- Custom install path with Browse (folder picker).
- Desktop and Start Menu shortcuts via `IShellLinkW` COM (hand-rolled
  vtables; windows-sys only dependency).
- Conditional per-project options, shown only when enabled in
  `installer.toml`: auto-start at login (HKCU Run key), run in system tray,
  start minimized to tray — tray choices recorded in `install.json`.
- Embedded payload: `build.rs` packs all of `payload/` into a
  length-prefixed archive (no zip crate) and embeds the license text;
  extraction rejects path traversal.
- Uninstaller registration in Apps & Features (HKCU/HKLM by scope); the
  installer copies itself as `Uninstall.exe`; `--uninstall` removes files,
  shortcuts, the Run entry and the registry entry, and schedules its own
  deletion at reboot.
- Full CLI parity: `--install --uninstall --clean --silent --json
  --dry-run --verbose/--debug/--trace --scope --dir --desktop/--no-desktop
  --start-menu/--no-start-menu --autostart --tray --minimized --launch`.
- Background-thread install with progress messages; window stays responsive.
- Session log at `%TEMP%\<Prog>-install.log` (names/lengths only).
- Zero telemetry, zero network, static CRT, single exe, no runtime deps.
- Reconfigurability proven by test: different `installer.toml` + payload
  produces a different project's install with zero code changes.
