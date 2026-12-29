# tools/check_pe.ps1
# ASCII-only on purpose: no BOM and no non-ASCII literals are needed here
# (Windows PowerShell 5.1 misreads non-ASCII text without a BOM).
#
# Deterministic gate over a PE binary: architecture, optional-header magic and
# the IMPORT TABLE (DLL names + imported function names).
#
# WHY THE IMPORT TABLE AND NOT A BYTE GREP
#   The Windows 7 build no longer imports GetDpiForSystem: it resolves it with
#   GetModuleHandleW + GetProcAddress (see crates/ark-win/src/lib.rs, fn dpi).
#   That leaves the literal "GetDpiForSystem" inside the image as DATA, so a
#   raw substring search flags a perfectly valid binary. This script walks the
#   real import descriptors instead, which is both precise and deterministic
#   (no dependency on capturing the output of a GUI-subsystem executable).
#
#   powershell -ExecutionPolicy Bypass -File tools\check_pe.ps1 `
#       -Path target\i686-win7-windows-msvc\release\ark.exe `
#       -ExpectArch x86 -RequireWin7
#
#   powershell -ExecutionPolicy Bypass -File tools\check_pe.ps1 `
#       -Path installer\staging\x64\ark.exe -ExpectArch x64 -ListImports
#
# Exit codes: 0 OK | 1 violation | 2 not a readable PE

param(
    [Parameter(Mandatory = $true)]
    [string]$Path,

    [ValidateSet("any", "x86", "x64")]
    [string]$ExpectArch = "any",

    # Rejects anything that would not load on a clean Windows 7: Win8/Win10
    # APIs, the dynamic CRT (VCRUNTIME/MSVCP/UCRT) and DPI-per-monitor calls.
    [switch]$RequireWin7,

    [switch]$ListImports
)

$ErrorActionPreference = "Stop"

# ---------------------------------------------------------------------------
# Limits
# ---------------------------------------------------------------------------

$MACHINE_I386  = 0x014C
$MACHINE_AMD64 = 0x8664
$MACHINE_ARM64 = 0xAA64
$PE32_MAGIC    = 0x010B
$PE32P_MAGIC   = 0x020B

# Imported DLLs that do not exist on a clean Windows 7.
$BAD_DLLS = @(
    "bcryptprimitives.dll",              # ProcessPrng, Win10
    "api-ms-win-core-synch-l1-2-0.dll",  # WaitOnAddress / WakeByAddress*, Win8
    "ucrtbase.dll"                       # UCRT, Win10
)
# Prefixes: the UCRT and the VC++ runtime ship as api-ms-win-crt-* on Win10
# and as VCRUNTIME*/MSVCP* when linked dynamically. None exist on Win7.
$BAD_DLL_PREFIXES = @("api-ms-win-crt-", "vcruntime", "msvcp")

# Imported functions that only exist from Windows 8 / Windows 10 onwards.
$BAD_FUNCS = @(
    "ProcessPrng",
    "WaitOnAddress",
    "WakeByAddressAll",
    "WakeByAddressSingle",
    "GetDpiForSystem",
    "GetSystemMetricsForDpi",
    "AdjustWindowRectExForDpi",
    "SetProcessDpiAwarenessContext",
    "SetThreadDpiAwarenessContext",
    "GetThreadDpiAwarenessContext"
)

# ---------------------------------------------------------------------------
# PE parsing
# ---------------------------------------------------------------------------

$script:violations = @()

function Add-Violation([string]$msg) {
    $script:violations += $msg
    Write-Host ("VIOLACION: {0}" -f $msg)
}

