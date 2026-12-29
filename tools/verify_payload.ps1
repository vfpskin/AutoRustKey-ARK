# tools/verify_payload.ps1
# ASCII-only on purpose: no BOM and no non-ASCII literals are needed here
# (Windows PowerShell 5.1 misreads non-ASCII text without a BOM).
#
# Compares installer\staging\<arch> against the sources that produced it.
# Windows clones use core.autocrlf=true, so a raw byte comparison can report
# a FALSE difference after Git rewrites a checked-out text file as CRLF.
# This tool reports both views:
#   RAW     : SHA256 byte-for-byte -> what the installer actually embeds
#   CONTENT : text with CRLF -> LF -> what the author actually wrote
#
# Interpretation:
#   RAW equal              -> reproducible, perfect.
#   RAW diff, CONTENT eq   -> line endings only (false positive of `cmp`).
#                             Fix with .gitattributes / LF, do NOT rebuild.
#   CONTENT diff           -> STALE PAYLOAD, rebuild with build_installer.ps1.
#
#   powershell -ExecutionPolicy Bypass -File tools\verify_payload.ps1
#   powershell -ExecutionPolicy Bypass -File tools\verify_payload.ps1 -Arch x86
#
# Ademas de comparar bytes, cada arquitectura pasa por tools\check_pe.ps1 sobre
# el ark.exe YA EMPAQUETADO (arquitectura + tabla de imports). Es el binario que
# el usuario ejecuta, no el de target\.
#
# Exit codes: 0 all byte-identical | 1 content mismatch | 2 missing file
#             3 line endings only (payload not byte-reproducible)
#             1 tambien si ark.exe no pasa el gate de check_pe.ps1

param(
    [ValidateSet("x64", "x86", "both")]
    [string]$Arch = "both"
)

$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
$stagingRoot = Join-Path $root "installer\staging"
$srcDemos = Join-Path $root "examples\demos"

# Espejo de la tabla de installer\build_installer.ps1: cada arquitectura usa SU
# binario y SU DLL de SQLite (una DLL de 64 bits no carga en un proceso de 32).
# `Win7` activa el gate de imports de tools\check_pe.ps1 en las dos
# arquitecturas: ambos payloads deben arrancar en un Windows 7 limpio.
$ARCHES = @{
    "x64" = @{ Triple = "x86_64-win7-windows-msvc"; Sqlite = "sqlite3.dll";     Win7 = $true }
    "x86" = @{ Triple = "i686-win7-windows-msvc"; Sqlite = "sqlite3-x86.dll"; Win7 = $true }
}
$selected = if ($Arch -eq "both") { @("x64", "x86") } else { @($Arch) }

# MUST stay in sync with the explicit Copy-Item list in
# installer\build_installer.ps1. This is intentionally NOT a glob: docs/
# also holds internal notes that are never packaged.
$docNames = @(
    "ANCHORS.md",
    "ARKUI.md",
    "LISTVIEW_COLORS.md",
    "AHK_V2_COMPATIBILITY.md",
    "MANUAL_ARKUI_DESIGNER.md",
    "MANUAL_SKIN_DESIGNER.md",
    "MANUAL_MSGBOX_DESIGNER.md",
    "MANUAL_ARK_ARKUI_ARKSKIN.md",
    "MENUS.md",
    "PANELS.md",
    "POPUPS.md",
    "UIA.md",
    "ARK2EXE.md",
    "SKINS.md",
    "SQLITE.md"
)

$script:total = 0
$script:identical = 0
$script:eolOnly = 0
$script:contentDiff = 0
$script:missing = 0
$script:peFail = 0

function Get-Sha([string]$path) {
    return (Get-FileHash -Algorithm SHA256 -LiteralPath $path).Hash
}

function Get-TextNorm([string]$path) {
    $t = [System.IO.File]::ReadAllText($path, [System.Text.Encoding]::UTF8)
    return $t.Replace("`r`n", "`n")
}

