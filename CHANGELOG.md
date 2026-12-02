# Changelog

## [0.1.0] - 2026-12-01

- Initial release of the reusable CrimsonInstall template.
- Three-view single window (Welcome & License, Installation &
  Configuration, Progress/Completion), charcoal + crimson, minimal chrome
  with DWM dark title bar, Per-Monitor DPI v2.
- `installer.toml` as the single per-project configuration file; `build.rs`
  hand-parses it (no toml crate), embeds the license, and packs `payload/`
  into a length-prefixed archive (no zip crate).
- Per-user / system-wide scopes, custom path + Browse, Desktop / Start Menu
  shortcuts via hand-rolled IShellLinkW COM vtables, conditional
  autostart / tray / minimized options, HKCU Run autostart, `install.json`
  choice recording, Apps & Features registration, self-copy uninstaller.
- Conditional UAC elevation by elevated relaunch with lossless serialized
  install arguments (round-trip tested).
- Full CLI parity, background-thread progress, session log, sample
  SampleApp payload (`SampleApp.bat` + text files).
- Windows runtime Unverified (no real-PC install pass yet).
