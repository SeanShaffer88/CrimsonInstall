param(
    [Parameter(Mandatory)][string]$Path,
    [Parameter(Mandatory)][ValidateSet('x64','arm64')][string]$Machine
)
$ErrorActionPreference = 'Stop'
$file = (Resolve-Path -LiteralPath $Path).Path
$reader = [IO.BinaryReader]::new([IO.File]::OpenRead($file))
try {
    if ($reader.ReadUInt16() -ne 0x5a4d) { throw "Not a Windows executable: $file" }
    $reader.BaseStream.Position = 0x3c
    $reader.BaseStream.Position = $reader.ReadInt32()
    if ($reader.ReadUInt32() -ne 0x4550) { throw "Bad Windows executable header: $file" }
    $actual = $reader.ReadUInt16()
    $expected = @{ x64 = 0x8664; arm64 = 0xaa64 }[$Machine]
    if ($actual -ne $expected) { throw "Wrong architecture for $file (0x$($actual.ToString('x4')))" }
} finally {
    $reader.Dispose()
}

if (-not ('SetupResourceCheck' -as [type])) {
    Add-Type @'
using System;
using System.Runtime.InteropServices;

public static class SetupResourceCheck {
    [DllImport("kernel32.dll", CharSet=CharSet.Unicode, SetLastError=true)]
    public static extern IntPtr LoadLibraryEx(string path, IntPtr file, uint flags);
    [DllImport("kernel32.dll")]
    public static extern bool FreeLibrary(IntPtr module);
    [DllImport("kernel32.dll", CharSet=CharSet.Unicode)]
    public static extern IntPtr FindResource(IntPtr module, IntPtr name, IntPtr type);
    [DllImport("kernel32.dll")]
    public static extern IntPtr LoadResource(IntPtr module, IntPtr info);
    [DllImport("kernel32.dll")]
    public static extern IntPtr LockResource(IntPtr data);
    [DllImport("kernel32.dll")]
    public static extern int SizeofResource(IntPtr module, IntPtr info);
}
'@
}

# Map resources only; do not run the installer or load its imports.
$module = [SetupResourceCheck]::LoadLibraryEx($file, [IntPtr]::Zero, 0x02)
if ($module -eq [IntPtr]::Zero) { throw "Cannot map Setup resources: $file" }
try {
    foreach ($type in 14, 16, 24) {
        $info = [SetupResourceCheck]::FindResource($module, [IntPtr]1, [IntPtr]$type)
        if ($info -eq [IntPtr]::Zero) { throw "Missing required Setup resource $type in $file" }
        if ($type -eq 24) {
            $bytes = [byte[]]::new([SetupResourceCheck]::SizeofResource($module, $info))
            $data = [SetupResourceCheck]::LockResource([SetupResourceCheck]::LoadResource($module, $info))
            if ($data -eq [IntPtr]::Zero -or $bytes.Length -eq 0) { throw "Cannot read Setup manifest: $file" }
            [Runtime.InteropServices.Marshal]::Copy($data, $bytes, 0, $bytes.Length)
            if ([Text.Encoding]::UTF8.GetString($bytes) -notmatch '<dpiAwareness[^>]*>PerMonitorV2</dpiAwareness>') {
                throw "Setup manifest lacks Per-Monitor V2 display awareness: $file"
            }
        }
    }
} finally {
    [void][SetupResourceCheck]::FreeLibrary($module)
}
Write-Host "Verified $Machine Setup architecture, icon, version, and display manifest."
