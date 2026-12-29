param(
    [string]$Script,
    [int]$Vk = 0x42,
    [switch]$Ctrl,
    [switch]$Alt,
    [string]$Expected = "",
    [int]$ThenVk = 0,
    [switch]$ExpectEmpty,
    [int]$Seconds = 8
)
# End-to-end check for hotkeys: press the chord, dump what the text box got.
if (-not $Script) { $Script = "examples\flowtest.ahk" }
if (-not $Expected -and -not $ExpectEmpty) { $Expected = "threewwll" }
if (-not $Ctrl -and -not $Alt) { $Ctrl = $true; $Alt = $true }

$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
$out = Join-Path $env:TEMP "ark_hotkeytest.txt"
Remove-Item $out -ErrorAction SilentlyContinue

Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;
public static class KeySend {
    [StructLayout(LayoutKind.Sequential)]
    public struct KEYBDINPUT { public ushort wVk; public ushort wScan; public uint dwFlags; public uint time; public UIntPtr dwExtraInfo; }
    [StructLayout(LayoutKind.Explicit, Size = 40)]
    public struct INPUT { [FieldOffset(0)] public uint type; [FieldOffset(8)] public KEYBDINPUT ki; }
    [DllImport("user32.dll", SetLastError = true)]
    public static extern uint SendInput(uint n, INPUT[] inputs, int size);
    public static uint Key(ushort vk, bool up) {
        INPUT[] a = new INPUT[1];
        a[0].type = 1; a[0].ki.wVk = vk;
        if (up) a[0].ki.dwFlags = 2;
        return SendInput(1, a, Marshal.SizeOf(typeof(INPUT)));
    }
}
"@

$ark = Start-Process -FilePath (Join-Path $root "target\debug\ark.exe") `
    -ArgumentList $Script -WorkingDirectory $root -WindowStyle Minimized -PassThru
Start-Sleep -Milliseconds 1500

$box = Start-Process -FilePath "powershell" `
    -ArgumentList "-NoProfile", "-ExecutionPolicy", "Bypass", "-File", (Join-Path $PSScriptRoot "typetest.ps1"), "-OutFile", $out, "-Seconds", $Seconds `
    -PassThru
Start-Sleep -Milliseconds 2000

$mods = @()
if ($Ctrl) { $mods += 0xA2 }
if ($Alt) { $mods += 0xA4 }
foreach ($m in $mods) { [void][KeySend]::Key($m, $false) }
Start-Sleep -Milliseconds 40
[void][KeySend]::Key([uint16]$Vk, $false)
Start-Sleep -Milliseconds 40
[void][KeySend]::Key([uint16]$Vk, $true)
foreach ($m in $mods) { [void][KeySend]::Key($m, $true) }

if ($ThenVk) {
    Start-Sleep -Milliseconds 400
    foreach ($m in $mods) { [void][KeySend]::Key($m, $false) }
    Start-Sleep -Milliseconds 40
    [void][KeySend]::Key([uint16]$ThenVk, $false)
    Start-Sleep -Milliseconds 40
    [void][KeySend]::Key([uint16]$ThenVk, $true)
    foreach ($m in $mods) { [void][KeySend]::Key($m, $true) }
}

$box.WaitForExit(($Seconds + 10) * 1000) | Out-Null
Start-Sleep -Milliseconds 500
if (-not $ark.HasExited) { Stop-Process -Id $ark.Id -Force }

if (Test-Path $out) {
    $content = Get-Content -Path $out -Raw
    Write-Output "landed  : '$content'"
    if ($ExpectEmpty) {
        Write-Output "expected: (nothing)"
        Write-Output $(if (-not $content) { "PASS" } else { "FAIL" })
    } else {
        Write-Output "expected: '$Expected'"
        Write-Output $(if ($content -eq $Expected) { "PASS" } else { "FAIL" })
    }
} else {
    Write-Output "no output file: the text box never ran"
}