function Test-Pair {
    param([string]$Label, [string]$Src, [string]$Dst, [switch]$Binary)

    $script:total++
    if (-not (Test-Path -LiteralPath $Src)) {
        Write-Host ("MISSING-SRC   {0}" -f $Src)
        $script:missing++
        return
    }
    if (-not (Test-Path -LiteralPath $Dst)) {
        Write-Host ("MISSING-STG   {0}" -f $Dst)
        $script:missing++
        return
    }
    if ((Get-Sha $Src) -eq (Get-Sha $Dst)) {
        $script:identical++
        return
    }
    if ($Binary) {
        Write-Host ("CONTENT-DIFF  {0} : binary differs -> STALE PAYLOAD" -f $Label)
        $script:contentDiff++
        return
    }
    if ((Get-TextNorm $Src) -ceq (Get-TextNorm $Dst)) {
        Write-Host ("EOL-ONLY      {0} : content equal, bytes differ (CRLF)" -f $Label)
        $script:eolOnly++
    } else {
        Write-Host ("CONTENT-DIFF  {0} : STALE PAYLOAD -> rebuild installer" -f $Label)
        $script:contentDiff++
    }
}

Write-Host "==> AutoRustKey payload verification"
Write-Host ("    root: {0}" -f $root)

$demosPatrones = @(Get-Content -LiteralPath (Join-Path $root "installer\demos.txt") | Where-Object { $_ -and $_ -notmatch '^#' })
$demos = @(Get-ChildItem -LiteralPath $srcDemos -File |
    Where-Object { $n = $_.Name; @($demosPatrones | Where-Object { $n -like $_ }).Count -gt 0 })

