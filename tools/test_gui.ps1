param(
    [string]$Script = "examples\guitest.ark",
    [string]$Exe = ".\target\debug\ark.exe",
    [string]$OutDir = "$env:TEMP"
)

$ErrorActionPreference = "Continue"
Add-Type -AssemblyName System.Drawing
Add-Type @"
using System;
using System.Runtime.InteropServices;
using System.Text;
public class ArkTest {
    [DllImport("user32.dll", CharSet=CharSet.Unicode)]
    public static extern IntPtr FindWindow(string cls, string title);
    [DllImport("user32.dll")]
    public static extern bool GetClientRect(IntPtr h, out RECT r);
    [DllImport("user32.dll")]
    public static extern bool ClientToScreen(IntPtr h, ref POINT p);
    [DllImport("user32.dll")]
    public static extern bool SetForegroundWindow(IntPtr h);
    [DllImport("user32.dll")]
    public static extern bool SetWindowPos(IntPtr h, IntPtr after, int x, int y, int cx, int cy, uint flags);
    [DllImport("user32.dll")]
    public static extern bool SetCursorPos(int x, int y);
    [DllImport("user32.dll")]
    public static extern void keybd_event(byte bVk, byte bScan, uint dwFlags, UIntPtr dwExtraInfo);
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

function Hex($c) { "#{0:X2}{1:X2}{2:X2}" -f $c.R, $c.G, $c.B }

function Capture([IntPtr]$h, [string]$name) {
    $cr = New-Object ArkTest+RECT
    [ArkTest]::GetClientRect($h, [ref]$cr) | Out-Null
    $cw = $cr.Right - $cr.Left; $ch = $cr.Bottom - $cr.Top
    $p = New-Object ArkTest+POINT; $p.X = 0; $p.Y = 0
    [ArkTest]::ClientToScreen($h, [ref]$p) | Out-Null
    Start-Sleep -Milliseconds 220
    $bmp = New-Object System.Drawing.Bitmap $cw, $ch
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    $g.CopyFromScreen($p.X, $p.Y, 0, 0, $bmp.Size)
    $g.Dispose()
    $bmp.Save((Join-Path $OutDir $name), [System.Drawing.Imaging.ImageFormat]::Png)
    return $bmp
}

function Px($bmp, [int]$x, [int]$y) {
    $x = [Math]::Min([Math]::Max($x, 0), $bmp.Width - 1)
    $y = [Math]::Min([Math]::Max($y, 0), $bmp.Height - 1)
    return Hex $bmp.GetPixel($x, $y)
}

function Click([IntPtr]$h, [int]$x, [int]$y) {
    $lp = [IntPtr](($y -shl 16) -bor ($x -band 0xFFFF))
    [ArkTest]::PostMessage($h, 0x0200, [IntPtr]0, $lp) | Out-Null
    Start-Sleep -Milliseconds 60
    [ArkTest]::PostMessage($h, 0x0201, [IntPtr]1, $lp) | Out-Null
    Start-Sleep -Milliseconds 60
    [ArkTest]::PostMessage($h, 0x0202, [IntPtr]0, $lp) | Out-Null
    Start-Sleep -Milliseconds 260
}

function AssertEq([string]$label, $actual, $expected) {
    if ($actual -eq $expected) {
        Write-Host ("PASS {0}: {1}" -f $label, $actual)
        return $true
    }
    Write-Host ("FAIL {0}: got {1}, expected {2}" -f $label, $actual, $expected)
    return $false
}

$fails = 0
$proc = Start-Process -FilePath $Exe -ArgumentList $Script -PassThru
$h = [IntPtr]::Zero
for ($i = 0; $i -lt 100; $i++) {
    Start-Sleep -Milliseconds 100
    $procs = Get-Process | Where-Object { $_.MainWindowTitle -like "*AutoRustKey*" }
    if ($procs) { $h = $procs[0].MainWindowHandle; break }
}
if ($h -eq [IntPtr]::Zero) {
    Write-Host "FAIL: window not found (exited=$($proc.HasExited))"
    if (-not $proc.HasExited) { $proc | Stop-Process -Force }
    exit 1
}
[ArkTest]::SetForegroundWindow($h) | Out-Null
# Keep the demo above the console so CopyFromScreen cannot capture an occluding window.
[ArkTest]::SetWindowPos($h, [IntPtr](-1), 0, 0, 0, 0, 0x0003) | Out-Null
# Park the pointer away from the buttons so the first capture is not a hover state.
[ArkTest]::SetCursorPos(0, 0) | Out-Null
Start-Sleep -Milliseconds 250

$bmp = Capture $h "ark_initial.png"
# Sample the button FILL, not its centre: the label is centred, so (120,165)
# lands on the glyphs and returns an antialiased blend (#4F668F) instead of the
# accent. x=60 is inside the button (48..204) and clear of the text.
$primary = Px $bmp 60 160
$danger = Px $bmp 470 165
$bg = Px $bmp 600 640
$progress = Px $bmp 200 365
if (-not (AssertEq "primary button colour" $primary "#89B4FA")) { $fails++ }
if (-not (AssertEq "danger button colour" $danger "#F38BA8")) { $fails++ }
if (-not (AssertEq "window background" $bg "#1E1E2E")) { $fails++ }
$bmp.Dispose()

# --- Save button: progress should jump to 100% (accent fill) ---
Click $h 120 165
$bmp = Capture $h "ark_after_save.png"
$progressAfter = Px $bmp 200 365
$statusAfter = Px $bmp 60 210
if (-not (AssertEq "progress fill after Save" $progressAfter "#A6E3A1")) { $fails++ }
Write-Host ("info status pixel after Save: $statusAfter")
Write-Host ("info after-save samples: primary=$(Px $bmp 120 165) bg=$(Px $bmp 600 640) slider=$(Px $bmp 300 393) edit=$(Px $bmp 300 270) pct=$(Px $bmp 470 360)")
$bmp.Dispose()

# --- Light skin radio ---
Click $h 500 316
$bmp = Capture $h "ark_light.png"
$bgLight = Px $bmp 600 640
$cardLight = Px $bmp 330 120
Write-Host ("info light bg=$bgLight card=$cardLight")
if ($bgLight -eq "#1E1E2E") { Write-Host "FAIL light skin did not apply"; $fails++ }
else { Write-Host "PASS light skin applied ($bgLight)" }
$bmp.Dispose()

# --- Dark skin radio again ---
Click $h 320 316
$bmp = Capture $h "ark_dark_again.png"
$bgDark = Px $bmp 600 640
if (-not (AssertEq "dark skin restored" $bgDark "#1E1E2E")) { $fails++ }
$bmp.Dispose()

# --- Text editing: click the edit, type, press Enter ---
function RegionDiffCount($a, $b, [int]$x, [int]$y, [int]$w, [int]$hh) {
    $count = 0
    for ($yy = $y; $yy -lt ($y + $hh); $yy += 2) {
        for ($xx = $x; $xx -lt ($x + $w); $xx += 2) {
            if ($a.GetPixel($xx, $yy).ToArgb() -ne $b.GetPixel($xx, $yy).ToArgb()) { $count++ }
        }
    }
    return $count
}

$before = Capture $h "ark_before_edit.png"
Click $h 300 270
foreach ($ch in "Hola mundo".ToCharArray()) {
    [ArkTest]::PostMessage($h, 0x0102, [IntPtr][int]$ch, [IntPtr]0) | Out-Null
    Start-Sleep -Milliseconds 25
}
$typed = Capture $h "ark_typed.png"
$diff = RegionDiffCount $before $typed 56 254 484 34
Write-Host ("info edit region changed pixels after typing: $diff")
if ($diff -lt 20) { Write-Host "FAIL typing did not change the edit field"; $fails++ }
else { Write-Host "PASS typing changed the edit field" }
$before.Dispose()

# Press Enter -> submit event -> status text changes.
$statusBefore = Capture $h "ark_status_before.png"
[ArkTest]::PostMessage($h, 0x0100, [IntPtr]13, [IntPtr]0) | Out-Null
[ArkTest]::PostMessage($h, 0x0101, [IntPtr]13, [IntPtr]0) | Out-Null
Start-Sleep -Milliseconds 260
$statusAfterEnter = Capture $h "ark_status_after.png"
$statusDiff = RegionDiffCount $statusBefore $statusAfterEnter 44 198 508 26
Write-Host ("info status region changed pixels after Enter: $statusDiff")
if ($statusDiff -lt 20) { Write-Host "FAIL Enter/submit did not update the status label"; $fails++ }
else { Write-Host "PASS Enter/submit updated the status label" }
$statusBefore.Dispose()
$statusAfterEnter.Dispose()
$typed.Dispose()

# --- Listbox: click second item, it should be highlighted ---
Click $h 120 540
$bmp = Capture $h "ark_list.png"
$firstItem = Px $bmp 120 520
$secondItem = Px $bmp 120 540
Write-Host ("info listbox first=$firstItem second=$secondItem")
if ($secondItem -eq "#181825") { Write-Host "FAIL second list item not highlighted"; $fails++ }
else { Write-Host "PASS second list item highlighted" }
$bmp.Dispose()

# --- Tab: click the second header, status label should change ---
$tabBefore = Capture $h "ark_tab_before.png"
Click $h 140 470
$tabAfter = Capture $h "ark_tab_after.png"
$tabDiff = RegionDiffCount $tabBefore $tabAfter 44 198 508 26
Write-Host ("info status region changed pixels after tab click: $tabDiff")
if ($tabDiff -lt 20) { Write-Host "FAIL tab click did not update the status label"; $fails++ }
else { Write-Host "PASS tab click updated the status label" }
$tabBefore.Dispose()
$tabAfter.Dispose()

# --- Shadow checkbox: toggling it must remove the card shadow ---
$shadowOn = Capture $h "ark_shadow_on.png"
Click $h 60 316
$shadowOff = Capture $h "ark_shadow_off.png"
$shadowDiff = RegionDiffCount $shadowOn $shadowOff 30 436 560 44
Write-Host ("info card shadow region changed pixels after toggle: $shadowDiff")
if ($shadowDiff -lt 40) { Write-Host "FAIL shadow checkbox did not change the card shadow"; $fails++ }
else { Write-Host "PASS shadow checkbox toggled the card shadow" }
$shadowOn.Dispose()
$shadowOff.Dispose()

# --- Corner radius slider: 0 = square corners, back to 24 = rounded ---
Click $h 142 414
$square = Capture $h "ark_radius_0.png"
$cornerSquare = Px $square 49 145
Click $h 438 414
$round = Capture $h "ark_radius_24.png"
$cornerRound = Px $round 49 145
Write-Host ("info button corner square=$cornerSquare round=$cornerRound")
if ($cornerSquare -eq $cornerRound) { Write-Host "FAIL radius slider did not change the corner"; $fails++ }
else { Write-Host "PASS radius slider changed the corner shape" }
$square.Dispose()
$round.Dispose()

# --- Edit selection: Ctrl+A highlights everything, typing replaces it ---
Click $h 300 270
[ArkTest]::SetForegroundWindow($h) | Out-Null
Start-Sleep -Milliseconds 120
$selBefore = Capture $h "ark_sel_before.png"
[ArkTest]::keybd_event(0x11, 0, 0, [UIntPtr]::Zero)
Start-Sleep -Milliseconds 40
[ArkTest]::keybd_event(0x41, 0, 0, [UIntPtr]::Zero)
Start-Sleep -Milliseconds 40
[ArkTest]::keybd_event(0x41, 0, 2, [UIntPtr]::Zero)
Start-Sleep -Milliseconds 40
[ArkTest]::keybd_event(0x11, 0, 2, [UIntPtr]::Zero)
Start-Sleep -Milliseconds 160
$selAfter = Capture $h "ark_sel_after.png"
$selDiff = RegionDiffCount $selBefore $selAfter 56 254 484 34
Write-Host ("info edit region changed pixels after Ctrl+A: $selDiff")
if ($selDiff -lt 20) { Write-Host "FAIL Ctrl+A did not select the text"; $fails++ }
else { Write-Host "PASS Ctrl+A selected the edit text" }
$selBefore.Dispose()

foreach ($ch in "Nuevo".ToCharArray()) {
    [ArkTest]::PostMessage($h, 0x0102, [IntPtr][int]$ch, [IntPtr]0) | Out-Null
    Start-Sleep -Milliseconds 25
}
[ArkTest]::PostMessage($h, 0x0100, [IntPtr]13, [IntPtr]0) | Out-Null
[ArkTest]::PostMessage($h, 0x0101, [IntPtr]13, [IntPtr]0) | Out-Null
Start-Sleep -Milliseconds 260
$selReplaced = Capture $h "ark_sel_replaced.png"
$replaceDiff = RegionDiffCount $selAfter $selReplaced 44 198 508 26
Write-Host ("info status changed pixels after replacing the selection: $replaceDiff")
if ($replaceDiff -lt 20) { Write-Host "FAIL typing did not replace the selection"; $fails++ }
else { Write-Host "PASS typing replaced the selected text" }
$selAfter.Dispose()
$selReplaced.Dispose()

Write-Host ("process alive: " + (-not $proc.HasExited) + " , isWindow: " + [ArkTest]::IsWindow($h))
if (-not $proc.HasExited) { $proc | Stop-Process -Force }
if ($fails -gt 0) { Write-Host "$fails check(s) failed"; exit 1 }
Write-Host "all checks passed"
