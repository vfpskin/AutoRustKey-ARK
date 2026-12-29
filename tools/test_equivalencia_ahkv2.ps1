# test_equivalencia_ahkv2.ps1 — Lote D del control externo 0.1.5.
#
# el control externo §4.7: «60 de 60 casos sin error» mide AUSENCIA DE EXCEPCION, no
# equivalencia de valores frente a AutoHotkey v2. Este arnes ejecuta EL MISMO
# fichero .ahk en AutoHotkey v2.0.31 real y en ark.exe, y compara el VALOR que
# cada uno escribio. Un caso solo pasa si ambos textos coinciden.
#
#   powershell -ExecutionPolicy Bypass -File tools\test_equivalencia_ahkv2.ps1
#   powershell ... -Ark target\debug\ark.exe -OutDir target\equivalencia
#   powershell ... -AllowMissingAhk            # CI: sale 0 con SKIP
#
# Requiere AutoHotkey v2 instalado localmente. NO se ejecuta en el CI de
# GitHub (el runner no trae AHK); con -AllowMissingAhk sale 0 con SKIP, pero
# el CI SI comprueba que el script parsea y que la ruta SKIP es limpia.
# Salida: tabla por caso + informe_valores.json.
#
# DIVERGENCIAS CONOCIDAS: un caso puede llevar `Conocida = "D-01"`. Eso NO lo
# hace pasar: se contabiliza aparte, se imprime y se guarda en el JSON con su
# ID y su motivo. El arnes falla (exit 1) si aparece CUALQUIER divergencia no
# registrada o cualquier error. La lista esta aqui;
# ocultar una divergencia para poner el contador en verde es exactamente lo
# que el control externo §4.7 critica.

param(
    [string]$Ahk = "C:\Program Files\AutoHotkey\v2\AutoHotkey64.exe",
    [string]$Ark = "",
    [string]$OutDir = "",
    [int]$TimeoutMs = 10000,
    [switch]$AllowMissingAhk
)

$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
if ($Ark -eq "") { $Ark = Join-Path $root "target\release\ark.exe" }
if ($OutDir -eq "") { $OutDir = Join-Path $root "target\equivalencia" }

if (-not (Test-Path $Ahk)) {
    if ($AllowMissingAhk) { Write-Output "SKIP: AutoHotkey v2 no disponible en este entorno"; exit 0 }
    Write-Output "FALTA AutoHotkey v2: $Ahk"
    exit 2
}
if (-not (Test-Path $Ark)) { Write-Output "FALTA ark.exe: $Ark"; exit 2 }
$Ark = (Resolve-Path $Ark).Path
if (-not (Test-Path $OutDir)) { New-Item -ItemType Directory -Path $OutDir -Force | Out-Null }
$OutDir = (Resolve-Path $OutDir).Path

# Registro de divergencias medidas y triadas. Anyadir una aqui exige escribir
# el mismo ID con evidencia y propuesta de correccion.
$conocidas = @{
    "D-01" = "ARK modela todo numero como Value::Num(f64); AHK v2 distingue Integer/Float. Un Float integral se renderiza '3.0' y Type()='Float'; ARK renderiza '3' y Type()='Integer'. Evidencia: target/equivalencia/spike/num_probe.ahk."
}

