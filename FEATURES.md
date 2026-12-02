# Features

- **Context verbs (v0.5.0):** `[[context_verb]]` sections in
  `installer.toml` attach right-click menu verbs to a declared
  `[[file_association]]`'s ProgId, under the same scope root:
  `ProgId\shell\<name>` (menu label + `Icon` value) and
  `shell\<name>\command`. Verb ids are `[A-Za-z0-9_-]`, unique per
  ProgId (case-insensitive); `open` is reserved. `label` defaults to
  "Open with <Program>", `target` to the association's target, and a
  verb marked `default = true` (at most one per ProgId) becomes the
  double-click action. Everything flows through the install plan as
  data (plan JSON associations gain `verbs`) and the session log.
  `install.json` records each verb (`created`, `was_default`) plus the
  ProgId's `previous_shell_default`; uninstall removes verbs whose
  command is still ours, leaves changed ones in place, and restores
  the previous default verb. The Options view shows a "Right-click: …"
  line; the uninstall confirmation lists verbs to remove and the
  default-verb restore.

- **File associations (v0.4.0):** `[[file_association]]` sections in
  `installer.toml` (extension, ProgId, description, target, icon,
  open-command args — with derived defaults) register the program
  under `Software\Classes` in the install scope's root (HKCU/HKLM):
  extension default → ProgId, `OpenWithProgids` (Open With listing),
  ProgId description / `DefaultIcon` / `shell\open\command`, plus
  `SHChangeNotify` so Explorer refreshes immediately. The previous
  handler is recorded in `install.json` (`previous_default`,
  `created_progid`) and uninstall restores it — removing only what is
  still ours and leaving anything another program claimed since.
  Upgrades keep the original pre-first-install handler. Honest limit:
  Windows 10/11's hash-protected `UserChoice` still governs the
  default handler and cannot be set programmatically (no hash hacks
  attempted). The Options view shows a "Will associate: …" line; the
  uninstall confirmation lists associations to remove/restore.

- **v0.3.0:** optional DEFLATE compression (hand-rolled inflate +
  fixed-Huffman/LZ77 encoder; archive format v2 with per-entry
  stored/deflated flag, v1 archives still unpack; bundle format v2,
  v1 bundles still accepted); cancellable installs (Cancel button,
  rollback of the current run's files); collision guard (foreign
  non-empty target → GUI Overwrite/Abort warning, CLI needs `--force`;
  our own previous install upgrades in place) and disk-space check
  (payload × 1.1); progress detail ("Extracting <file> — N of M" +
  percentage) in GUI and `--verbose` CLI; post-install buttons (Launch
  now / Open install folder / View log; failure view adds Copy log
  path); in-window license reader (Read License / Back); richer `installer.toml` (`built_by`, `window_title`,
  `icon_file`, `install_dir_name`, `default_*` checkbox states,
  `min_windows_build`, `success_message` / `failure_message`,
  `compression`, `[[extra_shortcut]]` blocks); PE VERSIONINFO generated
  from the project config; portable `extract` mode (payload only);
  `--log <path>`; uninstall confirmation lists will/won't-remove;
  field-verification run-sheet + post-condition script prepared
  (`docs/FIELD_VERIFICATION.md`, `scripts/field-verify.ps1`).

- **Packager mode (v0.2.0):** `pack` appends a project's config + payload
  as a CRC-guarded bundle to a prebuilt stub exe — any project packaged
  with one command, no recompile; `inspect` verifies a packed file
  (config, payload listing, SHA-256); `strip` returns the stub the file
  was packed from. AI operator contract in `docs/AI_PACKAGING.md`.

- **Roadmap completion (v0.6.0):** `pack` stamps the project's
  VERSIONINFO — and its `icon_file` icon, when set — into the stub's PE
  resources before appending the bundle (pure-Rust resource editor;
  manifest and all other resources preserved byte-for-byte;
  `pack --no-stamp` packs the pristine stub instead). `inspect` reads
  the stamped identity back (version strings, icon sizes, custom-icon
  flag). Packed installs copy only the stub prefix as `Uninstall.exe`
  (uninstall never reads the bundle). Root `LICENSE` (identical MIT
  text as `license.txt`) for GitHub license detection.

- Single-window installer, three views in one window (Welcome & License →
  Installation & Configuration → Progress/Completion), no wizard sidebar.
- Charcoal `#1A1A1E` + crimson `#AC1E36` theme, DWM dark title bar,
  Per-Monitor DPI v2 manifest.
- "Built by Sean Shaffer" header; program name/version/tagline populated
  from `installer.toml`.
- License read inside the window: the welcome view's **Read License**
  button swaps to a read-only license view with a Back button. (The
  original brief's editor link was removed in v0.7.1.)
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
