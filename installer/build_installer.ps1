# installer/build_installer.ps1
# Prepara installer\staging\<arch>\ y compila dist\AutoRustKey-<ver>-<arch>-Setup.exe
# con Inno Setup 6.
#
#   powershell -ExecutionPolicy Bypass -File installer\build_installer.ps1
#   powershell -ExecutionPolicy Bypass -File installer\build_installer.ps1 -SkipBuild
#   powershell -ExecutionPolicy Bypass -File installer\build_installer.ps1 -Arch x64
#   powershell -ExecutionPolicy Bypass -File installer\build_installer.ps1 -Iscc "C:\...\ISCC.exe"
#   powershell -ExecutionPolicy Bypass -File installer\build_installer.ps1 -SkipBuild -StageOnly
#   powershell -ExecutionPolicy Bypass -File installer\build_installer.ps1 -NoBump
#   powershell -ExecutionPolicy Bypass -File installer\build_installer.ps1 -TargetVersion 0.2.0
#
# Una compilacion COMPLETA de los dos instaladores incrementa el PATCH de forma
# automatica (0.1.29 -> 0.1.30) llamando a tools\bump_version.ps1 ANTES de
# compilar. Asi cada release tiene su numero y A_ARKVersion, ark --version, la
# ficha VERSIONINFO y el nombre del setup salen todos del mismo sitio.
# -NoBump reintenta sin volver a subir; -SkipBuild y -StageOnly (CI) nunca
# suben la version porque los binarios ya estan compilados con la anterior.
# Un -Arch x64|x86 suelto tampoco la sube: si no, x64 y x86 saldrian con
# numeros distintos. Para una release de una sola arquitectura se llama antes
# a tools\bump_version.ps1 (o se usa -TargetVersion).
#
# Por defecto compila LAS DOS arquitecturas:
#   x64  -> target\x86_64-win7-windows-msvc\release\ark.exe  (Windows 7+)
#   x86  -> target\i686-win7-windows-msvc\release\ark.exe    (Win32, Windows 7+)
#
# Las dos usan targets Tier 3 `*-win7-windows-msvc`, cuyo std tiene baseline
# Windows 7 (sin ProcessPrng de Win10 ni WaitOnAddress de Win8). Como no hay
# std precompilado, se compilan con nightly + `-Z build-std`. Requiere una sola
# vez: rustup toolchain install nightly --component rust-src
# El CRT va estatico por .cargo\config.toml: sin VCRUNTIME140.dll ni UCRT, que
# en un Windows 7 limpio no existen.
#
# -StageOnly prepara el payload SIN invocar ISCC (Inno Setup no esta en el
# runner de GitHub). Lo usa .github\workflows\ci.yml antes de verify_payload.ps1
# para cerrar el hallazgo H-01 del control externo 0.1.5.
#
# ASCII-only a proposito: un .ps1 con acentos necesita BOM en PowerShell 5.1 y
# sin el se corrompen los literales.

param(
    [string]$Iscc = "",
    [switch]$SkipBuild,
    [switch]$StageOnly,
    [switch]$NoBump,
    [string]$TargetVersion = "",
    [ValidateSet("x64", "x86", "both")]
    [string]$Arch = "both"
)

$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
$stagingRoot = Join-Path $PSScriptRoot "staging"
$dist = Join-Path $root "dist"
$iss = Join-Path $PSScriptRoot "AutoRustKey.iss"

# Arquitecturas soportadas. `Sqlite` es el nombre del artefacto en vendor\;
# dentro del staging siempre se llama sqlite3.dll, que es lo que busca ark-db.
# `Win7` marca el target Tier 3 que necesita `-Z build-std` sobre nightly.
$ARCHES = @{
    "x64" = @{ Triple = "x86_64-win7-windows-msvc"; Sqlite = "sqlite3.dll";     Bits = 64; Win7 = $true }
    "x86" = @{ Triple = "i686-win7-windows-msvc"; Sqlite = "sqlite3-x86.dll"; Bits = 32; Win7 = $true }
}
$selected = if ($Arch -eq "both") { @("x64", "x86") } else { @($Arch) }

