# CrimsonInstall field verification - post-condition checker.
#
# Run on a real Windows PC AFTER manually following docs/FIELD_VERIFICATION.md
# (install with the GUI in the scope under test). This script checks the
# post-conditions an install should have produced, then - only with
# -Uninstall - runs the uninstaller and scans for residue. Every check is
# logged PASS/FAIL-style to a log file (default: Desktop\crimson-verify.log).
#
# Pass -Installer <path to the Setup exe under test> (the SampleApp demo or
# a packed project exe) and the post-condition core comes from the
# installer's own built-in `--verify` command (files + CRC against the
# embedded payload, uninstall registry key, Run entry, associations,
# shortcuts). The script keeps the checks --verify cannot do: shortcut
# target resolution, the uninstall shortcut, extra shortcuts, context
# verbs, and the -Uninstall residue scan. Without -Installer the script
# falls back to its own manual checks (as before v0.8.0).
#
# Usage:
#   powershell -ExecutionPolicy Bypass -File scripts\field-verify.ps1 `
#       -Program SampleApp -Scope user -Installer dist\CrimsonInstall-v<ver>-x64-Setup.exe
#   ... -Uninstall   # also run the uninstaller and scan for residue
#
# Runs 7-10 of docs/FIELD_VERIFICATION.md can be automated with -Runs:
#   ... -Runs 7 -OldInstaller v1-Setup.exe -NewInstaller v2-Setup.exe
#   ... -Runs 8 -Components docs          # installer built from a [[component]] project
#   ... -Runs 9                           # installer built from a [[task]] project
#   ... -Runs 10 -UpdateManifest https://host/m.json
#   ... -Runs 7,8,9,10                    # or 'all'
#
# Asset naming and the verify-then-report discipline follow the patterns in
# SEAN's DevTools library (docs/08-packaging-seanpak.md,
# docs/09-release-and-verification.md).

param(
    [Parameter(Mandatory = $true)][string]$Program,
    [ValidateSet('user', 'system')][string]$Scope = 'user',
    [string]$InstallDir = '',
    [string]$Installer = '',
    [switch]$Uninstall,
    [string]$LogFile = (Join-Path ([Environment]::GetFolderPath('Desktop')) 'crimson-verify.log'),
    # --- runs 7-10 automation (docs/FIELD_VERIFICATION.md) ---
    [string]$Runs = '',
    [string]$OldInstaller = '',
    [string]$NewInstaller = '',
    [int]$KillAfterMs = 500,
    [string]$Components = '',
    [string]$UpdateManifest = '',
    [string]$ScratchDir = ''
)

function RunEnabled([int]$N) {
    if ($Runs -eq 'all') { return $true }
    return ($Runs -split ',') -contains [string]$N
}

function New-Scratch([string]$Tag) {
    if ($ScratchDir) {
        $d = Join-Path $ScratchDir $Tag
    } else {
        $d = Join-Path ([System.IO.Path]::GetTempPath()) "crimson-verify-$Tag-$(Get-Random)"
    }
    New-Item -ItemType Directory -Path $d -Force | Out-Null
    return $d
}