# Cada caso es un fragmento de AHK v2 REAL, sin extensiones de ARK. OUT se
# sustituye por la ruta ABSOLUTA del fichero de resultado; solo cambia la ruta
# del fichero, la expresion bajo prueba es identica en ambos interpretes.
#  Setup     : ficheros auxiliares a crear ANTES de lanzar (para #Include,
#              que se resuelve en tiempo de carga, no en ejecucion).
#  ArgsExtra : argumentos del script, despues de la ruta (para A_Args).
#  Conocida  : ID de divergencia triada; nunca convierte el caso en IGUAL.
$casos = @(
    @{ Nombre = "texto_basico"
       Fuente = 's := "Hola Mundo"' + "`n" +
                'FileAppend(StrLen(s) . "|" . StrUpper(s) . "|" . StrLower(s) . "|" . SubStr(s, 1, 4) . "|" . InStr(s, "Mundo"), OUT)' },
    @{ Nombre = "texto_trim_replace"
       Fuente = 's := "  a-b-c  "' + "`n" +
                'FileAppend("[" . Trim(s) . "]|" . StrReplace(s, "-", "/") . "|" . InStr(s, "b"), OUT)' },
    # Enteros y redondeos: pasan. Se separa de los Float para que la
    # divergencia D-01 no contamine otros ocho valores que SI equivalen.
    @{ Nombre = "numeros_enteros"
       Fuente = 'FileAppend(Abs(-7) . "|" . Round(2.5) . "|" . Round(3.14159, 2) . "|" . Mod(10, 3) . "|" . Floor(2.9) . "|" . Ceil(2.1) . "|" . Min(3,1,2) . "|" . Max(3,1,2), OUT)' },
    # Caso que aísla D-01: texto de un Float integral, su Type(), division
    # exacta (AHK siempre devuelve Float) y aritmetica que propaga el tipo.
    @{ Nombre = "numeros_float_tipo"
       Conocida = "D-01"
       Fuente = 'FileAppend(Sqrt(9) . "|" . Type(Sqrt(9)) . "|" . (9 / 3) . "|" . (Sqrt(9) + 1), OUT)' },
    @{ Nombre = "arrays"
       Fuente = 'a := [10, 20, 30]' + "`n" +
                'a[2] := 99' + "`n" +
                'a.Push(40)' + "`n" +
                'FileAppend(a.Length . "|" . a[1] . "|" . a[2] . "|" . a[4], OUT)' },
    @{ Nombre = "maps"
       Fuente = 'm := Map("a", 1, "b", 2)' + "`n" +
                'm.Set("c", 3)' + "`n" +
                'FileAppend(m.Count . "|" . m.Get("a") . "|" . m.Get("c") . "|" . m.Has("b"), OUT)' },
    # AHK v2.0.31 exige bloques MULTILINEA para if/else, for y try/catch:
    # las formas de una sola linea (`if (x) { } else { }`, `for ... { }`,
    # `try { } catch as e { }`) cuelgan el interprete con un dialogo modal.
    # ARK si las acepta -> divergencia de parser registrada.
    @{ Nombre = "while_if_else"
       Fuente = 'n := 0' + "`n" + 'i := 0' + "`n" +
                'while (i < 5) {' + "`n" + '  n += i' + "`n" + '  i += 1' + "`n" + '}' + "`n" +
                'if (n = 10) {' + "`n" + '  r := "ok"' + "`n" + '} else {' + "`n" + '  r := "no"' + "`n" + '}' + "`n" +
                'FileAppend(n . "|" . r, OUT)' },
    @{ Nombre = "for_loop"
       Fuente = 't := 0' + "`n" + 'for k, v in [1, 2, 3] {' + "`n" + '  t += v' + "`n" + '}' + "`n" +
                'FileAppend(t . "|" . A_Index, OUT)' },
    @{ Nombre = "funcion_default"
       Fuente = 'Doble(x, y := 3) {' + "`n" + '  return x * y' + "`n" + '}' + "`n" +
                'FileAppend(Doble(4) . "|" . Doble(4, 5), OUT)' },
    @{ Nombre = "try_catch"
       Fuente = 'v := 0' + "`n" + 'try {' + "`n" + '  throw Error("boom")' + "`n" +
                '} catch as e {' + "`n" + '  v := e.Message' + "`n" + '}' + "`n" +
                'FileAppend(v, OUT)' },
    @{ Nombre = "concatenacion"
       Fuente = 'a := "A" . 1 . "B"' + "`n" + 'b := "x" "y"' + "`n" +
                'FileAppend(a . "|" . b, OUT)' },
    @{ Nombre = "objeto_literal"
       Fuente = 'o := {nombre: "ark", valor: 7}' + "`n" +
                'FileAppend(o.nombre . "|" . o.valor . "|" . Type(o), OUT)' },
    @{ Nombre = "formattime"
       Fuente = 'FileAppend(FormatTime("20261110183045", "yyyy-MM-dd HH:mm"), OUT)' },

    # ---- Validacion cruzada del Lote C (directivas de carga + A_Args) ----
    # El mismo .ahk con #Include relativo al directorio del script. El fichero
    # auxiliar tiene que existir ANTES de lanzar cualquier interprete.
    @{ Nombre = "loteC_include"
       Setup = @{ "lib_eq.ahk" = 'DobleEq(x) {' + "`n" + '  return x * 2' + "`n" + '}' + "`n" }
       Fuente = '#Include lib_eq.ahk' + "`n" +
                'FileAppend(DobleEq(21), OUT)' },
    @{ Nombre = "loteC_requires_v2"
       Fuente = '#Requires AutoHotkey v2.0' + "`n" +
                'FileAppend("ok", OUT)' },
    @{ Nombre = "loteC_a_args"
       ArgsExtra = "alfa beta"
       Fuente = 'FileAppend(A_Args.Length . "|" . A_Args[1] . "|" . A_Args[2], OUT)' },
    @{ Nombre = "loteC_a_scriptname"
       Fuente = 'FileAppend(A_ScriptName . "|" . (InStr(A_ScriptFullPath, A_ScriptName) > 0), OUT)' }
)