function Read-Pe([string]$file) {
    if (-not (Test-Path -LiteralPath $file)) {
        Write-Host ("ERROR: no existe {0}" -f $file)
        exit 2
    }
    $b = [System.IO.File]::ReadAllBytes($file)
    if ($b.Length -lt 0x40 -or $b[0] -ne 0x4D -or $b[1] -ne 0x5A) {
        Write-Host ("ERROR: {0} no es un PE (falta la firma MZ)" -f $file)
        exit 2
    }
    $e = [BitConverter]::ToInt32($b, 0x3C)
    if ($e -le 0 -or ($e + 24) -ge $b.Length) {
        Write-Host ("ERROR: e_lfanew fuera de rango en {0}" -f $file)
        exit 2
    }
    $sig = [System.Text.Encoding]::ASCII.GetString($b, $e, 4)
    if ($sig -ne "PE`0`0") {
        Write-Host ("ERROR: firma PE ausente en {0} (encontrado '{1}')" -f $file, $sig)
        exit 2
    }

    $numSec  = [BitConverter]::ToUInt16($b, $e + 6)
    $optSize = [BitConverter]::ToUInt16($b, $e + 20)
    $opt     = $e + 24
    $magic   = [BitConverter]::ToUInt16($b, $opt)
    $is64    = ($magic -eq $PE32P_MAGIC)

    # Data directories: offset 112 in PE32+, 96 in PE32. Index 1 = import.
    $dd     = $opt + $(if ($is64) { 112 } else { 96 })
    $impRva = [BitConverter]::ToUInt32($b, $dd + 8)

    $secOff = $opt + $optSize
    $secs = @()
    for ($i = 0; $i -lt $numSec; $i++) {
        $o = $secOff + ($i * 40)
        if (($o + 40) -gt $b.Length) { break }
        $secs += [pscustomobject]@{
            VA = [BitConverter]::ToUInt32($b, $o + 12)
            VS = [BitConverter]::ToUInt32($b, $o + 8)
            RS = [BitConverter]::ToUInt32($b, $o + 16)
            RP = [BitConverter]::ToUInt32($b, $o + 20)
        }
    }

    return [pscustomobject]@{
        Bytes    = $b
        Machine  = [BitConverter]::ToUInt16($b, $e + 4)
        OptMagic = $magic
        Is64     = $is64
        ImpRva   = $impRva
        Sections = $secs
    }
}

function Convert-RvaToOffset($pe, [uint32]$rva) {
    foreach ($s in $pe.Sections) {
        $span = [Math]::Max($s.VS, $s.RS)
        if ($rva -ge $s.VA -and $rva -lt ($s.VA + $span)) {
            return [int](($rva - $s.VA) + $s.RP)
        }
    }
    return -1
}

function Read-CString($pe, [int]$offset) {
    $b = $pe.Bytes
    if ($offset -lt 0 -or $offset -ge $b.Length) { return "" }
    $end = $offset
    while ($end -lt $b.Length -and $b[$end] -ne 0) { $end++ }
    return [System.Text.Encoding]::ASCII.GetString($b, $offset, $end - $offset)
}

function Get-PeImports($pe) {
    $b = $pe.Bytes
    $rows = @()
    if ($pe.ImpRva -eq 0) { return $rows }

    # Ordinal flag: bit 31 in PE32, bit 63 in PE32+. Built with a shift so
    # PowerShell does not parse 0x80000000 as a negative Int32.
    $ordFlag = if ($pe.Is64) { ([uint64]1 -shl 63) } else { ([uint64]1 -shl 31) }
    $ptrSize = if ($pe.Is64) { 8 } else { 4 }

    $o = Convert-RvaToOffset $pe $pe.ImpRva
    while ($o -gt 0 -and ($o + 20) -le $b.Length) {
        $oft     = [BitConverter]::ToUInt32($b, $o)
        $nameRva = [BitConverter]::ToUInt32($b, $o + 12)
        $ft      = [BitConverter]::ToUInt32($b, $o + 16)
        if ($nameRva -eq 0) { break }

        $dll = Read-CString $pe (Convert-RvaToOffset $pe $nameRva)
        $thunkRva = if ($oft -ne 0) { $oft } else { $ft }
        $t = Convert-RvaToOffset $pe $thunkRva

        $fns = @()
        if ($t -gt 0) {
            while (($t + $ptrSize) -le $b.Length) {
                $v = if ($pe.Is64) { [BitConverter]::ToUInt64($b, $t) }
                     else { [uint64][BitConverter]::ToUInt32($b, $t) }
                if ($v -eq 0) { break }
                if (($v -band $ordFlag) -eq 0) {
                    # IMAGE_IMPORT_BY_NAME: WORD hint followed by the name.
                    $fns += Read-CString $pe (Convert-RvaToOffset $pe ([uint32]($v + 2)))
                } else {
                    $fns += ("#" + ($v -band 0xFFFF))
                }
                $t += $ptrSize
            }
        }
        $rows += [pscustomobject]@{ Dll = $dll; Fns = $fns }
        $o += 20
    }
    return $rows
}