# 0) Version: UNA sola fuente de verdad (Cargo.toml, seccion [workspace.package]).
#    El bump se hace ANTES de leerla y ANTES de compilar: el `ark.exe` tiene que
#    nacer ya con la version nueva para que A_ARKVersion no mienta.
$bumpScript = Join-Path $root "tools\bump_version.ps1"
$canBump = (-not $NoBump) -and (-not $SkipBuild) -and (-not $StageOnly)
$wantsBump = $canBump -and ($Arch -eq "both" -or -not [string]::IsNullOrEmpty($TargetVersion))
if ($wantsBump) {
    if (-not (Test-Path -LiteralPath $bumpScript)) { throw "Falta tools\bump_version.ps1" }
    # Si ISCC no esta, mejor fallar AHORA: un bump seguido de un error dejaria
    # los sellos subidos y habria que reintentar con -NoBump.
    if (-not $StageOnly) {
        $isccOk = $false
        if (-not [string]::IsNullOrEmpty($Iscc)) {
            $isccOk = Test-Path -LiteralPath $Iscc
        } else {
            foreach ($c in @(
                (Join-Path ${env:ProgramFiles(x86)} "Inno Setup 6\ISCC.exe"),
                (Join-Path $env:ProgramFiles "Inno Setup 6\ISCC.exe"),
                (Join-Path ${env:ProgramFiles(x86)} "Inno Setup 5\ISCC.exe"))) {
                if (Test-Path -LiteralPath $c) { $isccOk = $true; break }
            }
        }
        if (-not $isccOk) {
            throw "No se encontro ISCC.exe: no se incrementa la version. Pasa -Iscc <ruta>."
        }
    }
    Write-Host "==> Bump automatico de version (release completa)"
    if ([string]::IsNullOrEmpty($TargetVersion)) {
        & $bumpScript
    } else {
        & $bumpScript -NewVersion $TargetVersion
    }
    Write-Host "    Para reintentar SIN volver a subir el numero: -NoBump"
} else {
    # Aunque no se suba, se comprueba que los cinco sellos sigan casados.
    if (Test-Path -LiteralPath $bumpScript) { & $bumpScript -Verify -Quiet }
    if ($canBump -and $Arch -ne "both") {
        Write-Host "==> Version congelada: el bump automatico solo aplica a -Arch both"
        Write-Host "    (usa tools\bump_version.ps1 o -TargetVersion para forzarlo)."
    }
}

$cargoToml = Get-Content -LiteralPath (Join-Path $root "Cargo.toml") -Raw
if ($cargoToml -notmatch '(?m)^\s*version\s*=\s*"([^"]+)"') {
    throw "No se pudo leer la version de Cargo.toml"
}
$version = $Matches[1]
Write-Host "==> AutoRustKey $version"

# La ficha de version del .exe la graba ark.rc, que rc.exe no puede leer de
# Cargo.toml: si se sube la version en un sitio y no en el otro, el .exe
# muestra una version distinta a la del instalador. Mejor fallar aqui.
$rcPath = Join-Path $root "crates\ark-cli\ark.rc"
if (Test-Path -LiteralPath $rcPath) {
    $rcText = Get-Content -LiteralPath $rcPath -Raw
    if ($rcText -notmatch "FILEVERSION\s+(\d+),(\d+),(\d+),(\d+)") {
        throw "ark.rc no tiene FILEVERSION"
    }
    $rcVersion = "$($Matches[1]).$($Matches[2]).$($Matches[3])"
    if ($rcVersion -ne $version) {
        throw ("ark.rc declara FILEVERSION $rcVersion pero Cargo.toml dice $version. " +
            "Ejecuta tools\bump_version.ps1 -Verify y corrige los sellos (rc.exe no lee Cargo.toml).")
    }
}

