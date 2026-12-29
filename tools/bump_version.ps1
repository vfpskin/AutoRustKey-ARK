# tools/bump_version.ps1
# Mantiene UNA sola version de AutoRustKey en los cuatro sellos y la incrementa
# antes de cada release. Editar Cargo.toml a mano deja ark.rc y AutoRustKey.iss
# desincronizados, y build_installer.ps1 aborta por eso.
#
#   powershell -ExecutionPolicy Bypass -File tools\bump_version.ps1
#   powershell -ExecutionPolicy Bypass -File tools\bump_version.ps1 -DryRun
#   powershell -ExecutionPolicy Bypass -File tools\bump_version.ps1 -NewVersion 0.2.0
#   powershell -ExecutionPolicy Bypass -File tools\bump_version.ps1 -Verify
#
# Por defecto incrementa el PATCH (0.1.29 -> 0.1.30). NO se ejecuta en cada
# `cargo build`: installer\build_installer.ps1 lo invoca una sola vez por
# compilacion completa de los dos instaladores. Asi dos builds del mismo codigo
# siguen produciendo el mismo binario (payload reproducible) y los tests no
# cambian la version. `A_ARKVersion` lee esa version del binario compilado.
#
# NO toca las notas de trabajo: ahi las versiones son HISTORIAL de releases.
#
# ASCII-only a proposito: PowerShell 5.1 lee un .ps1 sin BOM como ANSI y
# corrompe los acentos. Conserva el BOM de cada fichero que reescribe.

param(
    [string]$NewVersion = "",
    [switch]$DryRun,
    [switch]$Verify,
    [switch]$Quiet
)

$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot

$cargoPath = Join-Path $root "Cargo.toml"
$lockPath  = Join-Path $root "Cargo.lock"
$rcPath    = Join-Path $root "crates\ark-cli\ark.rc"
$issPath   = Join-Path $root "installer\AutoRustKey.iss"

function Test-Bom([string]$path) {
    $b = [System.IO.File]::ReadAllBytes($path)
    return ($b.Length -ge 3 -and $b[0] -eq 239 -and $b[1] -eq 187 -and $b[2] -eq 191)
}
function Read-Stamp([string]$path) {
    if (-not (Test-Path -LiteralPath $path)) { throw "No existe el sello: $path" }
    $enc = [System.Text.UTF8Encoding]::new((Test-Bom $path))
    return [System.IO.File]::ReadAllText($path, $enc)
}
function Write-Stamp([string]$path, [string]$text) {
    $enc = [System.Text.UTF8Encoding]::new((Test-Bom $path))
    [System.IO.File]::WriteAllText($path, $text, $enc)
}
function Say([string]$msg) {
    if (-not $Quiet) { Write-Host $msg }
}

# --- Version vigente: siempre [workspace.package] version de Cargo.toml -------
$cargoText = Read-Stamp $cargoPath
$m = [regex]::Match($cargoText, '(?m)^\s*version\s*=\s*"(\d+)\.(\d+)\.(\d+)"')
if (-not $m.Success) { throw "No se pudo leer [workspace.package] version de Cargo.toml" }
$major = [int]$m.Groups[1].Value
$minor = [int]$m.Groups[2].Value
$patch = [int]$m.Groups[3].Value
$old = "$major.$minor.$patch"
$crates = @(Get-ChildItem -Path (Join-Path $root "crates\*\Cargo.toml") | ForEach-Object { $_.Directory.Name })
$members = $crates.Count
$crateNames = $crates -join "|"
if ($members -lt 1) { throw "No se pudo contar los crates del workspace" }

if ([string]::IsNullOrWhiteSpace($NewVersion)) {
    $nMajor = $major
    $nMinor = $minor
    $nPatch = $patch + 1
} else {
    $nv = [regex]::Match($NewVersion, '^(\d+)\.(\d+)\.(\d+)$')
    if (-not $nv.Success) { throw "-NewVersion debe tener formato x.y.z (ej. 0.2.0)" }
    $nMajor = [int]$nv.Groups[1].Value
    $nMinor = [int]$nv.Groups[2].Value
    $nPatch = [int]$nv.Groups[3].Value
}
$new = "$nMajor.$nMinor.$nPatch"

