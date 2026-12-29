# tools\shot_window.ps1
#
# Captura la ventana de un script ARK en ejecucion, sin tocar el raton.
# Sirve para revisar el aspecto de un demo sin abrirlo a mano.
#
#   powershell -ExecutionPolicy Bypass -File tools\shot_window.ps1 `
#       -Script examples\demos\1_showcase.ark -Title "ARK - Showcase"
#
# Deja el PNG en target\<nombre del script>.png. Exit 0 si capturo algo.
#
# La ventana se busca por clase `ArkGuiWindow` + titulo exacto (EnumWindows):
# FindWindow($null, ...) desde PowerShell no vale porque $null se convierte en
# cadena vacia y no coincide con nada.

param(
    [Parameter(Mandatory = $true)][string]$Script,
    [Parameter(Mandatory = $true)][string]$Title,
    [string]$Exe = "",
    [string]$Out = "",
    [int]$WaitMs = 12000
)

$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
if ([string]::IsNullOrEmpty($Exe)) { $Exe = Join-Path $root "target\debug\ark.exe" }
if ([string]::IsNullOrEmpty($Out)) {
    $base = [System.IO.Path]::GetFileNameWithoutExtension($Script)
    $Out = Join-Path $root "target\$base.png"
}
if (-not (Test-Path $Exe)) { Write-Output "FALTA el binario: $Exe"; exit 2 }

Add-Type -AssemblyName System.Drawing
Add-Type @"
using System;
using System.Text;
using System.Runtime.InteropServices;
public class ArkShot {
    public delegate bool EnumProc(IntPtr h, IntPtr p);
    [DllImport("user32.dll")] public static extern bool EnumWindows(EnumProc cb, IntPtr p);
    [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern int GetWindowTextW(IntPtr h, StringBuilder s, int n);
    [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern int GetClassNameW(IntPtr h, StringBuilder s, int n);
    [DllImport("user32.dll")] public static extern bool GetClientRect(IntPtr h, out RECT r);
    [DllImport("user32.dll")] public static extern bool ClientToScreen(IntPtr h, ref POINT p);
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
    [DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr h, IntPtr after, int x, int y, int cx, int cy, uint flags);
    [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
    [StructLayout(LayoutKind.Sequential)] public struct RECT { public int Left, Top, Right, Bottom; }
    [StructLayout(LayoutKind.Sequential)] public struct POINT { public int X, Y; }
}
"@

function Find-Window([string]$wanted) {
    $script:hallada = [IntPtr]::Zero
    $cb = [ArkShot+EnumProc] {
        param($h, $p)
        $cls = New-Object System.Text.StringBuilder 256
        [ArkShot]::GetClassNameW($h, $cls, 256) | Out-Null
        if ($cls.ToString() -eq "ArkGuiWindow") {
            $t = New-Object System.Text.StringBuilder 512
            [ArkShot]::GetWindowTextW($h, $t, 512) | Out-Null
            if ($t.ToString() -eq $wanted) { $script:hallada = $h; return $false }
        }
        return $true
    }
    [ArkShot]::EnumWindows($cb, [IntPtr]::Zero) | Out-Null
    return $script:hallada
}

$psi = New-Object System.Diagnostics.ProcessStartInfo
$psi.FileName = (Resolve-Path $Exe).Path
$psi.Arguments = "--no-dialog `"$((Resolve-Path $Script).Path)`""
$psi.WorkingDirectory = $root
$psi.UseShellExecute = $false
$psi.CreateNoWindow = $true
$psi.RedirectStandardOutput = $true
$psi.RedirectStandardError = $true
$proc = [System.Diagnostics.Process]::Start($psi)

$h = [IntPtr]::Zero
for ($i = 0; $i -lt [int]($WaitMs / 100); $i++) {
    Start-Sleep -Milliseconds 100
    if ($proc.HasExited) { break }
    $h = Find-Window $Title
    if ($h -ne [IntPtr]::Zero) { break }
}
if ($h -eq [IntPtr]::Zero) {
    $err = ""
    try { $err = $proc.StandardError.ReadToEnd() } catch { }
    try { $proc.Kill() } catch { }
    Write-Output "FALLO: no aparecio la ventana '$Title'"
    if ($err.Trim() -ne "") { Write-Output $err.Trim() }
    exit 1
}

[ArkShot]::SetForegroundWindow($h) | Out-Null
[ArkShot]::SetWindowPos($h, [IntPtr](-1), 0, 0, 0, 0, 0x0003) | Out-Null
[ArkShot]::SetCursorPos(0, 0) | Out-Null
Start-Sleep -Milliseconds 400

$rc = New-Object ArkShot+RECT
[ArkShot]::GetClientRect($h, [ref]$rc) | Out-Null
$cw = $rc.Right - $rc.Left
$ch = $rc.Bottom - $rc.Top
$pt = New-Object ArkShot+POINT
[ArkShot]::ClientToScreen($h, [ref]$pt) | Out-Null

$bmp = New-Object System.Drawing.Bitmap $cw, $ch
$g = [System.Drawing.Graphics]::FromImage($bmp)
$g.CopyFromScreen($pt.X, $pt.Y, 0, 0, $bmp.Size)
$g.Dispose()
$bmp.Save($Out, [System.Drawing.Imaging.ImageFormat]::Png)
$bmp.Dispose()

try { $proc.Kill() } catch { }
Write-Output "OK: $cw x $ch -> $Out"
exit 0
