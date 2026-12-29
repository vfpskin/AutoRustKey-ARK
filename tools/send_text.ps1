param(
    [Parameter(Mandatory = $true)][string]$Text,
    [int]$DelayMs = 30
)
# Type plain ASCII text through SendInput, one key at a time.
Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;
public static class TypeSend {
    [StructLayout(LayoutKind.Sequential)]
    public struct KEYBDINPUT { public ushort wVk; public ushort wScan; public uint dwFlags; public uint time; public UIntPtr dwExtraInfo; }
    [StructLayout(LayoutKind.Explicit, Size = 40)]
    public struct INPUT { [FieldOffset(0)] public uint type; [FieldOffset(8)] public KEYBDINPUT ki; }
    [DllImport("user32.dll", SetLastError = true)]
    public static extern uint SendInput(uint n, INPUT[] inputs, int size);
    public static uint Key(ushort vk, bool up) {
        INPUT[] a = new INPUT[1];
        a[0].type = 1; a[0].ki.wVk = vk;
        if (up) a[0].ki.dwFlags = 2;
        return SendInput(1, a, Marshal.SizeOf(typeof(INPUT)));
    }
}
"@

function Get-Vk([char]$c) {
    if ($c -ge 'a' -and $c -le 'z') { return [int]$c - 32 }
    if ($c -ge 'A' -and $c -le 'Z') { return [int]$c }
    if ($c -ge '0' -and $c -le '9') { return [int]$c }
    switch ($c) {
        ' ' { return 0x20 }
        "`n" { return 0x0D }
        "`t" { return 0x09 }
        default { throw "unsupported char '$c'" }
    }
}

foreach ($c in $Text.ToCharArray()) {
    $vk = Get-Vk $c
    $shift = [char]::IsUpper($c)
    if ($shift) { [void][TypeSend]::Key(0xA0, $false) }
    [void][TypeSend]::Key([uint16]$vk, $false)
    Start-Sleep -Milliseconds $DelayMs
    [void][TypeSend]::Key([uint16]$vk, $true)
    if ($shift) { [void][TypeSend]::Key(0xA0, $true) }
    Start-Sleep -Milliseconds $DelayMs
}
Write-Output "typed: $Text"
