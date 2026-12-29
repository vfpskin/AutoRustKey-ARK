# test_equivalencia_pixeles.ps1 — Lote D, segunda mitad (el control externo §4.7).
#
# «60/60 sin error» no mide equivalencia visual. Este arnes abre la MISMA
# ventana (titulo, geometria y control de texto) en AutoHotkey v2.0.31 real y
# en ark.exe, captura el rectangulo de la ventana y mide DOS cosas distintas:
#
#   1) COLOR: rejilla 8x6 de RGB + dimensiones. AHK v2 usa controles Win32
#      nativos claros; ARK dibuja con GDI+ sobre piel oscura. 0% aqui es un
#      resultado ESPERADO Y DECLARADO, no un fallo del arnes.
#   2) LAYOUT independiente del tema: se estima el color de fondo dominante
#      de cada captura y se calcula una mascara de "tinta" (pixeles que se
#      apartan de ese fondo) en una rejilla 16x12. Comparar esas mascaras
#      mide si el TEXTO y los ELEMENTOS estan en el mismo sitio aunque el
#      tema sea otro. Se informa acuerdo de mascara e IoU de la interseccion
#      (el IoU no se infla con las celdas de fondo que ambos comparten).
#
#   powershell -ExecutionPolicy Bypass -File tools\test_equivalencia_pixeles.ps1
#
# NO se ejecuta en el CI de GitHub: el runner no trae AutoHotkey v2 y la
# captura exige un escritorio real. Con -AllowMissingAhk sale 0 con SKIP.
# Salida: dos PNG + informe_pixeles.json. Exit 1 solo si no se puede capturar
# o si las DIMENSIONES difieren (eso si seria un defecto de geometria).

param(
    [string]$Ahk = "C:\Program Files\AutoHotkey\v2\AutoHotkey64.exe",
    [string]$Ark = "",
    [string]$OutDir = "",
    [int]$TimeoutMs = 15000,
    [switch]$AllowMissingAhk
)

$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
if ($Ark -eq "") { $Ark = Join-Path $root "target\release\ark.exe" }
if ($OutDir -eq "") { $OutDir = Join-Path $root "target\equivalencia\pixeles" }
if (-not (Test-Path $Ahk)) {
    if ($AllowMissingAhk) { Write-Output "SKIP: AutoHotkey v2 no disponible"; exit 0 }
    Write-Output "FALTA AutoHotkey v2: $Ahk"
    exit 2
}
if (-not (Test-Path $Ark)) { Write-Output "FALTA ark.exe: $Ark"; exit 2 }
$Ark = (Resolve-Path $Ark).Path
if (-not (Test-Path $OutDir)) { New-Item -ItemType Directory -Path $OutDir -Force | Out-Null }
$OutDir = (Resolve-Path $OutDir).Path

Add-Type -AssemblyName System.Drawing
Add-Type @"
using System;
using System.Runtime.InteropServices;
public class EqWin {
    [DllImport("user32.dll", CharSet=CharSet.Unicode)]
    public static extern IntPtr FindWindow(string cls, string title);
    [DllImport("user32.dll")]
    public static extern bool GetWindowRect(IntPtr h, out RECT r);
    [DllImport("user32.dll")]
    public static extern bool SetForegroundWindow(IntPtr h);
    [DllImport("user32.dll")]
    public static extern bool ShowWindow(IntPtr h, int cmd);
    [DllImport("user32.dll")]
    public static extern bool PrintWindow(IntPtr h, IntPtr hdc, uint flags);
    [DllImport("user32.dll", CharSet=CharSet.Unicode)]
    public static extern int GetWindowText(IntPtr h, System.Text.StringBuilder s, int max);
    [StructLayout(LayoutKind.Sequential)]
    public struct RECT { public int Left, Top, Right, Bottom; }
}
"@

$TITULO = "ARK-EQ-PIXEL"
# Unica diferencia entre las dos fuentes: AHK v2 usa Gui(, Titulo) y ARK
# necesita las opciones de geometria en el primer parametro. Titulo, Show y
# control de texto son identicos. Se documenta como limite del metodo.
$srcAhk = 'g := Gui(, "' + $TITULO + '")' + "`n" +
          'g.Add("Text", "x20 y20 w240 h30", "Equivalencia de pixeles")' + "`n" +
          'g.Show("w320 h200")' + "`n"