# ---------------------------------------------------------------------------
# Main
# ---------------------------------------------------------------------------

Write-Host "==> PE check: $Path"

$pe = Read-Pe $Path
$bits = if ($pe.Is64) { 64 } else { 32 }
$archName = switch ($pe.Machine) {
    $MACHINE_I386  { "x86" }
    $MACHINE_AMD64 { "x64" }
    $MACHINE_ARM64 { "arm64" }
    default        { ("desconocida(0x{0:X4})" -f $pe.Machine) }
}
Write-Host ("    size={0} machine=0x{1:X4} ({2}) optmagic=0x{3:X3} ({4} bits)" -f `
    $pe.Bytes.Length, $pe.Machine, $archName, $pe.OptMagic, $bits)

# --- architecture ---------------------------------------------------------
switch ($ExpectArch) {
    "x86" {
        if ($pe.Machine -ne $MACHINE_I386) {
            Add-Violation ("se esperaba i386 (0x014C) y hay 0x{0:X4}" -f $pe.Machine)
        }
        if ($pe.OptMagic -ne $PE32_MAGIC) {
            Add-Violation ("se esperaba cabecera PE32 (0x010B) y hay 0x{0:X3}" -f $pe.OptMagic)
        }
    }
    "x64" {
        if ($pe.Machine -ne $MACHINE_AMD64) {
            Add-Violation ("se esperaba AMD64 (0x8664) y hay 0x{0:X4}" -f $pe.Machine)
        }
        if ($pe.OptMagic -ne $PE32P_MAGIC) {
            Add-Violation ("se esperaba cabecera PE32+ (0x020B) y hay 0x{0:X3}" -f $pe.OptMagic)
        }
    }
}

# --- imports --------------------------------------------------------------
$imports = Get-PeImports $pe
Write-Host ("    imports: {0} DLLs" -f @($imports).Count)

if ($ListImports) {
    foreach ($r in $imports) {
        Write-Host ("      {0}: {1}" -f $r.Dll, ($r.Fns -join ", "))
    }
}

if ($RequireWin7) {
    foreach ($r in $imports) {
        $dll = $r.Dll.ToLowerInvariant()
        if ($BAD_DLLS -contains $dll) {
            Add-Violation ("DLL no disponible en Windows 7: {0}" -f $r.Dll)
        }
        foreach ($p in $BAD_DLL_PREFIXES) {
            if ($dll.StartsWith($p)) {
                Add-Violation ("DLL del CRT dinamico (no existe en Windows 7): {0}" -f $r.Dll)
            }
        }
        foreach ($f in $r.Fns) {
            if ($BAD_FUNCS -contains $f) {
                Add-Violation ("funcion posterior a Windows 7: {0} (importada de {1})" -f $f, $r.Dll)
            }
        }
    }
}

Write-Host ""
if ($script:violations.Count -gt 0) {
    Write-Host ("RESULTADO: {0} violacion(es) (exit 1)" -f $script:violations.Count)
    exit 1
}
$suffix = if ($RequireWin7) { " | compatible con Windows 7" } else { "" }
Write-Host ("RESULTADO: OK ({0}, {1} bits{2}) (exit 0)" -f $archName, $bits, $suffix)
exit 0
