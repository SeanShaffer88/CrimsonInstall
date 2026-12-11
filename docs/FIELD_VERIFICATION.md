# FIELD VERIFICATION — CrimsonInstall run-sheet

**Status: PREPARED, NOT RUN.** Nothing in this document is evidence until
a person runs it on a real Windows PC and fills in the results table.
`QUALITY.md` keeps the Windows runtime **Unverified** until then.

Purpose: prove, on real Windows, what the host gate cannot — the GUI,
UAC, COM shortcuts, registry writes, and uninstall (incl. self-delete)
behaving as designed. Two accounts are needed because the two scopes
exercise different code paths and different registry roots.

## Setup

- A Windows 10 or 11 PC (note the build number in the results table).
- Two accounts:
  - **Account A — standard user** (no admin rights).
  - **Account B — administrator.**
- The installer under test: `dist/CrimsonInstall-v<ver>-x64-Setup.exe`
  (SampleApp demo) and/or a packed project exe.
- Optional but recommended: `scripts/field-verify.ps1` from this repo.
  Pass `-Installer <path to the Setup exe under test>` so the
  post-condition core comes from the installer's built-in `--verify`
  (files + CRC against the embedded payload); without it the script
  falls back to existence-level manual checks.

## Run 1 — per-user install (Account A, standard user)

1. Double-click the Setup exe.
   **Expected:** the window opens centered, charcoal background, white
   text on the dark background (no white boxes behind labels), red
   `#ff8172` Continue button with charcoal text, "Built by Sean Shaffer" header (unless the project
   config sets `built_by = ""`), program name shown with the tagline
   under it in smaller text (wrapped, not cut off) and the version on
   its own line under the tagline. For a packed project installer, the
   window's title-bar icon and the taskbar icon are the project's icon,
   not the generic Windows icon (v0.7.1 checks).
2. Click **Read License** on View 1.
   **Expected:** the license text appears inside the window, read-only;
   **Back** returns to View 1. (There is no license link on View 1 —
   it was removed in v0.7.1.)
3. Continue → View 2. Leave scope on **Per-user**.
   **Expected:** the selected scope radio shows a solid `#ff8172` dot and
   each checked box shows a charcoal check on `#ff8172`;
   install path shows
   `%LocalAppData%\Programs\<Program>`; no UAC prompt appears at any
   point in this run.
4. Leave Desktop + Start Menu checked; if the project shows them, also
   check auto-start / tray / minimized. Click **Install**.
   **Expected:** View 3 shows "Extracting <file> — N of M" with a moving
   percentage; the window stays responsive; **Cancel** is visible.
   Completion shows the success message (config `success_message` if
   set) and the buttons **Launch now**, **Open install folder**,
   **View log**, **Close**.
5. Post-condition checks (or run the script):
   `powershell -ExecutionPolicy Bypass -File scripts\field-verify.ps1 -Program <Program> -Scope user -Installer <Setup-exe>`
   **Expected:** every line PASS — payload files present, `install.json`
   matches the choices made (scope, shortcuts, autostart, tray,
   minimized, `files[]`, `extra_shortcuts[]`), `.lnk` targets resolve,
   Apps & Features entry exists under HKCU with an UninstallString
   pointing at `Uninstall.exe`, Run value present iff auto-start was
   checked.
6. Click **Launch now** (or the Desktop shortcut).
   **Expected:** the program starts; if tray/minimized were recorded, the
   program's own startup reads them from `install.json` (see README,
   "How I use this for my own projects").

## Run 2 — uninstall (Account A)

1. Start `Uninstall.exe` from the install folder with no arguments.
   **Expected:** a confirmation listing what WILL be removed (install
   dir + file count, shortcuts, registry entry, autostart entry) and
   what will NOT (files outside the install dir, user data elsewhere).
2. Confirm. Then run the script with `-Uninstall` already done manually,
   or let the script drive it:
   `... field-verify.ps1 -Program <Program> -Scope user -Installer <Setup-exe> -Uninstall`
   **Expected:** install dir gone, shortcuts gone, Apps & Features entry
   gone, Run value gone. `Uninstall.exe` schedules its own deletion at
   reboot — if it alone remains, reboot and confirm the folder is gone.

## Run 3 — system install (Account B, administrator)

Repeat Run 1 with scope **System-wide**.
**Expected differences:** a UAC prompt appears when Install is clicked
(elevated relaunch); install path is `%ProgramFiles%\<Program>`; the
Apps & Features entry lands under HKLM; shortcuts land in the shared
Desktop / Start Menu. Verify with the script using `-Scope system`,
then uninstall as in Run 2.

## Run 4 — cancel + collision (either account)

1. Start an install and click **Cancel** mid-extraction.
   **Expected:** "Installation cancelled." is shown (plus the config
   `failure_message` if set); the files extracted in that run are
   removed; no `install.json` is written.
