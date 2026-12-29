param(
    [string]$Exe = ".\target\debug\ark.exe"
)

$ErrorActionPreference = "Continue"
Add-Type @"
using System;
using System.Runtime.InteropServices;
public class ArkInputBox {
    [DllImport("user32.dll", CharSet=CharSet.Unicode)]
    public static extern IntPtr FindWindow(string cls, string title);
    [DllImport("user32.dll")]
    public static extern bool PostMessage(IntPtr h, uint msg, IntPtr wp, IntPtr lp);
    [DllImport("user32.dll")]
    public static extern bool SetWindowPos(IntPtr h, IntPtr after, int x, int y, int cx, int cy, uint flags);
    [DllImport("user32.dll")]
    public static extern bool IsWindow(IntPtr h);
}
"@

function Wait-Window([string]$title, [int]$timeoutMs = 6000) {
    $deadline = (Get-Date).AddMilliseconds($timeoutMs)
    while ((Get-Date) -lt $deadline) {
        $h = [ArkInputBox]::FindWindow("ArkGuiWindow", $title)
        if ($h -ne [IntPtr]::Zero) { return $h }
        Start-Sleep -Milliseconds 60
    }
    return [IntPtr]::Zero
}

function Click([IntPtr]$h, [int]$x, [int]$y) {
    $lp = [IntPtr](($y -shl 16) -bor ($x -band 0xFFFF))
    [ArkInputBox]::PostMessage($h, 0x0200, [IntPtr]0, $lp) | Out-Null
    Start-Sleep -Milliseconds 60
    [ArkInputBox]::PostMessage($h, 0x0201, [IntPtr]1, $lp) | Out-Null
    Start-Sleep -Milliseconds 60
    [ArkInputBox]::PostMessage($h, 0x0202, [IntPtr]0, $lp) | Out-Null
    Start-Sleep -Milliseconds 200
}

function Type-Text([IntPtr]$h, [string]$text) {
    foreach ($ch in $text.ToCharArray()) {
        [ArkInputBox]::PostMessage($h, 0x0102, [IntPtr][int]$ch, [IntPtr]0) | Out-Null
        Start-Sleep -Milliseconds 20
    }
}

function Key([IntPtr]$h, [int]$vk) {
    [ArkInputBox]::PostMessage($h, 0x0100, [IntPtr]$vk, [IntPtr]0) | Out-Null
    Start-Sleep -Milliseconds 30
}

function Read-Result([string]$path) {
    if (-not (Test-Path $path)) { return $null }
    return [string](Get-Content $path -Raw) -replace "`r", "" -replace "`n", ""
}

$fails = 0
$dir = Join-Path $env:TEMP ("ark_inputbox_" + [guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Path $dir | Out-Null
$out1 = Join-Path $dir "ok.txt"
$out2 = Join-Path $dir "cancel.txt"
$script = Join-Path $dir "test.ark"

@"
r := InputBox("Escribe algo:", "Prueba InputBox", "", "inicial")
FileWrite r, "$out1"
r2 := InputBox("Otra vez:", "Prueba InputBox 2")
FileWrite r2, "$out2"
ExitApp
"@ | Set-Content -Path $script -Encoding UTF8

$proc = Start-Process -FilePath $Exe -ArgumentList "`"$script`"" -PassThru

# --- OK path: clear the default text, type, press Enter (submit) ---
$h = Wait-Window "Prueba InputBox"
if ($h -eq [IntPtr]::Zero) {
    Write-Host "FAIL input box did not appear"
    if (-not $proc.HasExited) { $proc | Stop-Process -Force }
    exit 1
}
[ArkInputBox]::SetWindowPos($h, [IntPtr](-1), 0, 0, 0, 0, 0x0003) | Out-Null
Start-Sleep -Milliseconds 150
for ($i = 0; $i -lt 7; $i++) { Key $h 0x08 }   # VK_BACK clears "inicial"
Type-Text $h "hola mundo"
Key $h 0x0D                                   # VK_RETURN submits
for ($i = 0; $i -lt 50 -and -not (Test-Path $out1); $i++) { Start-Sleep -Milliseconds 100 }
if (Test-Path $out1) {
    $got = Read-Result $out1
    if ($got -eq "hola mundo") { Write-Host "PASS Enter submitted typed text: $got" }
    else { Write-Host "FAIL submitted text: got '$got', expected 'hola mundo'"; $fails++ }
} else { Write-Host "FAIL result file was not written"; $fails++ }

# --- Cancel path: type then click Cancelar, expect empty string ---
$h = Wait-Window "Prueba InputBox 2"
if ($h -eq [IntPtr]::Zero) {
    Write-Host "FAIL second input box did not appear"
    $fails++
} else {
    [ArkInputBox]::SetWindowPos($h, [IntPtr](-1), 0, 0, 0, 0, 0x0003) | Out-Null
    Type-Text $h "descartado"
    Click $h 360 130                            # Cancelar button
    for ($i = 0; $i -lt 50 -and -not (Test-Path $out2); $i++) { Start-Sleep -Milliseconds 100 }
    if (Test-Path $out2) {
        $got = Read-Result $out2
        if ($got -eq "") { Write-Host "PASS Cancel returned an empty string" }
        else { Write-Host "FAIL cancel returned '$got'"; $fails++ }
    } else { Write-Host "FAIL cancel result file was not written"; $fails++ }
}

if (-not $proc.HasExited) { $proc | Stop-Process -Force }
Remove-Item $dir -Recurse -Force
if ($fails -eq 0) { Write-Host "all checks passed"; exit 0 }
Write-Host "$fails check(s) failed"; exit 1
