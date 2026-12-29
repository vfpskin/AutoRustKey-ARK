; AutoRustKey demo script (AutoHotkey v2 syntax subset)
#Requires AutoHotkey v2.0
#SingleInstance Force

; --- functions ------------------------------------------------------------
Greet(who := "world") {
    return "hello, " . who
}

Sum(items) {
    total := 0
    for i, v in items {
        total := total + v
    }
    return total
}

; --- remaps ---------------------------------------------------------------
; CapsLock becomes Escape while this script runs.
CapsLock::Escape

; --- hotkeys --------------------------------------------------------------
^!t::Run "notepad.exe"

^!h::
{
    Send "hello from AutoRustKey"
    Sleep 200
    MsgBox "It works.", "AutoRustKey"
}

; Control flow: `if` / `else if` / `else`, `while` and `loop`.
^!b::
{
    n := 3
    if n > 5 {
        Send "big"
    } else if n == 3 {
        Send "three"
    } else {
        Send "small"
    }

    i := 0
    while i < 2 {
        i := i + 1
        Send "w"
    }

    loop 2
        Send "l"
}

; User function with a default parameter and string building.
^!g::
{
    MsgBox Greet(), "AutoRustKey"
    MsgBox Greet("Ana"), "AutoRustKey"
}

; Arrays, maps and `for`.
^!s::
{
    nums := Array(1, 2, 3, 4)
    MsgBox "sum = " . Sum(nums), "AutoRustKey"

    ages := Map("ana", 30, "luis", 41)
    ages["eva"] := 25
    MsgBox "luis is " . ages["luis"], "AutoRustKey"
}

; --- hotstrings -----------------------------------------------------------
::btw::by the way
:*:sig::— Ana

; --- context-sensitive hotkeys -------------------------------------------
; Only while a window whose title contains "Notepad" is active.
#HotIf WinActive("Notepad")
^!n::Send "inside notepad"
#HotIf

; --- exceptions -----------------------------------------------------------
; Runtime errors can be caught instead of aborting the whole action.
^!e::
{
    try {
        throw ValueError("Nope")
    } catch as err {
        MsgBox "caught: " . err, "AutoRustKey"
    } finally {
        Send "done"
    }
}
