# tools/build_all.ps1
# P-46: un solo comando compila los DOS perfiles.
#
#   target\debug\ark.exe    -> lo usan los arneses (test_valores,
#                              test_ahkv2_gui_compat) y las sondas
#   target\release\ark.exe  -> lo abre el .ark de doble clic y lo incrusta
#                              el instalador
#
# Compilar solo en debug deja el .ark de doble clic con codigo viejo, y el
# sintoma es "unknown function" en funciones que si existen. De ahi este script.
#
#   powershell -ExecutionPolicy Bypass -File tools\build_all.ps1
#   ... -SkipTests        no ejecuta cargo test
#   ... -Installer        ademas regenera dist\AutoRustKey-0.1.15-{x64,x86}-Setup.exe

param(
    [switch]$SkipTests,
    [switch]$Installer
)

$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot

function Invoke-Cargo {
    param(
        [Parameter(Mandatory = $true)][string[]]$CargoArgs,
        [string]$Que = ""
    )
    Write-Host "==> cargo $($CargoArgs -join ' ')  ($Que)"
    Push-Location $root
    try {
        # cargo escribe el progreso en stderr: con ErrorActionPreference=Stop y
        # un 2>&1 externo, PowerShell 5.1 lo convierte en NativeCommandError y
        # aborta aunque la compilacion haya ido bien.
        $eap = $ErrorActionPreference
        $ErrorActionPreference = "Continue"
        try {
            & cargo @CargoArgs
            $code = $LASTEXITCODE
        } finally {
            $ErrorActionPreference = $eap
        }
    } finally {
        Pop-Location
    }
    if ($code -ne 0) { throw "cargo $($CargoArgs -join ' ') fallo con codigo $code" }
}

# 0) Un .exe en ejecucion no se puede sobreescribir.
Get-Process ark -ErrorAction SilentlyContinue | Stop-Process -Force
Start-Sleep -Milliseconds 300

# 1) Tests, debug y release.
if (-not $SkipTests) {
    Invoke-Cargo -CargoArgs @("test", "--workspace") -Que "tests"
}
Invoke-Cargo -CargoArgs @("build") -Que "debug: arneses y sondas"
Invoke-Cargo -CargoArgs @("build", "--release") -Que "release: doble clic e instalador"

# 2) Resumen con fecha: asi se ve que los DOS perfiles se refrescaron.
foreach ($perfil in @("debug", "release")) {
    $exe = Join-Path $root "target\$perfil\ark.exe"
    if (-not (Test-Path $exe)) { throw "No existe $exe" }
    $item = Get-Item $exe
    Write-Host ("    {0,-7} {1}  {2:N0} bytes" -f $perfil, $item.LastWriteTime.ToString("yyyy-MM-dd HH:mm:ss"), $item.Length)
}

# 3) Instalador, si se pide. -SkipBuild porque el release ya esta hecho aqui.
if ($Installer) {
    # Ojo: build_installer.ps1 vive en installer\, no en tools\.
    $buildInstaller = Join-Path $root "installer\build_installer.ps1"
    if (-not (Test-Path $buildInstaller)) { throw "No existe $buildInstaller" }
    Write-Host "==> instalador"
    & $buildInstaller -SkipBuild
    if (-not $?) { throw "build_installer.ps1 fallo" }
}

Write-Host "OK"