2. Create a folder at the target path containing an unrelated file (no
   `install.json`). Start the installer and choose that path.
   **Expected:** a warning view offers **Overwrite** / **Abort**; Abort
   changes nothing. (CLI equivalent: `--install` errors unless
   `--force` is passed.)

## Run 5 — file associations + context verbs (either account; needs a project that declares them)

The SampleApp demo declares no associations, so use a packed project
with at least one `[[file_association]]` (or add one to a test
project's manifest and pack it). Note the extension's current default
handler first (Settings → Apps → Default apps), if any.

1. Install the project (either scope).
   **Expected:** View 2 shows a "Will associate: .ext" line before you
   click Install. After install, the script's association checks pass:
   `powershell -ExecutionPolicy Bypass -File scripts\field-verify.ps1 -Program <Program> -Scope <scope> -Installer <Setup-exe>`
   — extension key's default value is the project's ProgId,
   `OpenWithProgids` lists the ProgId, the ProgId key carries the
   description, `DefaultIcon`, and a `shell\open\command` pointing at
   the installed target; `install.json` has an `associations[]` entry
   whose `previous_default` matches the handler noted above (or null).
2. Right-click a file with that extension → **Open with**.
   **Expected:** the program is listed. Double-click behaviour depends
   on Windows, honestly: if a `UserChoice` default already existed for
   the extension, it still wins (hash-protected — the installer cannot
   and does not override it); where no UserChoice exists, the file
   opens with the newly installed program.
3. Context verbs (only when the project declares `[[context_verb]]`):
   View 2 showed a "Right-click: …" line before Install. Right-click a
   file with the extension.
   **Expected:** the context menu shows the verb's label (on Windows
   11 it may sit under "Show more options"). Choosing it launches the
   verb's target with the file — verify via the target's behaviour
   (e.g. the editor opens the file; for a `.bat` target, its output).
   If the project declares a `default = true` verb, double-clicking
   the file runs that verb instead of Open (subject to the same
   UserChoice honesty note as step 2). `install.json` has a `verbs[]`
   entry per verb plus the `previous_shell_default` that was there
   before (or null).
4. Uninstall (Run 2 flow; the confirmation lists the association, the
   verbs, and the handler/default verb that will be restored).
   **Expected:** the script's post-uninstall association checks pass —
   the OpenWithProgids entry is gone, the ProgId key is gone (it was
   created by the install), the extension's default is back to the
   `previous_default` recorded in step 1 (or absent when it was null),
   and — when the ProgId survived because it pre-existed — each verb
   key is gone and the ProgId's shell default is back to the recorded
   `previous_shell_default`. Right-clicking the file no longer shows
   the verb.

## Run 6 — packed-exe stamped identity (either account; needs a packed project)

Pack a project whose manifest sets `icon_file` (v0.6.0 pack stamps the
project's VERSIONINFO and icon into the stub before appending the
bundle). Work with the packed Setup.exe itself — no install needed
for steps 1–2.

1. Look at the packed Setup.exe in Explorer (large-icons view).
   **Expected:** the file shows the **project's** icon (from its
   `icon_file`), not the CrimsonInstall stub icon.
2. Right-click the packed Setup.exe → **Properties → Details**.
   **Expected:** File description is "<Program> Setup", Product name
   is the project's name, File/Product version are the project's
   version, Company is the publisher, and the file name matches the
   packed output's name. (Cross-check on the build host:
   `crimsoninstall inspect <packed> --json` shows the same strings
   under `version_info`, with `icon.custom: true`.)
3. Install from that packed exe, then check the install folder.
   **Expected:** `Uninstall.exe` is stub-sized — noticeably smaller
   than the packed Setup.exe (it is the stamped stub prefix only;
   the bundle is not copied). Uninstall via Run 2's flow completes
   normally from that slim copy.

## Run 7 — failed upgrade restores the old version (either account; v0.11.1+)

1. Install project v1 (silent: `--install --silent --json`). Note the
   installed file contents.
2. Prepare a v2 payload whose files differ, and make the install fail
   *after* extraction — easiest: cancel mid-extraction on a large
   payload (Cancel is checked between 1 MiB chunks).
   **Expected:** the install reports failure/cancel AND the old v1
   files are back byte-identical (compare content; `--verify` passes
   against the old `install.json`).
3. CLI equivalent: install v1, then run v2 `--install --silent` and
   cancel. **Expected:** non-zero exit, old files restored, old
   `install.json` and `Uninstall.exe` intact.

## Run 8 — components (either account; needs a project with `[[component]]`; v0.12.0+)

1. Run the GUI installer. **Expected:** one checkbox per declared
   component in the Options view, defaults matching `default = true`.
2. Uncheck one, install. **Expected:** only core + checked components'
   files exist; `install.json` has a `"components"` list; `--verify` passes.
3. CLI: `--install --silent --components docs`. **Expected:** same file
   set as the GUI run with only docs checked.