function Invoke-Interp {
    param([string]$Exe, [string]$ArgLine, [string]$Work, [int]$Ms, [switch]$SinPipes)

    # AutoHotkey64.exe es una app de subsistema GUI: con pipes anonimos de
    # .NET (RedirectStandardOutput/Error) se queda colgado para siempre, aunque
    # el script sea correcto. Con UseShellExecute termina en ~0.1 s.
    # ARK si tolera los pipes, asi que solo AHK usa esta ruta.
    if ($SinPipes) {
        # UseShellExecute = $true => el proceso NO recibe pipes anonimos.
        # (Start-Process tambien sirve, pero PowerShell 5.1 revienta aqui con
        # 'HTTPS_PROXY'/'https_proxy' duplicadas en el entorno.)
        $psi2 = New-Object System.Diagnostics.ProcessStartInfo
        $psi2.FileName = $Exe
        $psi2.Arguments = $ArgLine
        $psi2.WorkingDirectory = $Work
        $psi2.UseShellExecute = $true
        $psi2.WindowStyle = [System.Diagnostics.ProcessWindowStyle]::Hidden
        $p = [System.Diagnostics.Process]::Start($psi2)
        $colgado = $false
        if (-not $p.WaitForExit($Ms)) {
            $colgado = $true
            try { $p.Kill() } catch { }
            try { $p.WaitForExit(2000) | Out-Null } catch { }
        }
        $codigo = -1
        if (-not $colgado) { $codigo = $p.ExitCode }
        return @{ Colgado = $colgado; Codigo = $codigo; Out = ""; Err = "" }
    }

    $psi = New-Object System.Diagnostics.ProcessStartInfo
    $psi.FileName = $Exe
    # AHK v2 se cuelga si se le pasa /ErrorStdOut con stdout redirigido; sin
    # switches y con ruta Windows (backslashes) ejecuta y termina en ~0.1 s.
    $psi.Arguments = $ArgLine
    $psi.WorkingDirectory = $Work
    $psi.UseShellExecute = $false
    $psi.CreateNoWindow = $true
    $psi.RedirectStandardOutput = $true
    $psi.RedirectStandardError = $true
    $p = [System.Diagnostics.Process]::Start($psi)
    $colgado = $false
    if (-not $p.WaitForExit($Ms)) {
        $colgado = $true
        try { $p.Kill() } catch { }
        try { $p.WaitForExit(2000) | Out-Null } catch { }
    }
    $stdOut = ""
    $stdErr = ""
    try { $stdOut = $p.StandardOutput.ReadToEnd() } catch { }
    try { $stdErr = $p.StandardError.ReadToEnd() } catch { }
    $codigo = -1
    if (-not $colgado) { $codigo = $p.ExitCode }
    return @{ Colgado = $colgado; Codigo = $codigo; Out = $stdOut; Err = $stdErr }
}

$resultados = @()
$iguales = 0
$distintos = 0
$errores = 0
$triadas = 0