foreach ($a in $selected) {
    $staging = Join-Path $stagingRoot $a
    $dstDocs = Join-Path $staging "docs"
    $dstDemos = Join-Path $staging "Examples"
    $info = $ARCHES[$a]
    Write-Host ("-- {0} ({1})" -f $a, $info.Triple)

    foreach ($n in $docNames) {
        Test-Pair -Label ("[{0}] docs/{1}" -f $a, $n) `
            -Src (Join-Path (Join-Path $root "docs") $n) `
            -Dst (Join-Path $dstDocs $n)
    }

    # Lista local de palabras que no pueden salir de esta PC (si existe).
    $listaLocal = Join-Path $root "privado\patrones.txt"
    if (Test-Path -LiteralPath $listaLocal) {
        $patron = "(?i)" + ((Get-Content -LiteralPath $listaLocal | Where-Object { $_ }) -join "|")
        $privados = @(Get-ChildItem -LiteralPath $staging -Recurse -File |
            Where-Object { $_.BaseName -match $patron -or
                ($_.Extension -in ".md", ".ark", ".arkui", ".arkskin", ".bat", ".ini" -and
                 (Select-String -LiteralPath $_.FullName -Quiet -Pattern $patron)) })
        if ($privados.Count -gt 0) {
            throw ("[{0}] Archivos privados en staging: {1}" -f $a, ($privados.Name -join ", "))
        }
    }

    # Si esta PC tiene el modulo local de UIA, ark.exe tiene que llevarlo adentro.
    if (Test-Path -LiteralPath (Join-Path $root "privado\uia_local.rs")) {
        $arkTxt = [Text.Encoding]::GetEncoding(28591).GetString([IO.File]::ReadAllBytes((Join-Path $staging "ark.exe")))
        if (-not $arkTxt.Contains("the field did not let its text be erased")) {
            throw ("[{0}] ark.exe se compilo sin privado\uia_local.rs" -f $a)
        }
    }

    # Ningun .exe puede llevar rutas de la PC que lo compilo (nombre de usuario).
    Get-ChildItem -LiteralPath $staging -Filter *.exe | ForEach-Object {
        $txt = [Text.Encoding]::GetEncoding(28591).GetString([IO.File]::ReadAllBytes($_.FullName))
        if ($txt.IndexOf($env:USERPROFILE, [StringComparison]::OrdinalIgnoreCase) -ge 0) {
            throw ("[{0}] {1} lleva rutas de {2}" -f $a, $_.Name, $env:USERPROFILE)
        }
    }

    Test-Pair -Label ("[{0}] README.md (staging root)" -f $a) `
        -Src (Join-Path $root "installer\README.md") `
        -Dst (Join-Path $staging "README.md")

    Get-ChildItem -LiteralPath (Join-Path $srcDemos "Lib") -File | ForEach-Object {
        Test-Pair -Label ("[{0}] Lib/{1}" -f $a, $_.Name) -Src $_.FullName `
            -Dst (Join-Path $staging ("Lib\" + $_.Name))
    }

    foreach ($f in $demos) {
        Test-Pair -Label ("[{0}] Examples/{1}" -f $a, $f.Name) -Src $f.FullName `
            -Dst (Join-Path $dstDemos $f.Name) `
            -Binary:($f.Extension.ToLower() -notin @(".md", ".ark", ".arkskin"))
    }

    Test-Pair -Label ("[{0}] ark.exe" -f $a) `
        -Src (Join-Path $root ("target\" + $info.Triple + "\release\ark.exe")) `
        -Dst (Join-Path $staging "ark.exe") -Binary
    Test-Pair -Label ("[{0}] arkui-designer.exe" -f $a) `
        -Src (Join-Path $root ("target\" + $info.Triple + "\release\arkui-designer.exe")) `
        -Dst (Join-Path $staging "arkui-designer.exe") -Binary
    Test-Pair -Label ("[{0}] arkskin-designer.exe" -f $a) `
        -Src (Join-Path $root ("target\" + $info.Triple + "\release\arkskin-designer.exe")) `
        -Dst (Join-Path $staging "arkskin-designer.exe") -Binary
    Test-Pair -Label ("[{0}] sqlite3.dll (from {1})" -f $a, $info.Sqlite) `
        -Src (Join-Path $root ("vendor\" + $info.Sqlite)) `
        -Dst (Join-Path $staging "sqlite3.dll") -Binary
    # Fuentes Inter que ark.exe registra al arrancar desde {app}\fonts.
    Get-ChildItem -LiteralPath (Join-Path $root "installer\fonts") -File | ForEach-Object {
        Test-Pair -Label ("[{0}] fonts\{1}" -f $a, $_.Name) `
            -Src $_.FullName `
            -Dst (Join-Path $staging ("fonts\" + $_.Name)) -Binary
    }

    # Gate de arquitectura e imports sobre el binario QUE SE EMPAQUETA, no solo
    # sobre target\: es exactamente el .exe que el usuario acaba ejecutando.
    $checkPe = Join-Path $PSScriptRoot "check_pe.ps1"
    if (Test-Path -LiteralPath $checkPe) {
        $peArgs = @("-NoProfile", "-ExecutionPolicy", "Bypass", "-File", $checkPe,
            "-Path", (Join-Path $staging "ark.exe"), "-ExpectArch", $a)
        if ($info.Win7) { $peArgs += "-RequireWin7" }
        & powershell.exe @peArgs
        if ($LASTEXITCODE -ne 0) {
            Write-Host ("PE-FAIL       [{0}] ark.exe no pasa el gate de check_pe.ps1" -f $a)
            $script:peFail++
        }
    } else {
        Write-Warning ("No se encontro tools\check_pe.ps1: se omite el gate de imports de {0}" -f $a)
    }

    # Obsolete files left behind in staging (build_installer.ps1 overwrites but
    # never deletes: see the safe-delete note in that script).
    $expectedDocs = $docNames
    $extraDocs = @(Get-ChildItem -LiteralPath $dstDocs -File -ErrorAction SilentlyContinue |
        Where-Object { $expectedDocs -notcontains $_.Name })
    $expectedDemos = @($demos | ForEach-Object { $_.Name })
    $extraDemos = @(Get-ChildItem -LiteralPath $dstDemos -File -ErrorAction SilentlyContinue |
        Where-Object { $expectedDemos -notcontains $_.Name })
    if ($extraDocs.Count -gt 0 -or $extraDemos.Count -gt 0) {
        Write-Warning ("[{0}] Obsolete files in staging: {1}" -f $a,
            (($extraDocs.Name + $extraDemos.Name) -join ", "))
    }
}

Write-Host ""
Write-Host ("RESUMEN: {0} archivos | {1} byte-identicos | {2} solo-EOL | {3} contenido-DIF | {4} faltantes | {5} PE-FAIL" -f `
    $script:total, $script:identical, $script:eolOnly, $script:contentDiff, $script:missing, $script:peFail)

if ($script:missing -gt 0) {
    Write-Host "RESULTADO: faltan archivos (exit 2)"
    exit 2
}
if ($script:contentDiff -gt 0) {
    Write-Host "RESULTADO: payload obsoleto (exit 1). Ejecuta installer\build_installer.ps1 -SkipBuild"
    exit 1
}
if ($script:peFail -gt 0) {
    Write-Host "RESULTADO: ark.exe no cumple el gate de arquitectura/imports (exit 1). Ver tools\check_pe.ps1"
    exit 1
}
if ($script:eolOnly -gt 0) {
    Write-Host "RESULTADO: solo saltos de linea; el contenido es correcto pero el setup no seria reproducible (exit 3)"
    exit 3
}
Write-Host "RESULTADO: payload 100% reproducible (exit 0)"
exit 0
