# tools/test_ahkv2_gui_compat.ps1
#
# Mide la compatibilidad de ark.exe con la API GUI nativa de AutoHotkey v2.
# Cada caso es un fragmento de sintaxis AHK v2 REAL; se ejecuta aislado con
# --console, se captura su salida y se clasifica por ausencia/presencia de
# error de parseo o runtime.
#
#   powershell -ExecutionPolicy Bypass -File tools\test_ahkv2_gui_compat.ps1
#
# Los casos se derivan de C:\Program Files\AutoHotkey\UX\WindowSpy.ahk y de
# examples\ahkv2_gui_compat.ark (antes .ahk). El resultado se vuelca en el
# bloque acotado por <!-- RESULTADOS:INICIO --> / <!-- RESULTADOS:FIN --> de
# docs\COMPATIBILIDAD_GUI_AHKV2.md; el analisis escrito a mano se conserva.
#
# NOTA: "OK" significa que no hubo error de parseo/runtime. NO garantiza que
# la semántica sea idéntica a AHK v2: las opciones de ventana y de Show se
# aceptan y se ignoran (las de Gui.Add O02-O06 si se aplican desde el paso 2).
# Para verificación de comportamiento (píxeles, eventos) usar tools\test_gui.ps1
# y tools\test_gui_oo.ps1.

param(
    [string]$Exe = "",
    [int]$TimeoutMs = 1200,
    [switch]$NoReport
)

$ErrorActionPreference = "Continue"
$root = Split-Path -Parent $PSScriptRoot
if ([string]::IsNullOrEmpty($Exe)) { $Exe = Join-Path $root "target\debug\ark.exe" }
$report = Join-Path $root "docs\COMPATIBILIDAD_GUI_AHKV2.md"
$windowSpy = "C:\Program Files\AutoHotkey\UX\WindowSpy.ahk"
$nl = "`n"

if (-not (Test-Path $Exe)) { Write-Host "FAIL no existe el ejecutable: $Exe"; exit 1 }

