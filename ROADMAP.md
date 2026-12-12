# Roadmap

Version 0.16.0 ships Windows x64 Setup and portable packages. Setup shows file-copy progress and details, handles changes in display scale, and updates an existing copy in its current install scope. ARM64 did not ship.

## Next checks

- Try the current installer with a standard user and an administrator. Verify updates, cancellation and rollback, and uninstall without removing app data by default.
- Keep the limits visible: Setup cannot move data between install scopes. Check that selecting a different scope gives a useful explanation and does not leave two copies.
- Keep the x64 release checks in place for projects that package with CrimsonInstall. Consider ARM64 only after an install and upgrade test on ARM64 Windows.

CrimsonInstall remains the packaging option until AppWrap can safely take its place.

[Release guide](RELEASING.md) | [Verification status](QUALITY.md)