function Get-DirHashes([string]$Dir) {
    $h = @{}
    Get-ChildItem $Dir -Recurse -File | ForEach-Object {
        $h[$_.FullName.Substring($Dir.Length).TrimStart('\', '/')] = (Get-FileHash $_.FullName -Algorithm SHA256).Hash
    }
    return $h
}

$results = New-Object System.Collections.Generic.List[string]
function Check([string]$Name, [bool]$Ok, [string]$Detail = '') {
    $line = '{0}  {1}{2}' -f $(if ($Ok) { 'PASS' } else { 'FAIL' }), $Name, $(if ($Detail) { " - $Detail" } else { '' })
    $results.Add($line)
    Write-Host $line
}

if (-not $InstallDir) {
    $InstallDir = if ($Scope -eq 'user') {
        Join-Path $env:LOCALAPPDATA "Programs\$Program"
    } else {
        Join-Path $env:ProgramFiles $Program
    }
}

"=== CrimsonInstall field verification - $Program ($Scope) - $(Get-Date -Format s) ===" |
    Out-File $LogFile -Encoding utf8

# --- Core post-conditions --------------------------------------------------
# With -Installer: the built-in --verify does this phase (its JSON output is
# one check per entry). Without it: the manual checks further below.
$json = $null
$verifyRan = $false
if ($Installer) {
    if (-not (Test-Path $Installer)) {
        Check 'installer --verify ran' $false "installer not found: $Installer"
    } else {
        $out = & $Installer --verify --dir $InstallDir --json
        $parsed = $null
        try { $parsed = ($out -join "`n") | ConvertFrom-Json } catch { }
        if ($null -eq $parsed -or -not $parsed.checks) {
            Check 'installer --verify ran' $false 'no JSON report on stdout'
        } else {
            $verifyRan = $true
            foreach ($c in $parsed.checks) {
                $mark = if ($c.skipped) { 'SKIP' } elseif ($c.ok) { 'PASS' } else { 'FAIL' }
                $line = '{0}  [{1}] {2}' -f $mark, $c.name, $c.detail
                $results.Add($line)
                Write-Host $line
            }
            Check '--verify summary' ($parsed.failed -eq 0) "$($parsed.passed) passed, $($parsed.failed) failed, $($parsed.skipped) skipped"
        }
    }
}

if (-not $verifyRan) {
    # Manual fallback: existence-level checks only (no CRC), as in
    # versions before the built-in --verify existed.
    Check 'install dir exists' (Test-Path $InstallDir) $InstallDir
    $jsonPath = Join-Path $InstallDir 'install.json'
    Check 'install.json exists' (Test-Path $jsonPath)
    if (Test-Path $jsonPath) {
        try { $json = Get-Content $jsonPath -Raw | ConvertFrom-Json } catch { }
        Check 'install.json parses' ($null -ne $json)
    }
    if ($json) {
        Check 'install.json program matches' ($json.program_name -eq $Program) $json.program_name
        Check 'install.json scope matches' ($json.scope -eq $Scope) $json.scope
        foreach ($f in $json.files) {
            Check "payload file present: $f" (Test-Path (Join-Path $InstallDir $f))
        }
    }
    Check 'Uninstall.exe present' (Test-Path (Join-Path $InstallDir 'Uninstall.exe'))

    $root = if ($Scope -eq 'user') { 'HKCU:' } else { 'HKLM:' }
    $uninstKey = "$root\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\$Program"
    Check 'Apps & Features key exists' (Test-Path $uninstKey)
    if (Test-Path $uninstKey) {
        $props = Get-ItemProperty $uninstKey
        Check 'Apps & Features DisplayName' ($props.DisplayName -eq $Program)
        Check 'UninstallString points at Uninstall.exe' ($props.UninstallString -like '*Uninstall.exe*') $props.UninstallString
    }
    if ($json -and $json.autostart) {
        $run = Get-ItemProperty 'HKCU:\SOFTWARE\Microsoft\Windows\CurrentVersion\Run' -ErrorAction SilentlyContinue
        Check 'Run autostart value present' ($null -ne $run.$Program) $run.$Program
    }
}

# install.json is read here in both modes: the script-only checks below
# (uninstall shortcut, extra shortcuts, verbs) key off the record.
$jsonPath = Join-Path $InstallDir 'install.json'
if (-not $json -and (Test-Path $jsonPath)) {
    try { $json = Get-Content $jsonPath -Raw | ConvertFrom-Json } catch { }
}

# --- Shortcuts (script-only: --verify does not resolve .lnk targets) -------
function Test-Shortcut([string]$Path, [string]$Name) {
    Check "shortcut exists: $Name" (Test-Path $Path) $Path
    if (Test-Path $Path) {
        $sh = New-Object -ComObject WScript.Shell
        $lnk = $sh.CreateShortcut($Path)
        Check "shortcut target resolves: $Name" (Test-Path $lnk.TargetPath) $lnk.TargetPath
    }
}
$startMenu = if ($Scope -eq 'user') {
    Join-Path $env:APPDATA 'Microsoft\Windows\Start Menu\Programs'
} else {
    Join-Path $env:ProgramData 'Microsoft\Windows\Start Menu\Programs'
}
if (-not $json -or $json.start_menu_shortcut) {
    Test-Shortcut (Join-Path $startMenu "$Program.lnk") 'Start Menu'
    Test-Shortcut (Join-Path $startMenu "Uninstall $Program.lnk") 'Start Menu uninstall'
}
if (-not $json -or $json.desktop_shortcut) {
    $desktop = [Environment]::GetFolderPath('Desktop')
    Test-Shortcut (Join-Path $desktop "$Program.lnk") 'Desktop'
}
if ($json -and $json.extra_shortcuts) {
    foreach ($x in $json.extra_shortcuts) {
        if ($x.start_menu) { Test-Shortcut (Join-Path $startMenu "$($x.name).lnk") "extra: $($x.name)" }
    }
}

# --- Context verbs (script-only: --verify does not check verbs) ------------
# Note: whether the file actually OPENS with the program by default also
# depends on the user's UserChoice (hash-protected; the installer cannot
# set it) - see docs/FIELD_VERIFICATION.md Run 5 for the manual Open With
# check.
if ($json -and $json.associations) {
    $root = if ($Scope -eq 'user') { 'HKCU:' } else { 'HKLM:' }
    foreach ($a in $json.associations) {
        $pidKey = "$root\SOFTWARE\Classes\$($a.prog_id)"
        if (-not $verifyRan) {
            $extKey = "$root\SOFTWARE\Classes\$($a.extension)"
            $extItem = Get-Item $extKey -ErrorAction SilentlyContinue
            $cur = if ($extItem) { $extItem.GetValue('') } else { $null }
            Check "association default: $($a.extension)" ($cur -eq $a.prog_id) "$cur"
            $owp = Get-ItemProperty "$extKey\OpenWithProgids" -ErrorAction SilentlyContinue
            Check "association OpenWithProgids: $($a.extension)" ($null -ne $owp -and $null -ne $owp.$($a.prog_id))
            Check "association ProgId exists: $($a.prog_id)" (Test-Path $pidKey)
            $cmd = Get-ItemProperty "$pidKey\shell\open\command" -ErrorAction SilentlyContinue
            Check "association open command: $($a.prog_id)" ($null -ne $cmd -and $cmd.'(default)' -like "*$InstallDir*") $cmd.'(default)'
        } else {
            Check "association ProgId exists: $($a.prog_id)" (Test-Path $pidKey)
        }
        if ($a.verbs) {
            foreach ($v in $a.verbs) {
                $verbKey = "$pidKey\shell\$($v.name)"
                Check "verb exists: $($v.name) ($($a.extension))" (Test-Path $verbKey)
                $vcmd = Get-ItemProperty "$verbKey\command" -ErrorAction SilentlyContinue
                Check "verb command: $($v.name)" ($null -ne $vcmd -and $vcmd.'(default)' -like "*$InstallDir*") $vcmd.'(default)'
                if ($v.was_default) {
                    $shellItem = Get-Item "$pidKey\shell" -ErrorAction SilentlyContinue
                    $curShell = if ($shellItem) { $shellItem.GetValue('') } else { $null }
                    Check "verb is shell default: $($v.name)" ($curShell -eq $v.name) "$curShell"
                }
            }
        }
    }
}

# --- Runs 7-10 automation (docs/FIELD_VERIFICATION.md) ---------------------
# Each run does its own scratch install so the main install under test is
# untouched.

# Run 7 - failed upgrade restores the old version: install v1 into a
# scratch dir, snapshot file hashes, start the v2 upgrade and kill it
# mid-run (simulates Cancel/crash during extraction), then require the
# v1 files back byte-identical and --verify green.
if (RunEnabled 7) {
    if (-not $OldInstaller -or -not $NewInstaller) {
        Check 'run 7 setup' $false 'needs -OldInstaller and -NewInstaller'
    } elseif (-not (Test-Path $OldInstaller) -or -not (Test-Path $NewInstaller)) {
        Check 'run 7 setup' $false 'old/new installer exe not found'
    } else {
        $scratch = New-Scratch 'run7'
        $r1 = & $OldInstaller --install --silent --dir $scratch 2>&1
        Check 'run 7: v1 installs into scratch' ($LASTEXITCODE -eq 0) ($r1 -join ' ')
        $before = Get-DirHashes $scratch
        $p = Start-Process $NewInstaller -ArgumentList '--install', '--silent', '--dir', $scratch -PassThru
        Start-Sleep -Milliseconds $KillAfterMs
        if (-not $p.HasExited) { Stop-Process -Id $p.Id -Force -ErrorAction SilentlyContinue }
        Start-Sleep -Milliseconds 500
        $after = Get-DirHashes $scratch
        $same = $true
        foreach ($k in $before.Keys) {
            if ($after[$k] -ne $before[$k]) { $same = $false }
        }
        Check 'run 7: failed upgrade restores v1 files byte-identical' $same "$($before.Count) files compared"
        $vout = & $OldInstaller --verify --dir $scratch --json 2>&1
        $vparsed = $null
        try { $vparsed = ($vout -join "`n") | ConvertFrom-Json } catch { }
        Check 'run 7: --verify passes against the old install' ($null -ne $vparsed -and $vparsed.failed -eq 0) "$($vout -join ' ')"
        & $OldInstaller --uninstall --silent --dir $scratch | Out-Null
        Remove-Item $scratch -Recurse -Force -ErrorAction SilentlyContinue
    }
}

# Run 8 - components: fresh scratch install with an explicit selection;
# install.json must record exactly those components and --verify must pass.
if (RunEnabled 8) {
    if (-not $Installer -or -not (Test-Path $Installer)) {
        Check 'run 8 setup' $false 'needs -Installer (a build from a [[component]] project)'
    } elseif (-not $Components) {
        Check 'run 8: install.json records a components list' ($null -ne $json -and $null -ne $json.components)
    } else {
        $scratch = New-Scratch 'run8'
        $r = & $Installer --install --silent --dir $scratch --components $Components 2>&1
        Check 'run 8: install with --components succeeds' ($LASTEXITCODE -eq 0) ($r -join ' ')
        $j8 = $null
        try { $j8 = Get-Content (Join-Path $scratch 'install.json') -Raw | ConvertFrom-Json } catch { }
        $want = $Components -split ',' | ForEach-Object { $_.Trim() } | Sort-Object
        $got = @($j8.components) | Sort-Object
        Check 'run 8: install.json components match the selection' (($want -join ',') -eq ($got -join ',')) "want [$($want -join ',')] got [$($got -join ',')]"
        $vout = & $Installer --verify --dir $scratch --json 2>&1
        $vparsed = $null
        try { $vparsed = ($vout -join "`n") | ConvertFrom-Json } catch { }
        Check 'run 8: --verify passes' ($null -ne $vparsed -and $vparsed.failed -eq 0) "$($vout -join ' ')"
        & $Installer --uninstall --silent --dir $scratch | Out-Null
        Remove-Item $scratch -Recurse -Force -ErrorAction SilentlyContinue
    }
}

# Run 9 - task phases and verbs: scratch install with the log copied into
# the install dir; the log must show pre_install/post_install task lines.
if (RunEnabled 9) {
    if (-not $Installer -or -not (Test-Path $Installer)) {
        Check 'run 9 setup' $false 'needs -Installer (a build from a [[task]] project)'
    } else {
        $scratch = New-Scratch 'run9'
        $r = & $Installer --install --silent --dir $scratch --log-to-install-dir 2>&1
        Check 'run 9: install succeeds' ($LASTEXITCODE -eq 0) ($r -join ' ')
        $logPath = Join-Path $scratch 'install.log'
        $logText = if (Test-Path $logPath) { Get-Content $logPath -Raw } else { '' }
        Check 'run 9: session log shows task phases' ($logText -match 'pre_install' -and $logText -match 'post_install') $logPath
        & $Installer --uninstall --silent --dir $scratch | Out-Null
        Remove-Item $scratch -Recurse -Force -ErrorAction SilentlyContinue
    }
}

# Run 10 - update channel: --check-only against the supplied HTTPS
# manifest must run clean, and a plain-http manifest must be refused
# before any network I/O.
if (RunEnabled 10) {
    if (-not $Installer -or -not (Test-Path $Installer)) {
        Check 'run 10 setup' $false 'needs -Installer'
    } elseif (-not $UpdateManifest) {
        Check 'run 10 setup' $false 'needs -UpdateManifest <https-url>'
    } else {
        $uout = & $Installer update --manifest $UpdateManifest --check-only 2>&1
        Check 'run 10: update --check-only runs against HTTPS manifest' ($LASTEXITCODE -eq 0 -and ($uout -join ' ').Length -gt 0) ($uout -join ' ')
        $hout = & $Installer update --manifest 'http://127.0.0.1/m.json' --check-only 2>&1
        Check 'run 10: plain-http manifest refused' ($LASTEXITCODE -ne 0) ($hout -join ' ')
    }
}

# --- Uninstall + residual scan ---------------------------------------------
if ($Uninstall) {
    $un = Join-Path $InstallDir 'Uninstall.exe'
    if (Test-Path $un) {
        Start-Process $un -ArgumentList '--uninstall', '--silent' -Wait
        Start-Sleep -Seconds 2
        $root = if ($Scope -eq 'user') { 'HKCU:' } else { 'HKLM:' }
        $uninstKey = "$root\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\$Program"
        Check 'install dir removed' (-not (Test-Path $InstallDir)) $InstallDir
        Check 'Apps & Features key removed' (-not (Test-Path $uninstKey))
        if (-not $json -or $json.start_menu_shortcut) {
            Check 'Start Menu shortcut removed' (-not (Test-Path (Join-Path $startMenu "$Program.lnk")))
        }
        if ($json -and $json.autostart) {
            $run = Get-ItemProperty 'HKCU:\SOFTWARE\Microsoft\Windows\CurrentVersion\Run' -ErrorAction SilentlyContinue
            Check 'Run autostart value removed' ($null -eq $run.$Program)
        }
        if ($json -and $json.associations) {
            foreach ($a in $json.associations) {
                $extKey = "$root\SOFTWARE\Classes\$($a.extension)"
                $pidKey = "$root\SOFTWARE\Classes\$($a.prog_id)"
                $owp = Get-ItemProperty "$extKey\OpenWithProgids" -ErrorAction SilentlyContinue
                Check "association OpenWithProgids removed: $($a.extension)" ($null -eq $owp -or $null -eq $owp.$($a.prog_id))
                if ($a.created_progid) {
                    Check "association ProgId removed: $($a.prog_id)" (-not (Test-Path $pidKey))
                }
                $extItem = Get-Item $extKey -ErrorAction SilentlyContinue
                $cur = if ($extItem) { $extItem.GetValue('') } else { $null }
                if ($a.previous_default) {
                    Check "association default restored: $($a.extension)" ($cur -eq $a.previous_default) "$cur"
                } else {
                    Check "association default removed: $($a.extension)" ($cur -ne $a.prog_id) "$cur"
                }
                # Verb cleanup only leaves traces when the ProgId
                # survived (pre-existing); a created ProgId takes its
                # verbs with it, which the check above already covers.
                if ($a.verbs -and -not $a.created_progid) {
                    foreach ($v in $a.verbs) {
                        Check "verb removed: $($v.name) ($($a.extension))" (-not (Test-Path "$pidKey\shell\$($v.name)"))
                        if ($v.was_default) {
                            $shellItem = Get-Item "$pidKey\shell" -ErrorAction SilentlyContinue
                            $curShell = if ($shellItem) { $shellItem.GetValue('') } else { $null }
                            if ($a.previous_shell_default) {
                                Check "shell default restored: $($a.prog_id)" ($curShell -eq $a.previous_shell_default) "$curShell"
                            } else {
                                Check "shell default removed: $($a.prog_id)" ($curShell -ne $v.name) "$curShell"
                            }
                        }
                    }
                }
            }
        }
        $leftover = Get-ChildItem (Split-Path $InstallDir) -ErrorAction SilentlyContinue |
            Where-Object { $_.Name -like "*$Program*" }
        Check 'no sibling residue' ($null -eq $leftover)
        Write-Host 'NOTE: Uninstall.exe schedules its own deletion at reboot (MoveFileEx);'
        Write-Host '      if the install dir still holds only Uninstall.exe, reboot and re-check.'
    } else {
        Check 'uninstaller runnable' $false 'Uninstall.exe missing'
    }
}

$results | Out-File $LogFile -Append -Encoding utf8
"Log written to $LogFile"
