# tools\probe_icono_exe.ps1
# Comprueba que el .exe lleva el icono oficial y la ficha de version, y saca el
# icono a PNG para poder mirarlo.
#
#   powershell -ExecutionPolicy Bypass -File tools\probe_icono_exe.ps1
#   ... -Exe "C:\ruta\ark.exe" -Out "C:\ruta\icono.png"
#
# Existe porque `cargo build` no avisa si el recurso no se incrusto: sin esto,
# un .exe sin icono se descubre al mirarlo en el Explorador.

param(
    [string]$Exe = "",
    [string]$Out = ""
)

$ErrorActionPreference = "Stop"
Add-Type -AssemblyName System.Drawing

$root = Split-Path -Parent $PSScriptRoot
if ([string]::IsNullOrEmpty($Exe)) { $Exe = Join-Path $root "target\release\ark.exe" }
if ([string]::IsNullOrEmpty($Out)) { $Out = Join-Path $root "target\exe_icon.png" }

if (-not (Test-Path $Exe)) {
    Write-Output "NO EXISTE: $Exe"
    exit 2
}

$v = (Get-Item $Exe).VersionInfo
# La version esperada se deriva de Cargo.toml para que esta sonda no se quede
# vieja en cada bump: `ark.rc` hay que editarlo a mano (rc.exe NO lee
# Cargo.toml), pero este script SI puede leerlo. Valor literal como red de
# seguridad si el parseo falla.
$version = "0.1.2"
$lineaVersion = Select-String -Path (Join-Path $root "Cargo.toml") -Pattern '^\s*version\s*=\s*"(\d+\.\d+\.\d+)"' | Select-Object -First 1
if ($lineaVersion) { $version = $lineaVersion.Matches[0].Groups[1].Value }
$esperado = @{
    ProductName  = "AutoRustKey"
    FileVersion  = "$version.0"
}
$fallos = 0
foreach ($clave in $esperado.Keys) {
    # Inno Setup rellena los campos con espacios a ancho fijo: recortar siempre.
    $valor = "$($v.$clave)".Trim()
    if ($valor -eq $esperado[$clave]) {
        Write-Output ("ok     {0,-14} {1}" -f $clave, $valor)
    } else {
        Write-Output ("FALLO  {0,-14} '{1}' (esperado '{2}')" -f $clave, $valor, $esperado[$clave])
        $fallos++
    }
}

$icono = [System.Drawing.Icon]::ExtractAssociatedIcon($Exe)
if ($null -eq $icono) {
    Write-Output "FALLO  icono          el .exe no tiene icono asociado"
    $fallos++
} else {
    Write-Output ("ok     {0,-14} {1}x{2} -> {3}" -f "icono", $icono.Width, $icono.Height, $Out)
    $bmp = $icono.ToBitmap()
    $bmp.Save($Out, [System.Drawing.Imaging.ImageFormat]::Png)
    $bmp.Dispose()
    $icono.Dispose()
}

if ($fallos -eq 0) {
    Write-Output "RESUMEN: recursos del .exe OK"
    exit 0
}
Write-Output "RESUMEN: $fallos fallo(s)"
exit 1
