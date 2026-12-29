param(
    [string]$Script = "examples\gui_oo.ark",
    [string]$Exe = ".\target\debug\ark.exe"
)

$ErrorActionPreference = "Continue"
Add-Type -AssemblyName System.Drawing
Add-Type @"
using System;
using System.Runtime.InteropServices;
public class ArkOO {
    [DllImport("user32.dll", CharSet=CharSet.Unicode)]
    public static extern IntPtr FindWindow(string cls, string title);
    [DllImport("user32.dll")]
    public static extern bool GetClientRect(IntPtr h, out RECT r);
    [DllImport("user32.dll")]
    public static extern bool ClientToScreen(IntPtr h, ref POINT p);
    [DllImport("user32.dll")]
    public static extern bool SetWindowPos(IntPtr h, IntPtr after, int x, int y, int cx, int cy, uint flags);
    [DllImport("user32.dll")]
    public static extern bool SetForegroundWindow(IntPtr h);
    [DllImport("user32.dll")]
    public static extern bool SetCursorPos(int x, int y);
    [DllImport("user32.dll")]
    public static extern bool PostMessage(IntPtr h, uint msg, IntPtr wp, IntPtr lp);
    [DllImport("user32.dll")]
    public static extern bool IsWindow(IntPtr h);
    [StructLayout(LayoutKind.Sequential)]
    public struct RECT { public int Left, Top, Right, Bottom; }
    [StructLayout(LayoutKind.Sequential)]
    public struct POINT { public int X, Y; }
}
"@

function Capture([IntPtr]$h) {
    $cr = New-Object ArkOO+RECT
    [ArkOO]::GetClientRect($h, [ref]$cr) | Out-Null
    $p = New-Object ArkOO+POINT
    [ArkOO]::ClientToScreen($h, [ref]$p) | Out-Null
    Start-Sleep -Milliseconds 220
    $bmp = New-Object System.Drawing.Bitmap ($cr.Right - $cr.Left), ($cr.Bottom - $cr.Top)
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    $g.CopyFromScreen($p.X, $p.Y, 0, 0, $bmp.Size)
    $g.Dispose()
    return $bmp
}

function Click([IntPtr]$h, [int]$x, [int]$y) {
    $lp = [IntPtr](($y -shl 16) -bor ($x -band 0xFFFF))
    [ArkOO]::PostMessage($h, 0x0200, [IntPtr]0, $lp) | Out-Null
    Start-Sleep -Milliseconds 60
    [ArkOO]::PostMessage($h, 0x0201, [IntPtr]1, $lp) | Out-Null
    Start-Sleep -Milliseconds 60
    [ArkOO]::PostMessage($h, 0x0202, [IntPtr]0, $lp) | Out-Null
    Start-Sleep -Milliseconds 300
}

function DiffCount($a, $b, [int]$x, [int]$y, [int]$w, [int]$hh) {
    $count = 0
    for ($yy = $y; $yy -lt ($y + $hh); $yy += 2) {
        for ($xx = $x; $xx -lt ($x + $w); $xx += 2) {
            if ($a.GetPixel($xx, $yy).ToArgb() -ne $b.GetPixel($xx, $yy).ToArgb()) { $count++ }
        }
    }
    return $count
}

$fails = 0
$proc = Start-Process -FilePath $Exe -ArgumentList $Script -PassThru
$h = [IntPtr]::Zero
for ($i = 0; $i -lt 80; $i++) {
    Start-Sleep -Milliseconds 100
    $h = [ArkOO]::FindWindow("ArkGuiWindow", "AutoRustKey OO GUI")
    if ($h -ne [IntPtr]::Zero) { break }
}
if ($h -eq [IntPtr]::Zero) {
    Write-Host "FAIL OO GUI window did not appear (exited=$($proc.HasExited))"
    if (-not $proc.HasExited) { $proc | Stop-Process -Force }
    exit 1
}
Write-Host "PASS g := Gui(...) + g.Show() created the window"

[ArkOO]::SetForegroundWindow($h) | Out-Null
[ArkOO]::SetWindowPos($h, [IntPtr](-1), 0, 0, 0, 0, 0x0003) | Out-Null
[ArkOO]::SetCursorPos(0, 0) | Out-Null
Start-Sleep -Milliseconds 350
# Warm-up capture: make sure the first real one sees a painted frame.
(Capture $h).Dispose()

$before = Capture $h
Click $h 99 146                     # Saludar
$afterHello = Capture $h
$diff = DiffCount $before $afterHello 20 186 440 44
$valueOk = [IntPtr]::Zero
for ($i = 0; $i -lt 30; $i++) {
    $valueOk = [ArkOO]::FindWindow("ArkGuiWindow", "value-ok")
    if ($valueOk -ne [IntPtr]::Zero) { break }
    Start-Sleep -Milliseconds 100
}
if ($diff -gt 30 -and $valueOk -ne [IntPtr]::Zero) {
    Write-Host "PASS ctrl.OnEvent + ctrl.Value + lbl.SetText worked ($diff px)"
} else {
    Write-Host "FAIL Saludar handler (diff=$diff titleFound=$($valueOk -ne [IntPtr]::Zero))"
    $fails++
}

Click $h 265 146                    # Enviar -> g.Submit()
$afterSubmit = Capture $h
$diff2 = DiffCount $afterHello $afterSubmit 20 186 440 44
$submitOk = [IntPtr]::Zero
for ($i = 0; $i -lt 30; $i++) {
    $submitOk = [ArkOO]::FindWindow("ArkGuiWindow", "submit-ok")
    if ($submitOk -ne [IntPtr]::Zero) { break }
    Start-Sleep -Milliseconds 100
}
if ($diff2 -gt 30 -and $submitOk -ne [IntPtr]::Zero) {
    Write-Host "PASS g.Submit() returned the right values ($diff2 px)"
} else {
    Write-Host "FAIL Enviar handler (diff=$diff2 titleFound=$($submitOk -ne [IntPtr]::Zero))"
    $fails++
}

if ([ArkOO]::IsWindow($h)) { Write-Host "PASS window still alive while g.Wait() runs" }
else { Write-Host "FAIL window closed unexpectedly"; $fails++ }

$before.Dispose(); $afterHello.Dispose(); $afterSubmit.Dispose()
if (-not $proc.HasExited) { $proc | Stop-Process -Force }
if ($fails -eq 0) { Write-Host "all checks passed"; exit 0 }
Write-Host "$fails check(s) failed"; exit 1