$srcArk = 'g := Gui("w320 h200", "' + $TITULO + '")' + "`n" +
          'g.Add("Text", "x20 y20 w240 h30", "Equivalencia de pixeles")' + "`n" +
          'g.Show("w320 h200")' + "`n"

function Get-Grid {
    param([System.Drawing.Bitmap]$Bmp)
    $grid = @()
    foreach ($gy in 0..5) {
        foreach ($gx in 0..7) {
            $x = [int](($gx + 0.5) * $Bmp.Width / 8)
            $y = [int](($gy + 0.5) * $Bmp.Height / 6)
            if ($x -ge $Bmp.Width) { $x = $Bmp.Width - 1 }
            if ($y -ge $Bmp.Height) { $y = $Bmp.Height - 1 }
            $c = $Bmp.GetPixel($x, $y)
            $grid += ("#{0:X2}{1:X2}{2:X2}" -f $c.R, $c.G, $c.B)
        }
    }
    return ,$grid
}

function Get-Fondo {
    param([string[]]$Grid)
    return ($Grid | Group-Object | Sort-Object Count -Descending | Select-Object -First 1 -ExpandProperty Name)
}

# Mascara de tinta: 1 si en esa celda hay una proporcion relevante de pixeles
# que se apartan del color de fondo de SU PROPIA captura. Por eso es ciega al
# tema (claro/oscuro) y solo mide donde hay contenido dibujado.
function Get-InkCells {
    param([System.Drawing.Bitmap]$Bmp, [string]$Fondo, [int]$Cols = 16, [int]$Rows = 12, [int]$Step = 3)
    $fr = [Convert]::ToInt32($Fondo.Substring(1, 2), 16)
    $fg = [Convert]::ToInt32($Fondo.Substring(3, 2), 16)
    $fb = [Convert]::ToInt32($Fondo.Substring(5, 2), 16)
    $cells = @()
    for ($cy = 0; $cy -lt $Rows; $cy++) {
        $y0 = [int]($cy * $Bmp.Height / $Rows)
        $y1 = [int](($cy + 1) * $Bmp.Height / $Rows)
        for ($cx = 0; $cx -lt $Cols; $cx++) {
            $x0 = [int]($cx * $Bmp.Width / $Cols)
            $x1 = [int](($cx + 1) * $Bmp.Width / $Cols)
            $tot = 0
            $ink = 0
            for ($y = $y0; $y -lt $y1; $y += $Step) {
                for ($x = $x0; $x -lt $x1; $x += $Step) {
                    $c = $Bmp.GetPixel($x, $y)
                    $d = [Math]::Sqrt([Math]::Pow($c.R - $fr, 2) + [Math]::Pow($c.G - $fg, 2) + [Math]::Pow($c.B - $fb, 2))
                    $tot++
                    if ($d -gt 40) { $ink++ }
                }
            }
            if ($tot -gt 0 -and ($ink / $tot) -gt 0.03) { $cells += 1 } else { $cells += 0 }
        }
    }
    return ,$cells
}

