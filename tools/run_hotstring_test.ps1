param(
    [string]$Script = "examples\hotstringtest.ahk",
    [string]$Text = "btw sig",
    [int]$Seconds = 8
)
# End-to-end check: start ark.exe, type into a scratch text box, dump the result.
$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
$out = Join-Path $env:TEMP "ark_typetest.txt"
Remove-Item $out -ErrorAction SilentlyContinue

$ark = Start-Process -FilePath (Join-Path $root "target\debug\ark.exe") `
    -ArgumentList $Script -WorkingDirectory $root -WindowStyle Minimized -PassThru
Start-Sleep -Milliseconds 1500

$box = Start-Process -FilePath "powershell" `
    -ArgumentList "-NoProfile", "-ExecutionPolicy", "Bypass", "-File", (Join-Path $PSScriptRoot "typetest.ps1"), "-OutFile", $out, "-Seconds", $Seconds `
    -PassThru
Start-Sleep -Milliseconds 2000

& (Join-Path $PSScriptRoot "send_text.ps1") -Text $Text | Out-Null

$box.WaitForExit(($Seconds + 10) * 1000) | Out-Null
Start-Sleep -Milliseconds 500
if (-not $ark.HasExited) { Stop-Process -Id $ark.Id -Force }

if (Test-Path $out) {
    $content = Get-Content -Path $out -Raw
    Write-Output "typed  : '$Text'"
    Write-Output "landed : '$content'"
} else {
    Write-Output "no output file: the text box never ran"
}
