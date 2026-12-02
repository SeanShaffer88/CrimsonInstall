# CrimsonInstall v0.7.0 release staging (Windows).
# Builds the demo (SampleApp) installer and stages dist/ with exactly:
#   CrimsonInstall-v0.7.0-x64-Setup.exe    (the demo installer binary itself)
#   CrimsonInstall-v0.7.0-x64-Portable.zip (template source + demo installer)
#   SHA256SUMS.txt
# plus a program-named copy of the demo installer
#   <ProgramName>-v<Version>-x64-Setup.exe (from installer.toml)
# which demonstrates the per-project naming `pack` produces. The canonical
# release shape (Setup + Portable + SHA256SUMS) is unchanged; the demo
# copy is a dist/ convenience, not a release asset.
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

cargo build --release --target x86_64-pc-windows-gnu
if ($LASTEXITCODE -ne 0) { throw 'build failed' }

# Read the demo project's name/version from installer.toml.
$toml = Get-Content (Join-Path $root 'installer.toml') -Raw
$progName = if ($toml -match 'program_name\s*=\s*"([^"]+)"') { $Matches[1] } else { 'SampleApp' }
$progVer = if ($toml -match '(?m)^version\s*=\s*"([^"]+)"') { $Matches[1] } else { '1.0.0' }

$dist = Join-Path $root 'dist'
New-Item -ItemType Directory -Force $dist | Out-Null
$setup = Join-Path $dist 'CrimsonInstall-v0.7.0-x64-Setup.exe'
Copy-Item 'target/x86_64-pc-windows-gnu/release/crimsoninstall.exe' $setup -Force

$demoName = "$progName-v$progVer-x64-Setup.exe"
Copy-Item $setup (Join-Path $dist $demoName) -Force

$stage = Join-Path $env:TEMP 'crimsoninstall-portable'
if (Test-Path $stage) { Remove-Item $stage -Recurse -Force }
New-Item -ItemType Directory -Force $stage | Out-Null
foreach ($item in 'src','payload','assets','docs','scripts','examples','.github','installer.toml','license.txt','LICENSE','Cargo.toml','Cargo.lock','build.rs','README.md','FEATURES.md','CHANGELOG.md','QUALITY.md','AGENTS.md','.project-tier') {
    $srcPath = Join-Path $root $item
    if (Test-Path $srcPath) { Copy-Item $srcPath (Join-Path $stage $item) -Recurse -Force }
}
Copy-Item $setup (Join-Path $stage 'CrimsonInstall-v0.7.0-x64-Setup.exe') -Force
$zip = Join-Path $dist 'CrimsonInstall-v0.7.0-x64-Portable.zip'
if (Test-Path $zip) { Remove-Item $zip -Force }
Compress-Archive -Path (Join-Path $stage '*') -DestinationPath $zip

$sums = foreach ($f in 'CrimsonInstall-v0.7.0-x64-Setup.exe','CrimsonInstall-v0.7.0-x64-Portable.zip') {
    $h = (Get-FileHash (Join-Path $dist $f) -Algorithm SHA256).Hash.ToLower()
    "$h  $f"
}
$sums | Set-Content (Join-Path $dist 'SHA256SUMS.txt') -Encoding ascii
Write-Host 'Staged:'
Get-ChildItem $dist | ForEach-Object { Write-Host "  $($_.Name)  $($_.Length) bytes" }