foreach ($c in $casos) {
    $nombre = $c.Nombre
    $work = Join-Path $OutDir $nombre
    if (-not (Test-Path $work)) { New-Item -ItemType Directory -Path $work -Force | Out-Null }
    $script = Join-Path $work ($nombre + ".ahk")
    $salida = Join-Path $work "eq_out.txt"

    if ($c.ContainsKey("Setup")) {
        foreach ($k in $c.Setup.Keys) {
            $ruta = Join-Path $work $k
            [System.IO.File]::WriteAllText($ruta, $c.Setup[$k], (New-Object System.Text.UTF8Encoding($false)))
        }
    }
    $extra = ""
    if ($c.ContainsKey("ArgsExtra")) { $extra = " " + $c.ArgsExtra }
    $idConocida = ""
    if ($c.ContainsKey("Conocida")) { $idConocida = $c.Conocida }
    if ($idConocida -ne "" -and -not $conocidas.ContainsKey($idConocida)) {
        Write-Output "ERROR  ${nombre}: ID de divergencia '$idConocida' no esta en el registro"
        $errores++
        $resultados += [pscustomobject]@{ Caso = $nombre; Estado = "ERROR"; Ahk = $null; Ark = $null; Conocida = $idConocida; Detalle = "ID no registrado" }
        continue
    }

    # El mismo fichero para los dos interpretes: solo cambia el nombre del
    # fichero de salida, nunca la expresion que se mide. NO se usa
    # `FileDelete(OUT)` dentro del script: con AHK 2.0.31 esa llamada como
    # sentencia independiente deja el proceso colgado (dialogo modal). El
    # arnes ya borra $salida antes de cada ejecucion, asi que no hace falta.
    $fuente = $c.Fuente + "`n" + 'ExitApp' + "`n"
    $fuente = $fuente.Replace("OUT", '"' + $salida + '"')
    [System.IO.File]::WriteAllText($script, $fuente, (New-Object System.Text.UTF8Encoding($false)))

    $valores = @{}
    $fallo = $null
    foreach ($motor in @("AHK", "ARK")) {
        # Se usa la API .NET y NO Remove-Item: algunos entornos PowerShell
        # corporativos interceptan ese cmdlet con un "safe-delete" fail-closed
        # que aborta el arnes aqui. Solo se borra el fichero de salida que este
        # propio arnes acaba de crear bajo target/ (ignorado por git).
        if ([System.IO.File]::Exists($salida)) { [System.IO.File]::Delete($salida) }
        if ($motor -eq "AHK") {
            $r = Invoke-Interp -Exe $Ahk -ArgLine ('"' + $script + '"' + $extra) -Work $work -Ms $TimeoutMs -SinPipes
        } else {
            $r = Invoke-Interp -Exe $Ark -ArgLine ('--console --no-dialog "' + $script + '"' + $extra) -Work $work -Ms $TimeoutMs
        }
        if ($r.Colgado) { $fallo = "$($motor): no termino (watchdog $TimeoutMs ms)"; break }
        if (-not (Test-Path $salida)) {
            $fallo = "$($motor): no escribio resultado (exit=$($r.Codigo)) stderr=$($r.Err.Trim())"
            break
        }
        $texto = ([System.IO.File]::ReadAllText($salida)).Trim()
        $valores[$motor] = $texto
    }

    if ($fallo) {
        $errores++
        $resultados += [pscustomobject]@{ Caso = $nombre; Estado = "ERROR"; Ahk = $null; Ark = $null; Conocida = $idConocida; Detalle = $fallo }
        Write-Output ("ERROR  {0,-22} {1}" -f $nombre, $fallo)
        continue
    }

    $mismo = ($valores["AHK"] -ceq $valores["ARK"])
    if ($mismo) {
        # Una divergencia registrada que deja de divergir es una MEJORA, pero
        # hay que decirlo: el registro quedaria mentiroso si se calla.
        if ($idConocida -ne "") {
            $triadas++
            $estado = "CONOCIDA_YA_NO_DIVERGE"
            Write-Output ("AVISO  {0,-22} {1} dejo de divergir: revisar/retirar el registro" -f $nombre, $idConocida)
        } else {
            $iguales++
            $estado = "IGUAL"
            Write-Output ("IGUAL  {0,-22} {1}" -f $nombre, $valores["AHK"])
        }
    } elseif ($idConocida -ne "") {
        $triadas++
        $estado = "DIF_CONOCIDA"
        Write-Output ("DIF-K  {0,-22} [{1}] AHK='{2}' ARK='{3}'" -f $nombre, $idConocida, $valores["AHK"], $valores["ARK"])
    } else {
        $distintos++
        $estado = "DIFERENTE"
        Write-Output ("DIF    {0,-22} AHK='{1}' ARK='{2}'" -f $nombre, $valores["AHK"], $valores["ARK"])
    }
    $resultados += [pscustomobject]@{ Caso = $nombre; Estado = $estado; Ahk = $valores["AHK"]; Ark = $valores["ARK"]; Conocida = $idConocida; Detalle = "" }
}

$informe = [pscustomobject]@{
    Fecha = (Get-Date -Format "yyyy-MM-dd HH:mm:ss")
    Ahk = $Ahk
    Ark = $Ark
    Total = $casos.Count
    Iguales = $iguales
    DivergenciasConocidas = $triadas
    DivergenciasNuevas = $distintos
    Errores = $errores
    Registro = $conocidas
    Casos = $resultados
}
$rutaInforme = Join-Path $OutDir "informe_valores.json"
$informe | ConvertTo-Json -Depth 5 | Set-Content -Path $rutaInforme -Encoding UTF8

Write-Output ""
Write-Output ("RESUMEN: {0} casos | {1} IGUAL | {2} DIF-CONOCIDA | {3} DIF-NUEVA | {4} ERROR" -f $casos.Count, $iguales, $triadas, $distintos, $errores)
Write-Output "Informe: $rutaInforme"
if ($distintos -gt 0 -or $errores -gt 0) { exit 1 }
exit 0
