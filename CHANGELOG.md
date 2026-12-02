# Changelog

## [0.1.1] - 2026-12-01

- Fixed the white boxes behind every text label in the installer window
  (SEAN's field screenshot of v0.1.0): the `WM_CTLCOLORSTATIC` /
  `WM_CTLCOLORBTN` handlers passed the control HWND (`lparam`) to
  `SetBkMode` / `SetTextColor` instead of the HDC (`wparam`), so the
  transparent-background and white-text calls silently failed and labels
  painted over the default opaque white background. All labels now render
  white text directly on the charcoal background; the license link is a
  light crimson-pink, still with no background box.
- Checkbox and radio captions are owner-drawn (themed comctl32 v6
  button-family controls ignore `WM_CTLCOLOR*` for their captions):
  white caption on charcoal, charcoal glyph box/circle with a crimson
  mark when checked. Back / Browse / Launch are owner-drawn the same
  way; the path edit field is white text on charcoal.
- All text is larger (~+35%): program name 32pt bold, header 14pt,
  version/tagline 14pt, license link 13pt underlined, body and captions
  12pt, primary buttons 15pt bold — all DPI-scaled point sizes, with
  control rects adjusted to fit the 540×430 window.
- Windows runtime of the fix is Unverified until SEAN runs v0.1.1.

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