function Capture-Interp {
    param([string]$Nombre, [string]$Exe, [string]$Fuente, [string]$ArgLine, [switch]$SinPipes)

    $script = Join-Path $OutDir ($Nombre + ".ahk")
    [System.IO.File]::WriteAllText($script, $Fuente, (New-Object System.Text.UTF8Encoding($false)))
    $argsFinal = $ArgLine.Replace("SCRIPT", '"' + $script + '"')

    $psi = New-Object System.Diagnostics.ProcessStartInfo
    $psi.FileName = $Exe
    $psi.Arguments = $argsFinal
    $psi.WorkingDirectory = $OutDir
    if ($SinPipes) {
        # AHK v2 se cuelga con pipes anonimos de .NET. NO se usa Hidden: aqui
        # queremos que la GUI sea visible y, sobre todo, que PrintWindow pueda
        # renderizarla. Hidden dejo la ventana detras del editor en una corrida
        # previa y CopyFromScreen capturo el ESCRITORIO, no la ventana.
        $psi.UseShellExecute = $true
    } else {
        $psi.UseShellExecute = $false
        $psi.CreateNoWindow = $true
        $psi.RedirectStandardOutput = $true
        $psi.RedirectStandardError = $true
    }
    $p = [System.Diagnostics.Process]::Start($psi)

    # No se usa FindWindow: al pasar $null como primer [string] PowerShell
    # puede enviar "" (clase vacia) y nunca hay coincidencia. El handle de la
    # ventana principal del proceso que acabamos de lanzar es mas fiable.
    $hwnd = [IntPtr]::Zero
    $inicio = Get-Date
    while (((Get-Date) - $inicio).TotalMilliseconds -lt $TimeoutMs) {
        $proc = Get-Process -Id $p.Id -ErrorAction SilentlyContinue
        if ($proc -and $proc.MainWindowHandle -ne [IntPtr]::Zero) {
            $hwnd = $proc.MainWindowHandle
            break
        }
        Start-Sleep -Milliseconds 200
    }
    if ($hwnd -eq [IntPtr]::Zero) {
        $titulos = (Get-Process | Where-Object { $_.MainWindowTitle -ne "" } |
            ForEach-Object { "$($_.ProcessName):$($_.MainWindowTitle)" }) -join " ; "
        $estado = if ($p.HasExited) { "exited=$($p.ExitCode)" } else { "vivo" }
        Write-Host ("  DIAG {0}: proceso {1}; ventanas=[{2}]" -f $Nombre, $estado, $titulos)
        try { if (-not $p.HasExited) { $p.Kill() } } catch { }
        return @{ Ok = $false; Motivo = "ventana '$TITULO' no aparecio en $TimeoutMs ms" }
    }

    # Guardia contra capturar OTRA ventana: el handle debe tener el titulo
    # que el script pidio. En una corrida anterior se capturo el editor que
    # estaba encima y el 0% de color era un artefacto, no una medicion.
    $sb = New-Object System.Text.StringBuilder 256
    [EqWin]::GetWindowText($hwnd, $sb, $sb.Capacity) | Out-Null
    $tituloReal = $sb.ToString()
    if ($tituloReal -notlike "*$TITULO*") {
        Write-Host ("  DIAG {0}: titulo inesperado '{1}'" -f $Nombre, $tituloReal)
        try { if (-not $p.HasExited) { $p.Kill() } } catch { }
        return @{ Ok = $false; Motivo = "MainWindowHandle tiene titulo '$tituloReal', se esperaba '$TITULO'" }
    }

    [EqWin]::ShowWindow($hwnd, 9) | Out-Null   # SW_RESTORE
    [EqWin]::SetForegroundWindow($hwnd) | Out-Null
    Start-Sleep -Milliseconds 500

    $r = New-Object EqWin+RECT
    [EqWin]::GetWindowRect($hwnd, [ref]$r) | Out-Null
    $w = $r.Right - $r.Left
    $h = $r.Bottom - $r.Top
    if ($w -le 0 -or $h -le 0) {
        try { if (-not $p.HasExited) { $p.Kill() } } catch { }
        return @{ Ok = $false; Motivo = "GetWindowRect devolvio ${w}x${h}" }
    }

    $bmp = New-Object System.Drawing.Bitmap($w, $h)
    $gfx = [System.Drawing.Graphics]::FromImage($bmp)
    # PrintWindow(..., 2 = PW_RENDERFULLCONTENT) pinta la ventana en nuestro
    # DC aunque este tapada por el editor o el propio IDE. CopyFromScreen solo
    # se usa si PrintWindow falla o produce una imagen plana.
    $metodo = "PrintWindow"
    $okPrint = $false
    $hdc = $gfx.GetHdc()
    try { $okPrint = [EqWin]::PrintWindow($hwnd, $hdc, 2) }
    catch { $okPrint = $false }
    finally { $gfx.ReleaseHdc($hdc) }
    $gridPrueba = Get-Grid -Bmp $bmp
    $colores = @($gridPrueba | Select-Object -Unique).Count
    if (-not $okPrint -or $colores -lt 2) {
        $metodo = "CopyFromScreen"
        $gfx.CopyFromScreen($r.Left, $r.Top, 0, 0, (New-Object System.Drawing.Size($w, $h)))
        $gridPrueba = Get-Grid -Bmp $bmp
        $colores = @($gridPrueba | Select-Object -Unique).Count
    }
    if ($colores -lt 2) {
        $gfx.Dispose(); $bmp.Dispose()
        try { if (-not $p.HasExited) { $p.Kill() } } catch { }
        return @{ Ok = $false; Motivo = "captura plana con $metodo ($colores color): ventana no renderizada" }
    }

    $png = Join-Path $OutDir ($Nombre + ".png")
    $bmp.Save($png, [System.Drawing.Imaging.ImageFormat]::Png)
    $grid = $gridPrueba
    $fondo = Get-Fondo -Grid $grid
    $ink = Get-InkCells -Bmp $bmp -Fondo $fondo
    $gfx.Dispose()
    $bmp.Dispose()

    try { if (-not $p.HasExited) { $p.Kill(); $p.WaitForExit(2000) | Out-Null } } catch { }
    return @{ Ok = $true; Ancho = $w; Alto = $h; Grid = $grid; Fondo = $fondo; Ink = $ink; Png = $png; Metodo = $metodo; Colores = $colores; Titulo = $tituloReal }
}

