# Developer notes

## 0.16.1: Preserve files during uninstall

VideoToFrames 1.3.0 exposed the old behavior in an isolated Windows 11 upgrade test.
The app upgraded correctly. Uninstall removed an unrelated marker inside the
custom install folder, even when the command kept the configured data folders.
The old engine removed the whole install directory; the keep-data option did
not protect incidental files stored there.

- Use the checked install record to identify what Setup installed. Refuse to
  guess when the record is missing, damaged, or belongs to another copy. Ask
  the user to repair the same copy with Setup first.
- Do not remove a whole directory just because it belongs to the app. Remove
  known files and only empty folders. Leave junctions and unrelated shortcuts alone.
- In Windows tests use the test registry and unique fixture paths. The first CI
  run had parallel tests competing for one real uninstall-registration name.
- Merge candidate a49020693f8fe631df1469aab37ad6170fea25ff and main
  79b0abc7faf50770f0230af2870e47191b53d54e have the same tree. Both Windows
  and both Linux PR and push checks passed. The Windows local suite had 202
  tests; the x64 rehearsal stub also passed icon, version, and manifest checks.
  This evidence is not a claim about a separately built downstream Setup.