4. Reinstall (upgrade) with a different selection. **Expected:** newly
   selected component files appear; previously installed but now
   deselected files are left in place (upgrade semantics); `--verify` passes.

## Run 9 — task phases and verbs (either account; needs `[[task]]` sections; v0.12.0+)

1. Project with a `pre_install` task that exits non-zero. **Expected:**
   install aborts before any file is written; the install folder is
   empty or gone; non-zero exit on CLI.
2. Project with post_install `verb = "registry_set"` (HKCU). **Expected:**
   the value exists after install; a `verb = "delete"` with
   `path = "../escape"` is refused and logged (nothing outside the
   install folder is touched).
3. Uninstall. **Expected:** `pre_uninstall` / `post_uninstall` tasks run
   (visible in the session log).

## Run 10 — update channel (either account; v0.12.0+)

(Partially automated: `scripts/field-verify.ps1 -Runs 10 -UpdateManifest
<https-url>` covers the check-only call and the http-refusal.)

1. Serve a manifest over HTTPS (self-signed is fine with
   `CRIMSON_INSECURE_TLS=1` for the test): `{"version": "99.0",
   "url": "https://<host>/Setup.exe", "sha256": "<sha256 of the file>"}`.
2. `crimsoninstall update --manifest https://<host>/m.json --check-only`
   **Expected:** reports an update is available (latest 99.0).
3. Without `--check-only`: **Expected:** downloads to %TEMP%, verifies
   SHA-256, prints the path, and does NOT execute it. Corrupt the sha256
   in the manifest → **Expected:** checksum mismatch error, nothing kept.
4. An `http://` manifest URL → **Expected:** refused before any network I/O.

## Run 11 — reliability features (either account; v0.13.0+)

1. Start an install in the GUI, then try to start a second installer on
   the same folder. **Expected:** the second one refuses with a lock
   message (`.crimson-lock` in the install folder while busy).
2. Watch the progress view during a larger install. **Expected:** an
   estimated time remaining appears next to the current file.
3. With Windows high-contrast turned on, open the installer. **Expected:**
   the window uses the system high-contrast colors.
4. Tamper with an installed file, then run
   `--verify --dir <dir> --repair-if-needed`. **Expected:** verify reports
   the change, repairs it, and re-verifies clean.
5. Uninstall with `--uninstall --feedback "testing"`. **Expected:** the
   note appears in the uninstall log.
6. Force an uninstall to fail midway (e.g. make one payload file
   undeletable and run the uninstaller elevated enough to reach the
   registry steps). **Expected:** the command reports failure and the
   file-association registry entries are back to their pre-uninstall
   state (compare `HKCU\Software\Classes` before/after).

(Runs 7–9 are automated by `scripts/field-verify.ps1 -Runs 7,8,9` with
the extra parameters documented in the script header: `-OldInstaller`/
`-NewInstaller` for Run 7, `-Components` for Run 8.)

## Run 12 — keyboard and screen reader (either account; v0.16.0+)

1. Open the installer and don't use the mouse. Press Tab and Shift+Tab
   on each page. **Expected:** focus moves through every visible button,
   option and the folder box, and a focus border shows where it is.
2. On the options page, press Space on a check box. **Expected:** it
   toggles. Press the Up and Down arrows on the scope options.
   **Expected:** the selection moves and the folder path changes with it.
3. Press Enter on Continue, Back and Read License. **Expected:** each
   one acts as if clicked. (Don't press Enter on Install unless you mean
   to install.)
4. Turn on Narrator (Ctrl+Win+Enter) and Tab through the options page.
   **Expected:** each option is read as "check box" or "radio button"
   with "checked" or "not checked", and the state change is read when
   you press Space.


## Run 13 - display scale and fonts (v0.16.0+)

1. In a disposable Windows test session, open Setup at 100%, 150% and
   200%. Check Welcome, License, Options and the progress view. The text
   and buttons must remain visible, including on a 1080p display at 200%.
2. Move Setup between screens with different scale settings. The app
   should preserve its folder, check boxes, current page and keyboard focus.
3. Compare English and German with a non-Latin language and high contrast.
   Check that the displayed folder and license still show mixed-script text.

| Date | Windows build | Installer version | Run | Result | Notes |
|---|---|---|---|---|---|
| | | | 1 — per-user install | | |
| | | | 2 — uninstall | | |
| | | | 3 — system install | | |
| | | | 4 — cancel + collision | | |
| | | | 5 — file associations | | |
| | | | 6 — packed-exe stamped identity | | |
| | | | 7 — failed upgrade restores old version | | |
| | | | 8 — components | | |
| | | | 9 — task phases + verbs | | |
| | | | 10 — update channel | | |
| | | | 11 — reliability features | | |
| | | | 12 — keyboard and screen reader | | |
| | | | 13 - display scale and fonts | | |

Attach the `crimson-verify.log` the script writes (Desktop by default)
to any failure report.