Write-Output "Capturando AHK v2.0.31 ..."
$a = Capture-Interp -Nombre "ahk" -Exe $Ahk -Fuente $srcAhk -ArgLine 'SCRIPT' -SinPipes
Write-Output "Capturando ark.exe ..."
$k = Capture-Interp -Nombre "ark" -Exe $Ark -Fuente $srcArk -ArgLine '--console --no-dialog SCRIPT'

if (-not $a.Ok -or -not $k.Ok) {
    Write-Output ("NO CAPTURABLE: AHK={0} ARK={1}" -f $(if ($a.Ok) { "ok" } else { $a.Motivo }), $(if ($k.Ok) { "ok" } else { $k.Motivo }))
    exit 1
}

$coinciden = 0
$detalle = @()
for ($i = 0; $i -lt $a.Grid.Count; $i++) {
    $ca = $a.Grid[$i]
    $ck = $k.Grid[$i]
    $ra = [Convert]::ToInt32($ca.Substring(1, 2), 16)
    $ga = [Convert]::ToInt32($ca.Substring(3, 2), 16)
    $ba = [Convert]::ToInt32($ca.Substring(5, 2), 16)
    $rk = [Convert]::ToInt32($ck.Substring(1, 2), 16)
    $gk = [Convert]::ToInt32($ck.Substring(3, 2), 16)
    $bk = [Convert]::ToInt32($ck.Substring(5, 2), 16)
    $dist = [Math]::Sqrt([Math]::Pow($ra - $rk, 2) + [Math]::Pow($ga - $gk, 2) + [Math]::Pow($ba - $bk, 2))
    if ($dist -lt 24) { $coinciden++ }
    $detalle += [pscustomobject]@{ Punto = $i; Ahk = $ca; Ark = $ck; Distancia = [Math]::Round($dist, 1) }
}
$pctColor = [Math]::Round(100.0 * $coinciden / $a.Grid.Count, 1)

# Mascara de layout: acuerdo celda a celda + IoU de las celdas con tinta.
$acuerdo = 0
$inter = 0
$union = 0
$inkAhk = 0
$inkArk = 0
$detalleLayout = @()
for ($i = 0; $i -lt $a.Ink.Count; $i++) {
    $ia = [int]$a.Ink[$i]
    $ik = [int]$k.Ink[$i]
    if ($ia -eq $ik) { $acuerdo++ }
    if ($ia -eq 1) { $inkAhk++ }
    if ($ik -eq 1) { $inkArk++ }
    if ($ia -eq 1 -and $ik -eq 1) { $inter++ }
    if ($ia -eq 1 -or $ik -eq 1) { $union++ }
    $detalleLayout += [pscustomobject]@{ Celda = $i; Ahk = $ia; Ark = $ik }
}
$pctLayout = [Math]::Round(100.0 * $acuerdo / $a.Ink.Count, 1)
$iou = if ($union -eq 0) { 100.0 } else { [Math]::Round(100.0 * $inter / $union, 1) }
$mismoTamano = ($a.Ancho -eq $k.Ancho -and $a.Alto -eq $k.Alto)