# --- Comprobacion de coherencia de los cinco sellos ---------------------------
# Se usa en -Verify (antes de compilar con la version actual) y al final del
# bump (para confirmar que ningun sello se quedo atras).
function Get-StampProblems([string]$v, [int]$ma, [int]$mi, [int]$pa) {
    $p = @()
    $e = [regex]::Escape($v)
    $quad = "$ma,$mi,$pa,0"

    if (-not [regex]::IsMatch((Read-Stamp $cargoPath),
            '(?m)^\s*version\s*=\s*"' + $e + '"')) {
        $p += "Cargo.toml no declara $v"
    }
    $lock = Read-Stamp $lockPath
    $found = [regex]::Matches($lock,
        '(?m)name = "(?:' + $crateNames + ')"\r?\nversion = "([^"]+)"')
    $versions = @($found | ForEach-Object { $_.Groups[1].Value })
    if ($versions.Count -ne $members -or @($versions | Where-Object { $_ -ne $v }).Count -gt 0) {
        $p += "Cargo.lock: $($versions.Count)/$members crates no declaran $v"
    }
    $rc = Read-Stamp $rcPath
    if (-not [regex]::IsMatch($rc, 'FILEVERSION\s+' + [regex]::Escape($quad))) {
        $p += "ark.rc: FILEVERSION no es $quad"
    }
    if (-not [regex]::IsMatch($rc, 'VALUE "ProductVersion",\s+"' + $e + '"')) {
        $p += "ark.rc: ProductVersion no es $v"
    }
    if (-not [regex]::IsMatch($rc, 'VALUE "FileVersion",\s+"' + $e + '\.0"')) {
        $p += "ark.rc: FileVersion no es $v.0"
    }
    if (-not [regex]::IsMatch((Read-Stamp $issPath),
            '#define MyAppVersion\s+"' + $e + '"')) {
        $p += "AutoRustKey.iss: MyAppVersion no es $v"
    }
    return $p
}

if ($Verify) {
    $problems = @(Get-StampProblems $old $major $minor $patch)
    if (-not [string]::IsNullOrWhiteSpace($NewVersion) -and $old -ne $NewVersion) {
        $problems += "la version vigente es $old, no $NewVersion"
    }
    if ($problems.Count -gt 0) {
        throw ("Sellos de version desincronizados: " + ($problems -join "; "))
    }
    Say "Version $old coherente en los 4 sellos ($members crates en Cargo.lock)."
    return
}

if ($new -eq $old) {
    Say "Version $old ya vigente; no hay nada que incrementar."
    return
}

Say "==> Bump de version: $old -> $new ($members crates)"

# --- Reescritura --------------------------------------------------------------
# Expected = -1 significa "al menos una coincidencia" (el .md tiene varias).
function Set-Stamp([string]$path, [string]$pattern, [string]$replacement,
                   [string]$label, [int]$expected) {
    $text = Read-Stamp $path
    $hits = [regex]::Matches($text, $pattern).Count
    if ($hits -eq 0) { throw "$label : no se encontro ninguna coincidencia de version" }
    if ($expected -ge 0 -and $hits -ne $expected) {
        throw "$label : se esperaban $expected coincidencias y hay $hits"
    }
    $updated = [regex]::Replace($text, $pattern, $replacement)
    if ($DryRun) {
        Say "  [dry-run] $label : $hits coincidencias"
    } else {
        Write-Stamp $path $updated
        Say "  $label : $hits coincidencias"
    }
}

$escOld = [regex]::Escape($old)
$quadOld = "$major,$minor,$patch,0"
$quadNew = "$nMajor,$nMinor,$nPatch,0"

# 1) Cargo.toml: solo la linea de [workspace.package] (hay una sola).
Set-Stamp $cargoPath ('(?m)^(\s*version\s*=\s*")' + $escOld + '(")') `
    ('${1}' + $new + '${2}') "Cargo.toml" 1
# 2) Cargo.lock: SOLO los paquetes del workspace (las carpetas de crates\). Un reemplazo global podria cambiar
#    la version de una dependencia externa que casualmente coincida.
Set-Stamp $lockPath ('(?m)(name = "(?:' + $crateNames + ')"\r?\nversion = ")' + $escOld + '(")') `
    ('${1}' + $new + '${2}') "Cargo.lock" $members
# 3) ark.rc: VERSIONINFO usa cuatro numeros con comas; los VALUE usan puntos.
Set-Stamp $rcPath ([regex]::Escape($quadOld)) $quadNew "ark.rc (FILE/PRODUCTVERSION)" 2
Set-Stamp $rcPath $escOld $new "ark.rc (comentario + VALUE)" -1
# 4) .iss: el define de respaldo, para quien compile ISCC a mano.
Set-Stamp $issPath ('(#define MyAppVersion\s*")' + $escOld + '(")') `
    ('${1}' + $new + '${2}') "AutoRustKey.iss" 1

if ($DryRun) {
    Say "==> DryRun: no se escribio ningun archivo."
    return
}

$problems = @(Get-StampProblems $new $nMajor $nMinor $nPatch)
if ($problems.Count -gt 0) {
    throw ("El bump quedo incompleto: " + ($problems -join "; "))
}
Say "==> Version $new verificada en los 4 sellos. A_ARKVersion la devolvera al recompilar."