$tmp = Join-Path $env:TEMP ("ark_compat_" + [guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Path $tmp | Out-Null

# Cada caso se ejecuta dentro de este preámbulo (sin g.Show(), para no abrir
# ventanas visibles salvo en los casos que lo piden explícitamente).
$prefix = "#Requires AutoHotkey v2.0" + $nl + 'g := Gui(, "compat-probe")' + $nl

$cases = @(
    [pscustomobject]@{ Id="C01"; Group="Control"; Element='g.Add("Text", ...)';       Code='g.Add("Text", "x10 y10 w200 h20", "hola")' }
    [pscustomobject]@{ Id="C02"; Group="Control"; Element='g.Add("Button", ...)';     Code='g.Add("Button", "x10 y10 w120 h30", "OK")' }
    [pscustomobject]@{ Id="C03"; Group="Control"; Element='g.Add("Edit", ...)';       Code='g.Add("Edit", "x10 y10 w200 h28 vName", "texto")' }
    [pscustomobject]@{ Id="C04"; Group="Control"; Element='g.Add("Checkbox", ...)';   Code='g.Add("Checkbox", "x10 y10 w160 h24 vChk", "Activo")' }
    [pscustomobject]@{ Id="C05"; Group="Control"; Element='g.Add("Radio", ...)';      Code='g.Add("Radio", "x10 y10 w160 h24", "Opcion")' }
    [pscustomobject]@{ Id="C06"; Group="Control"; Element='g.Add("ListBox", ...)';    Code='g.Add("ListBox", "x10 y10 w200 h80", ["a", "b", "c"])' }
    [pscustomobject]@{ Id="C07"; Group="Control"; Element='g.Add("Progress", ...)';   Code='g.Add("Progress", "x10 y10 w200 h12")' }
    [pscustomobject]@{ Id="C08"; Group="Control"; Element='g.Add("Slider", ...)';     Code='g.Add("Slider", "x10 y10 w200 h24")' }
    [pscustomobject]@{ Id="C09"; Group="Control"; Element='g.Add("Tab", ...)';        Code='g.Add("Tab", "x10 y10 w200 h26", ["Uno", "Dos"])' }
    [pscustomobject]@{ Id="C10"; Group="Control"; Element='g.Add("Picture", ...)';    Code='g.Add("Picture", "x10 y10 w80 h80", "no-existe.png")' }
    [pscustomobject]@{ Id="C11"; Group="Control ausente"; Element='ComboBox';         Code='g.Add("ComboBox", "x10 y10 w200 h24", ["a", "b", "c"])' }
    [pscustomobject]@{ Id="C12"; Group="Control ausente"; Element='DropDownList';     Code='g.Add("DropDownList", "x10 y10 w200 h24", ["a", "b", "c"])' }
    [pscustomobject]@{ Id="C13"; Group="Control"; Element='ListView';                 Code='g.Add("ListView", "x10 y10 w200 h80 Grid", ["Nombre", "Edad"])' }
    [pscustomobject]@{ Id="C14"; Group="Control ausente"; Element='TreeView';         Code='g.Add("TreeView", "x10 y10 w200 h80")' }
    [pscustomobject]@{ Id="C15"; Group="Control ausente"; Element='DateTime';         Code='g.Add("DateTime", "x10 y10 w200 h24")' }
    [pscustomobject]@{ Id="C16"; Group="Control ausente"; Element='MonthCal';         Code='g.Add("MonthCal", "x10 y10 w200 h120")' }
    [pscustomobject]@{ Id="C17"; Group="Control ausente"; Element='GroupBox';         Code='g.Add("GroupBox", "x10 y10 w200 h80", "Grupo")' }
    [pscustomobject]@{ Id="C18"; Group="Control ausente"; Element='StatusBar';        Code='g.Add("StatusBar", "x10 y10", "Listo")' }
    [pscustomobject]@{ Id="A01"; Group="API OO"; Element='g.SetFont("s9", "Segoe UI")'; Code='g.SetFont("s9", "Segoe UI")' }
    [pscustomobject]@{ Id="A02"; Group="API OO"; Element='g.Move(...)';              Code='g.Move(10, 10, 400, 300)' }
    [pscustomobject]@{ Id="A03"; Group="API OO"; Element='ctrl.Move(...)';           Code='c := g.Add("Edit", "x10 y10", "x")' + $nl + 'c.Move(1, 2, 3, 4)' }
    [pscustomobject]@{ Id="A04"; Group="API OO"; Element='g["Name"]';                Code='g.Add("Edit", "vName", "x")' + $nl + 'c := g["Name"]' }
    [pscustomobject]@{ Id="A05"; Group="API OO"; Element='ctrl.Opt("ReadOnly")';     Code='c := g.Add("Edit", "", "x")' + $nl + 'c.Opt("ReadOnly")' }
    [pscustomobject]@{ Id="A06"; Group="API OO"; Element='ctrl.Enabled := false';    Code='c := g.Add("Edit", "", "x")' + $nl + 'c.Enabled := false' }
    [pscustomobject]@{ Id="A07"; Group="API OO"; Element='ctrl.Visible := false';    Code='c := g.Add("Edit", "", "x")' + $nl + 'c.Visible := false' }
    [pscustomobject]@{ Id="A08"; Group="API OO"; Element='g.Show("NoActivate")';     Code='g.Show("NoActivate")' }
    [pscustomobject]@{ Id="A09"; Group="API OO"; Element='g.Show("w400 h300")';      Code='g.Show("w400 h300")' }
    [pscustomobject]@{ Id="A10"; Group="API OO"; Element='g.OnEvent("Size", H)';     Code='g.OnEvent("Size", (*) => 0)' }
    [pscustomobject]@{ Id="A11"; Group="API OO"; Element='g.Submit()';               Code='r := g.Submit()' }
    [pscustomobject]@{ Id="A12"; Group="API OO"; Element='g.Title := "x"';           Code='g.Title := "nuevo titulo"' }
    [pscustomobject]@{ Id="A13"; Group="API OO"; Element='ctrl.Value := "x"';        Code='c := g.Add("Edit", "", "x")' + $nl + 'c.Value := "y"' }
    [pscustomobject]@{ Id="O01"; Group="Opcion"; Element='vName';                    Code='g.Add("Edit", "vName", "x")' }
    [pscustomobject]@{ Id="O02"; Group="Opcion"; Element='xm yp xp+200';            Code='g.Add("Edit", "xm yp xp+200 w120", "x")' }
    [pscustomobject]@{ Id="O03"; Group="Opcion"; Element='r5 (filas)';               Code='g.Add("Edit", "r5 w200", "x")' }
    [pscustomobject]@{ Id="O04"; Group="Opcion"; Element='ReadOnly -Wrap';           Code='g.Add("Edit", "ReadOnly -Wrap w200", "x")' }
    [pscustomobject]@{ Id="O05"; Group="Opcion"; Element='Right';                    Code='g.Add("Text", "Right w200", "x")' }
    [pscustomobject]@{ Id="O06"; Group="Opcion"; Element='Checked Hidden Disabled';  Code='g.Add("Checkbox", "Checked Hidden Disabled", "x")' }
    # L01-L08 (8-nov-2026): API de los controles ListBox / ListView.
    [pscustomobject]@{ Id="L01"; Group="API listas"; Element='lv.Add(Options, Col*)';        Code='lv := g.Add("ListView", "w300 h120 Grid", ["A", "B"])' + $nl + 'lv.Add("", "uno", "1")' + $nl + 'lv.Add("Select", "dos", "2")' }
    [pscustomobject]@{ Id="L02"; Group="API listas"; Element='lv.Modify / Insert / Delete';  Code='lv := g.Add("ListView", "w300 h120", ["A", "B"])' + $nl + 'lv.Add("", "uno", "1")' + $nl + 'lv.Modify(1, "", "UNO")' + $nl + 'lv.Insert(1, "", "cero", "0")' + $nl + 'lv.Delete(3)' }
    [pscustomobject]@{ Id="L03"; Group="API listas"; Element='lv.GetCount / GetText / GetNext'; Code='lv := g.Add("ListView", "w300 h120", ["A", "B"])' + $nl + 'lv.Add("Select", "uno", "1")' + $nl + 'n := lv.GetCount()' + $nl + 't := lv.GetText(1, 2)' + $nl + 'r := lv.GetNext()' }
    [pscustomobject]@{ Id="L04"; Group="API listas"; Element='lv.ModifyCol / InsertCol / DeleteCol'; Code='lv := g.Add("ListView", "w300 h120", ["A", "B"])' + $nl + 'lv.ModifyCol(1, "120", "Nombre")' + $nl + 'lv.InsertCol(2, "", "Extra")' + $nl + 'lv.DeleteCol(3)' }
    [pscustomobject]@{ Id="L05"; Group="API listas"; Element='lb.Add(Array) / lb.Delete(N)';   Code='lb := g.Add("ListBox", "w200 h100", ["a", "b", "c"])' + $nl + 'lb.Add(["d", "e"])' + $nl + 'lb.Delete(1)' + $nl + 'lb.GetCount()' }
    [pscustomobject]@{ Id="L06"; Group="API listas"; Element='lb.Choose / lb.Value / lb.Text'; Code='lb := g.Add("ListBox", "w200 h100", ["a", "b", "c"])' + $nl + 'lb.Choose(2)' + $nl + 'v := lb.Value' + $nl + 't := lb.Text' }
    [pscustomobject]@{ Id="L07"; Group="API listas"; Element='LV_Add / LV_GetCount / LV_GetText'; Code='g.Add("ListView", "w300 h120", ["A", "B"])' + $nl + 'LV_Add("", "uno", "1")' + $nl + 'n := LV_GetCount()' + $nl + 't := LV_GetText(1, 1)' }
    [pscustomobject]@{ Id="L08"; Group="API listas"; Element='lv.OnEvent("DoubleClick"/"ColClick")'; Code='lv := g.Add("ListView", "w300 h120", ["A", "B"])' + $nl + 'lv.OnEvent("DoubleClick", (*) => 0)' + $nl + 'lv.OnEvent("ColClick", (*) => 0)' }
    # X01-X08 (8-nov-2026): colores del ListView, EXTENSION propia de ARK.
    # AHK v2 NO trae colores por celda/fila/columna; estos casos solo miden
    # que la extension no produzca error de parseo/runtime (no miden pixeles).
    [pscustomobject]@{ Id="X01"; Group="Colores LV"; Element='lv.SetCellColor(f, c, fondo, texto)'; Code='lv := g.Add("ListView", "w300 h120 Grid", ["A", "B"])' + $nl + 'lv.Add("", "uno", "1")' + $nl + 'lv.SetCellColor(1, 2, "#FFCCCC", "Red")' }
    [pscustomobject]@{ Id="X02"; Group="Colores LV"; Element='lv.SetRowColor("1,3", fondo)'; Code='lv := g.Add("ListView", "w300 h120", ["A", "B"])' + $nl + 'lv.Add("", "uno", "1")' + $nl + 'lv.Add("", "dos", "2")' + $nl + 'lv.Add("", "tres", "3")' + $nl + 'lv.SetRowColor("1,3", "#CCFFCC")' }
    [pscustomobject]@{ Id="X03"; Group="Colores LV"; Element='lv.SetColumnColor("2-3", "", texto)'; Code='lv := g.Add("ListView", "w300 h120", ["A", "B"])' + $nl + 'lv.Add("", "uno", "1")' + $nl + 'n := lv.SetColumnColor("2-3", "", "#0000FF")' }
    [pscustomobject]@{ Id="X04"; Group="Colores LV"; Element='lv.ColorIf(col, ">", valor, ..., "Row")'; Code='lv := g.Add("ListView", "w300 h120", ["A", "B"])' + $nl + 'lv.Add("", "uno", "80")' + $nl + 'lv.Add("", "dos", "20")' + $nl + 'n := lv.ColorIf(2, ">", 50, "#FFCCCC", "", "Row")' }
    [pscustomobject]@{ Id="X05"; Group="Colores LV"; Element='lv.ColorByValue(col, "contains", ..., "Cell")'; Code='lv := g.Add("ListView", "w300 h120", ["A", "B"])' + $nl + 'lv.Add("", "error disco", "1")' + $nl + 'lv.Add("", "ok", "2")' + $nl + 'n := lv.ColorByValue(1, "contains", "error", "#FF0000", "White", "Cell")' }
    [pscustomobject]@{ Id="X06"; Group="Colores LV"; Element='lv.GetCellColor(f, c)'; Code='lv := g.Add("ListView", "w300 h120", ["A", "B"])' + $nl + 'lv.Add("", "uno", "1")' + $nl + 'lv.SetCellColor(1, 1, "#00FF00")' + $nl + 's := lv.GetCellColor(1, 1)' }
    [pscustomobject]@{ Id="X07"; Group="Colores LV"; Element='LV_SetRowColor / LV_ClearColor / LV_GetCellColor'; Code='g.Add("ListView", "w300 h120", ["A", "B"])' + $nl + 'LV_Add("", "uno", "1")' + $nl + 'LV_SetRowColor(1, "Red")' + $nl + 'LV_SetColumnColor(2, "", "Blue")' + $nl + 's := LV_GetCellColor(1, 2)' + $nl + 'LV_ClearColor("All")' }
    [pscustomobject]@{ Id="X08"; Group="Colores LV"; Element='Back/Text en opciones de Add/Modify + ClearColor'; Code='lv := g.Add("ListView", "w300 h120", ["A", "B"])' + $nl + 'lv.Add("Back#FFCCCC TextRed", "uno", "1")' + $nl + 'lv.Modify(1, "Back#CCFFCC", "UNO")' + $nl + 's := lv.GetCellColor(1, 1)' + $nl + 'lv.ClearColor("cells")' }
    # X09-X10 (9-nov-2026): anclajes, EXTENSION propia de ARK (AHK v2 no los
    # tiene). Solo miden que no haya error de parseo/runtime; el reparto real
    # se comprueba con tests de ark-gui y capturas maximizando la ventana.
    [pscustomobject]@{ Id="X09"; Group="Anclajes"; Element='Anchor=ltrb (opcion) + ctrl.Anchor'; Code='lv := g.Add("ListView", "x10 y10 w400 h200 Anchor=ltrb", ["A", "B"])' + $nl + 'a := lv.Anchor' + $nl + 'lv.Anchor := "lr"' + $nl + 'b := lv.Anchor' }
    [pscustomobject]@{ Id="X10"; Group="Anclajes"; Element='lv.Stretch + ctrl.SetAnchor("all")'; Code='lv := g.Add("ListView", "x10 y10 w400 h200 Anchor=ltrb Stretch", ["A", "B"])' + $nl + 'lv.Stretch := true' + $nl + 'lv.SetAnchor("all")' + $nl + 'c := g.Add("Text", "x10 y300", "pie")' + $nl + 'c.Opt("Anchor=lrb")' }
    # M01-M04 (13-nov-2026): barra de menus nativa de AHK v2 (MenuBar hereda
    # de Menu). Se usa el nombre del handler entre comillas: el arnes solo
    # mide que no haya error de parseo/runtime, no llega a pulsar ningun item.
    [pscustomobject]@{ Id="M01"; Group="MenuBar"; Element='mb := MenuBar() / g.MenuBar := mb'; Code='mb := MenuBar()' + $nl + 'g.MenuBar := mb' }
    [pscustomobject]@{ Id="M02"; Group="MenuBar"; Element='MenuBar + submenu Menu.Add';       Code='mb := MenuBar()' + $nl + 'f := Menu()' + $nl + 'f.Add("&Open", (*) => 0)' + $nl + 'mb.Add("&File", f)' + $nl + 'g.MenuBar := mb' }
    [pscustomobject]@{ Id="M03"; Group="MenuBar"; Element='g.MenuBar := "" (quitar barra)';  Code='mb := MenuBar()' + $nl + 'g.MenuBar := mb' + $nl + 'g.MenuBar := ""' }
    [pscustomobject]@{ Id="M04"; Group="MenuBar"; Element='Menu.Add / Add() / Check / Enable / Delete'; Code='mb := MenuBar()' + $nl + 'f := Menu()' + $nl + 'f.Add("Uno", (*) => 0)' + $nl + 'f.Add()' + $nl + 'f.Check("Uno")' + $nl + 'f.Enable("Uno")' + $nl + 'f.Delete("Uno")' + $nl + 'mb.Add("&File", f)' }
)

# Se usa System.Diagnostics.Process en lugar de Start-Process: en PowerShell
# 5.1 este ultimo revienta con "Ya se ha agregado el elemento. Clave en el
# diccionario: 'HTTPS_PROXY'" cuando el entorno tiene variables que solo
# difieren por mayusculas, devolviendo $null y produciendo falsos positivos.
function Invoke-Case([string]$id, [string]$code, [string]$checkPath = "") {
    $scriptPath = Join-Path $tmp ($id + ".ahk")
    Set-Content -Path $scriptPath -Value $code -Encoding UTF8
    if ($checkPath -ne "") {
        $argString = '--check "' + $checkPath + '"'
    } else {
        $argString = '--console "' + $scriptPath + '"'
    }
    $psi = New-Object System.Diagnostics.ProcessStartInfo
    $psi.FileName = $Exe
    $psi.Arguments = $argString
    $psi.WorkingDirectory = $root
    $psi.UseShellExecute = $false
    $psi.RedirectStandardOutput = $true
    $psi.RedirectStandardError = $true
    $psi.CreateNoWindow = $true
    $killed = $false
    $p = New-Object System.Diagnostics.Process
    $p.StartInfo = $psi
    try { [void]$p.Start() }
    catch { return [pscustomobject]@{ Status="ERROR"; Detail="no se pudo iniciar ark.exe: $_" } }

    $so = $p.StandardOutput.ReadToEndAsync()
    $se = $p.StandardError.ReadToEndAsync()
    if (-not $p.WaitForExit($TimeoutMs)) {
        try { $p.Kill() } catch { }
        $killed = $true
    }
    [void][System.Threading.Tasks.Task]::WaitAll(@($so, $se), 2000)
    $text = ""
    if ($so.IsCompleted) { $text += $so.Result }
    if ($se.IsCompleted) { $text += $se.Result }

    # Un script sin salida termina bien con codigo 0; si lo cortamos por tiempo, seguia abierto.
    if ($p.HasExited -and $p.ExitCode -ne 0 -and -not $killed -and $text -notmatch "runtime error|==>") {
        return [pscustomobject]@{ Status="ERROR"; Detail="codigo $($p.ExitCode): " + (($text -replace "\s+", " ").Trim()) }
    }
    if ($text -match "runtime error:\s*([^\r\n]+)") {
        return [pscustomobject]@{ Status="NO"; Detail=$matches[1].Trim() }
    }
    # No cortar por ":": la ruta Windows "C:/..." rompía el detalle de R01.
    if ($text -match "==>[^\r\n]*") {
        return [pscustomobject]@{ Status="NO"; Detail="parse: " + $matches[0].Trim() }
    }
    return [pscustomobject]@{ Status="SI"; Detail="sin error de parseo/runtime" }
}

$rows = New-Object System.Collections.Generic.List[string]
$okCount = 0

# R01: script OFICIAL AHK v2 completo, solo parseo.
if (Test-Path $windowSpy) {
    $r = Invoke-Case "R01" "" $windowSpy
    Write-Host ("{0,-4} {1,-10} {2}" -f "R01", $r.Status, $r.Detail)
    $rows.Add("| R01 | Script real | ``WindowSpy.ahk`` (``--check``) | $($r.Status) | $($r.Detail) |")
    if ($r.Status -eq "SI") { $okCount++ }
} else {
    $rows.Add("| R01 | Script real | ``WindowSpy.ahk`` (no encontrado) | - | no disponible |")
}

foreach ($c in $cases) {
    $r = Invoke-Case $c.Id ($prefix + $c.Code + $nl)
    $detail = $r.Detail -replace "\|", "\|"
    $rows.Add("| $($c.Id) | $($c.Group) | ``$($c.Element)`` | $($r.Status) | $detail |")
    if ($r.Status -eq "SI") { $okCount++ }
    Write-Host ("{0,-4} {1,-10} {2}" -f $c.Id, $r.Status, $c.Element)
}

$total = $rows.Count
$stamp = Get-Date -Format "yyyy-MM-dd HH:mm"
$exeVer = (Get-Item $Exe).VersionInfo.FileVersion
if ([string]::IsNullOrEmpty($exeVer)) { $exeVer = "debug build" }

$block = @"
_Generado automáticamente por ``tools\test_ahkv2_gui_compat.ps1`` el $stamp ·
ejecutable: ``$(Split-Path -Leaf $Exe)`` · **$okCount de $total casos sin error**._

> **Cómo leer esta tabla.** «SI» = el fragmento se ejecutó sin error de parseo
> ni de runtime. **NO significa que la semántica sea idéntica a AHK v2**.
> Las opciones O02-O06 ya se aplican al control (lo verifican los tests
> ``gui_add_applies_ahkv2_options_to_the_control`` y los de ``ark-gui``),
> pero este arnés no comprueba el resultado visual. Otros casos se aceptan
> y se ignoran, y los eventos pueden registrarse sin llegar a dispararse.
> «NO» = error observable. La verificación de comportamiento real está en
> ``tools\test_gui.ps1`` y ``tools\test_gui_oo.ps1``.

| ID | Categoría | Elemento AHK v2 | Sin error | Detalle |
|---|---|---|---|---|
$($rows -join "`n")
"@

if (-not $NoReport) {
    if (-not (Test-Path $report)) {
        Set-Content -Path $report -Value ("# Compatibilidad GUI con AHK v2`n`n<!-- RESULTADOS:INICIO -->`n<!-- RESULTADOS:FIN -->`n") -Encoding UTF8
    }
    # PowerShell 5.1 lee Get-Content -Raw como ANSI por defecto: eso convertía
    # los acentos del texto escrito a mano en "Ã³"/"â€”" y los grababa de nuevo
    # como UTF-8 (doble codificación). Se fuerza UTF-8 en lectura y escritura.
    $utf8NoBom = New-Object System.Text.UTF8Encoding($false)
    $md = [System.IO.File]::ReadAllText($report, [System.Text.Encoding]::UTF8)
    # La cabecera escrita a mano CITA el marcador de inicio dentro de un `code
    # span` (linea 9). Un `-split ... [0]` cortaba por esa cita y borraba ~70
    # lineas de analisis. Se busca la ULTIMA aparicion de cada marcador: es la
    # que delimita el bloque generado de verdad.
    $ini = '<!-- RESULTADOS:INICIO -->'
    $fin = '<!-- RESULTADOS:FIN -->'
    $i = $md.LastIndexOf($ini, [System.StringComparison]::Ordinal)
    $f = $md.LastIndexOf($fin, [System.StringComparison]::Ordinal)
    if ($i -lt 0 -or $f -lt 0 -or $f -lt $i) { throw "Marcadores RESULTADOS no validos en $report" }
    $head = $md.Substring(0, $i)
    $tail = $md.Substring($f + $fin.Length)
    $new = $head + $ini + "`n" + $block + "`n" + $fin + $tail
    [System.IO.File]::WriteAllText($report, $new, $utf8NoBom)
    Write-Host "Informe actualizado: $report"
}

Write-Host "RESUMEN: $okCount de $total casos sin error"
Remove-Item -Path $tmp -Recurse -Force -ErrorAction SilentlyContinue