$veredicto = if ($pctColor -ge 90) { "EQUIVALENTE_COLOR" } else { "DIVERGENCIA_COLOR_POR_DISENO" }
$motivo = "ARK dibuja la GUI con GDI+ y piel oscura (clase ArkGuiWindow, sin controles comunes); AHK v2.0.31 usa controles Win32 nativos con tema claro. La geometria de ventana y la posicion del texto SI se comparan; el color de fondo no puede coincidir por diseno."

$informe = [pscustomobject]@{
    Fecha = (Get-Date -Format "yyyy-MM-dd HH:mm:ss")
    Titulo = $TITULO
    RejillaColor = "8x6"
    RejillaLayout = "16x12"
    UmbralDistanciaRGB = 24
    UmbralTinta = 40
    Ahk = [pscustomobject]@{ Ancho = $a.Ancho; Alto = $a.Alto; Png = $a.Png; Fondo = $a.Fondo; Grid = $a.Grid; Ink = $a.Ink; MetodoCaptura = $a.Metodo; ColoresRejilla = $a.Colores; Titulo = $a.Titulo }
    Ark = [pscustomobject]@{ Ancho = $k.Ancho; Alto = $k.Alto; Png = $k.Png; Fondo = $k.Fondo; Grid = $k.Grid; Ink = $k.Ink; MetodoCaptura = $k.Metodo; ColoresRejilla = $k.Colores; Titulo = $k.Titulo }
    MismoTamano = $mismoTamano
    PuntosCoincidentesColor = $coinciden
    TotalPuntosColor = $a.Grid.Count
    PorcentajeCoincidenciaColor = $pctColor
    CeldasTintaAhk = $inkAhk
    CeldasTintaArk = $inkArk
    CeldasAcuerdoLayout = $acuerdo
    TotalCeldasLayout = $a.Ink.Count
    PorcentajeAcuerdoLayout = $pctLayout
    IoUTinta = $iou
    Veredicto = $veredicto
    Motivo = $motivo
    DetalleColor = $detalle
    DetalleLayout = $detalleLayout
}
$rutaInforme = Join-Path $OutDir "informe_pixeles.json"
$informe | ConvertTo-Json -Depth 6 | Set-Content -Path $rutaInforme -Encoding UTF8

Write-Output ""
Write-Output ("AHK {0}x{1} [{2}, {3} colores]  ARK {4}x{5} [{6}, {7} colores]  mismoTamano={8}" -f $a.Ancho, $a.Alto, $a.Metodo, $a.Colores, $k.Ancho, $k.Alto, $k.Metodo, $k.Colores, $mismoTamano)
Write-Output ("COLOR  8x6 : {0}/{1} puntos coincidentes ({2}%)  fondo AHK={3} ARK={4}" -f $coinciden, $a.Grid.Count, $pctColor, $a.Fondo, $k.Fondo)
Write-Output ("LAYOUT 16x12: {0}/{1} celdas de acuerdo ({2}%) | tinta AHK={3} ARK={4} | IoU={5}%" -f $acuerdo, $a.Ink.Count, $pctLayout, $inkAhk, $inkArk, $iou)
Write-Output ("VEREDICTO: {0}" -f $veredicto)
Write-Output "Capturas: $($a.Png) | $($k.Png)"
Write-Output "Informe:  $rutaInforme"

# La divergencia de COLOR es esperada y esta declarada; lo que SI se exige es
# que la captura sea posible y que la geometria de la ventana coincida.
if (-not $mismoTamano) { Write-Output "FALLO: las dimensiones de ventana difieren"; exit 1 }
exit 0