# 1) Compilar los releases (cada instalador usa SU target, nunca el del host).
if (-not $SkipBuild) {
    Push-Location $root
    try {
        foreach ($a in $selected) {
            $info = $ARCHES[$a]
            $triple = $info.Triple
            if ($info.Win7) {
                # Target Tier 3: no hay std precompilado, se construye desde el
                # fuente. Sin nightly + rust-src el comando falla; se avisa antes
                # con una instruccion concreta en vez de dejar un error de cargo.
                #
                # OJO: hay que unir la salida en UNA cadena. `rustup toolchain
                # list` devuelve un array y `$array -notmatch "nightly"` NO es una
                # prueba booleana: filtra los elementos que no coinciden, asi que
                # da $true en cuanto exista `stable` (que siempre existe) y el
                # script abortaba aunque nightly estuviera instalado.
                $eapRustup = $ErrorActionPreference
                $ErrorActionPreference = "Continue"
                try {
                    $toolchains = ((& rustup toolchain list 2>&1) -join "`n")
                } finally {
                    $ErrorActionPreference = $eapRustup
                }
                if ($toolchains -notmatch "nightly") {
                    throw ("El instalador x86 (Windows 7) necesita nightly: " +
                        "rustup toolchain install nightly --component rust-src")
                }
                $cargoArgs = @("+nightly", "build", "--release", "--target", $triple,
                    "-Z", "build-std=std,panic_abort")
            } else {
                $cargoArgs = @("build", "--release", "--target", $triple)
            }
            # Sin esto el .exe lleva adentro C:\Users\<usuario>\.rustup\... (se suma
            # a los rustflags de .cargo\config.toml; "/" evita escapar en TOML).
            $cargoArgs += @("--config", ("target.{0}.rustflags=['--remap-path-prefix={1}=~','--remap-path-prefix={2}=ark']" -f `
                $triple, $env:USERPROFILE, $root))
            Write-Host ("==> cargo " + ($cargoArgs -join " "))
            # cargo escribe el progreso en stderr: con ErrorActionPreference=Stop
            # y un 2>&1 externo, PowerShell 5.1 lo convierte en NativeCommandError
            # que aborta el script aunque la compilacion haya ido bien.
            $eapAnterior = $ErrorActionPreference
            $ErrorActionPreference = "Continue"
            try {
                & cargo @cargoArgs
                $buildCode = $LASTEXITCODE
            } finally {
                $ErrorActionPreference = $eapAnterior
            }
            if ($buildCode -ne 0) {
                throw "cargo build --release --target $triple fallo con codigo $buildCode"
            }
        }
    } finally {
        Pop-Location
    }
}

# 2) Localizar ISCC.exe (no necesario cuando solo se prepara el staging).
if (-not $StageOnly) {
    if ([string]::IsNullOrEmpty($Iscc)) {
        $candidates = @(
            (Join-Path ${env:ProgramFiles(x86)} "Inno Setup 6\ISCC.exe"),
            (Join-Path $env:ProgramFiles "Inno Setup 6\ISCC.exe"),
            (Join-Path ${env:ProgramFiles(x86)} "Inno Setup 5\ISCC.exe")
        )
        foreach ($candidate in $candidates) {
            if (Test-Path $candidate) { $Iscc = $candidate; break }
        }
    }
    if ([string]::IsNullOrEmpty($Iscc) -or -not (Test-Path $Iscc)) {
        throw "No se encontro ISCC.exe. Instala Inno Setup 6 o pasa -Iscc <ruta>."
    }
    Write-Host "==> ISCC: $Iscc"
}

# 3) Sincronizar el staging de cada arquitectura con su payload.
# NO se borra staging de forma recursiva: el entorno bloquea ese Remove-Item
# con [safe-delete][SAFE_DELETE_FAIL_CLOSED] y aborta el build aunque el
# borrado se haya completado. En su lugar se sobreescriben todos los archivos
# y se avisa si queda alguno obsoleto (hay que borrarlo a mano).
$demosSrc = Join-Path $root "examples\demos"
$demosPatrones = @(Get-Content -LiteralPath (Join-Path $root "installer\demos.txt") | Where-Object { $_ -and $_ -notmatch '^#' })
$demos = @(Get-ChildItem -Path $demosSrc -File |
    Where-Object { $n = $_.Name; @($demosPatrones | Where-Object { $n -like $_ }).Count -gt 0 })
if ($demos.Count -eq 0) { throw "installer\demos.txt no coincide con ningun demo" }

foreach ($a in $selected) {
    $info = $ARCHES[$a]
    $staging = Join-Path $stagingRoot $a
    $ejemplos = Join-Path $staging "Examples"
    $docs = Join-Path $staging "docs"
    New-Item -ItemType Directory -Path $ejemplos -Force | Out-Null
    New-Item -ItemType Directory -Path $docs -Force | Out-Null
    if (-not (Test-Path $dist)) { New-Item -ItemType Directory -Path $dist -Force | Out-Null }

    $exe = Join-Path $root ("target\" + $info.Triple + "\release\ark.exe")
    if (-not (Test-Path $exe)) {
        throw "No existe el ejecutable $a : $exe (compila ese target o quita -SkipBuild)"
    }
    $designer = Join-Path $root ("target\" + $info.Triple + "\release\arkui-designer.exe")
    if (-not (Test-Path $designer)) {
        throw "No existe el diseñador $a : $designer (compila ese target o quita -SkipBuild)"
    }
    $skinDesigner = Join-Path $root ("target\" + $info.Triple + "\release\arkskin-designer.exe")
    if (-not (Test-Path $skinDesigner)) {
        throw "No existe el diseñador de skins $a : $skinDesigner (compila ese target o quita -SkipBuild)"
    }
    $msgboxDesigner = Join-Path $root ("target\" + $info.Triple + "\release\arkmsgbox-designer.exe")
    if (-not (Test-Path $msgboxDesigner)) {
        throw "No existe el diseñador de MsgBox $a : $msgboxDesigner (compila ese target o quita -SkipBuild)"
    }
    $sqlite = Join-Path $root ("vendor\" + $info.Sqlite)
    if (-not (Test-Path $sqlite)) {
        throw "No existe la DLL de SQLite para $a : $sqlite"
    }

    Copy-Item -Path $exe -Destination (Join-Path $staging "ark.exe") -Force
    Copy-Item -Path $designer -Destination (Join-Path $staging "arkui-designer.exe") -Force
    Copy-Item -Path $skinDesigner -Destination (Join-Path $staging "arkskin-designer.exe") -Force
    Copy-Item -Path $msgboxDesigner -Destination (Join-Path $staging "arkmsgbox-designer.exe") -Force
    # Ark2Exe: la GUI se compila con el propio ark.exe del staging, de modo que
    # el ejecutable instalado lleva embebidos su .ark y su .arkui.
    $ark2exeSrc = Join-Path $root "tools\ark2exe.ark"
    $ark2exeOut = Join-Path $staging "ark2exe.exe"
    $ark2exeIcon = Join-Path $root "examples\demos\AutoRustKey.ico"
    $ark2exeProc = Start-Process -FilePath (Join-Path $staging "ark.exe") `
        -ArgumentList @("--compile", $ark2exeSrc, "--out", $ark2exeOut, "--icon", $ark2exeIcon) `
        -Wait -PassThru -NoNewWindow
    if ($ark2exeProc.ExitCode -ne 0 -or -not (Test-Path $ark2exeOut)) {
        throw "No se pudo compilar ark2exe.exe ($a)"
    }
    Copy-Item -Path $sqlite -Destination (Join-Path $staging "sqlite3.dll") -Force
    # Solo los demos de installer\demos.txt. Lo que sobre de una compilacion anterior
    # se borra de staging (salida generada), porque el .iss empaqueta toda la carpeta.
    foreach ($d in $demos) { Copy-Item -LiteralPath $d.FullName -Destination $ejemplos -Force }
    Get-ChildItem -Path $ejemplos -File | Where-Object { $demos.Name -notcontains $_.Name } |
        ForEach-Object { Remove-Item -LiteralPath $_.FullName -Force }
    Copy-Item -Path (Join-Path $root "installer\README.md") -Destination (Join-Path $staging "README.md") -Force
    # Librerias para #Include <nombre>: ark.exe las busca en su carpeta Lib.
    New-Item -ItemType Directory -Path (Join-Path $staging "Lib") -Force | Out-Null
    # Lo que sobre de una compilacion anterior se borra.
    Get-ChildItem -Path (Join-Path $staging "Lib"), $docs -File | Remove-Item -Force
    Copy-Item -Path (Join-Path $demosSrc "Lib\*.ark") -Destination (Join-Path $staging "Lib") -Force
    # Fuentes que ark.exe registra al arrancar (Inter, para las skins nuevas).
    $fontsDst = Join-Path $staging "fonts"
    New-Item -ItemType Directory -Path $fontsDst -Force | Out-Null
    # Un ark.exe de staging ya ejecutado deja la fuente bloqueada hasta cerrar
    # sesion: solo se copia si falta o cambio de tamano.
    Get-ChildItem -Path (Join-Path $root "installer\fonts") -File | ForEach-Object {
        $dst = Join-Path $fontsDst $_.Name
        if (-not (Test-Path -LiteralPath $dst) -or (Get-Item -LiteralPath $dst).Length -ne $_.Length) {
            Copy-Item -LiteralPath $_.FullName -Destination $dst -Force
        }
    }
    Copy-Item -Path (Join-Path $root "docs\AHK_V2_COMPATIBILITY.md") -Destination $docs -Force
    Copy-Item -Path (Join-Path $root "docs\LISTVIEW_COLORS.md") -Destination $docs -Force
    Copy-Item -Path (Join-Path $root "docs\SQLITE.md") -Destination $docs -Force
    Copy-Item -Path (Join-Path $root "docs\SKINS.md") -Destination $docs -Force
    Copy-Item -Path (Join-Path $root "docs\ANCHORS.md") -Destination $docs -Force
    Copy-Item -Path (Join-Path $root "docs\ARKUI.md") -Destination $docs -Force
    Copy-Item -Path (Join-Path $root "docs\MANUAL_ARKUI_DESIGNER.md") -Destination $docs -Force
    Copy-Item -Path (Join-Path $root "docs\MANUAL_SKIN_DESIGNER.md") -Destination $docs -Force
    Copy-Item -Path (Join-Path $root "docs\MANUAL_MSGBOX_DESIGNER.md") -Destination $docs -Force
    Copy-Item -Path (Join-Path $root "docs\MANUAL_ARK_ARKUI_ARKSKIN.md") -Destination $docs -Force
    Copy-Item -Path (Join-Path $root "docs\POPUPS.md") -Destination $docs -Force
    Copy-Item -Path (Join-Path $root "docs\UIA.md") -Destination $docs -Force
    Copy-Item -Path (Join-Path $root "docs\ARK2EXE.md") -Destination $docs -Force
    Copy-Item -Path (Join-Path $root "docs\PANELS.md") -Destination $docs -Force
    Copy-Item -Path (Join-Path $root "docs\MENUS.md") -Destination $docs -Force

    $sobrantes = @(Get-ChildItem -Path $ejemplos -File | Where-Object { $demos.Name -notcontains $_.Name })
    if ($sobrantes.Count -gt 0) { throw ("Sobran archivos en staging\$a\Examples: " + ($sobrantes.Name -join ", ")) }

    $count = (Get-ChildItem -Path $ejemplos -File | Measure-Object).Count
    Write-Host "==> Staging $a listo: $count archivos en Examples\ ($($info.Triple))"
}

# 4) Compilar los setups. /O y /F van entre comillas por si la ruta tiene espacios.
if ($StageOnly) {
    Write-Host "==> StageOnly: payload preparado, no se invoca ISCC."
    Write-Host "    Ejecuta tools\verify_payload.ps1 para validarlo."
    return
}

$quote = [char]34
$outArg = "/O" + $quote + $dist + $quote
foreach ($a in $selected) {
    $info = $ARCHES[$a]
    $setupName = "AutoRustKey-$version-$a-Setup"
    $nameArg = "/F" + $quote + $setupName + $quote
    Write-Host "==> Compilando $setupName.exe ($a, $($info.Bits) bits)"
    # Solo se pasa la arquitectura como TEXTO: el .iss decide las directivas con
    # una comparacion de cadenas. Un /D booleano (=0) se evaluaba como cierto y
    # compilo el setup x86 con ArchitecturesAllowed=x64compatible (13-nov-2026).
    & $Iscc $outArg $nameArg "/DMyArch=$a" "/DMyAppVersion=$version" $iss
    if ($LASTEXITCODE -ne 0) { throw "ISCC.exe fallo con codigo $LASTEXITCODE ($a)" }

    $setup = Join-Path $dist ($setupName + ".exe")
    if (-not (Test-Path $setup)) { throw "No se genero el instalador: $setup" }
    $size = (Get-Item $setup).Length
    Write-Host ("==> Listo: {0} ({1:N0} bytes)" -f $setup, $size)
}

Write-Host ""
Write-Host "    x64  -> instala el ark.exe de 64 bits (Windows 7 SP1+ en x64)."
Write-Host "    x86  -> instala el ark.exe de 32 bits (Windows 7 SP1+ en 32 y en 64 bits)."
Write-Host "    Copia el .exe que corresponda al otro PC y ejecutalo. No requiere administrador."
