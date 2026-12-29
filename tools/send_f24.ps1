Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;
public static class KeySend {
    [StructLayout(LayoutKind.Sequential)]
    public struct KEYBDINPUT { public ushort wVk; public ushort wScan; public uint dwFlags; public uint time; public UIntPtr dwExtraInfo; }
    [StructLayout(LayoutKind.Explicit, Size = 40)]
    public struct INPUT { [FieldOffset(0)] public uint type; [FieldOffset(8)] public KEYBDINPUT ki; }
    [DllImport("user32.dll", SetLastError = true)]
    public static extern uint SendInput(uint n, INPUT[] inputs, int size);
    public static uint Down(ushort vk) {
        INPUT[] a = new INPUT[1];
        a[0].type = 1; a[0].ki.wVk = vk;
        return SendInput(1, a, Marshal.SizeOf(typeof(INPUT)));
    }
    public static uint Up(ushort vk) {
        INPUT[] a = new INPUT[1];
        a[0].type = 1; a[0].ki.wVk = vk; a[0].ki.dwFlags = 2;
        return SendInput(1, a, Marshal.SizeOf(typeof(INPUT)));
    }
}
"@
$d = [KeySend]::Down(0x87)
Start-Sleep -Milliseconds 60
$u = [KeySend]::Up(0x87)
Write-Output "SendInput down=$d up=$u lastError=$([System.Runtime.InteropServices.Marshal]::GetLastWin32Error())"
