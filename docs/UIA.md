# `UIA` guide: controlling other programs without coordinates

`UIA` finds the fields, lists and buttons of another program by their name, and
writes, chooses, clicks and reads. It does not depend on where the window is or
on the resolution. It comes inside ARK: there is nothing to include.

It needs ARK 0.2.23 or later. Tested on Windows 7 and 11 with common Windows
windows. With other programs, first look at which controls they show (step 1).

## 1. Find out the name of a control

Open the **Window Inspector** (`tools/inspector/inspector.ark`, in the
repository) and the program to manage. With the mouse over the window it shows
its title, class and program, and the control underneath.

- **F8** freezes what is seen, frames the control and prepares its line (if
  there are several equal ones, it adds `index:`). F8 again follows the mouse
  again.
- **Copy** copies the line; **double click** on a row, that full value.
- **Show controls** lists all the controls of the window: one click frames the
  control, double click copies its line.

The line looks like this:

```autohotkey
UIA.ElementFromHandle("Members").FindElement({Type:"Edit", Name:"txtName", cs:0})
```

## 2. Write, choose, click and read

To that line you add what you want to do:

```autohotkey
f := UIA.ElementFromHandle("Members")

f.FindElement({Type:"Edit", Name:"txtName", cs:0}).Value := "Ana Perez"   ; write
f.FindElement({Type:"ComboBox", Name:"CBOTYPE", cs:0}).Value := "Fee"     ; choose from a list
f.FindElement({Type:"Spinner", Name:"SPNCOPIES", cs:0}).Value := 2        ; a number with little arrows
f.FindElement({Type:"Button", Name:"Save"}).Click()                       ; click
MsgBox(f.FindElement({Type:"Edit", Name:"TXTTOTAL", cs:0}).Value)         ; read a field
```

Labels (`Type:"Text"`) are read with `.Name`, not with `.Value`. A checkbox is
checked only if needed:

```autohotkey
checkbox := f.FindElement({Type:"CheckBox", Name:"Active"})
if !checkbox.ToggleState
    checkbox.Click()
```

## 3. Choose the right condition

| You want | Condition |
|---|---|
| Not depend on case | `{Type:"Edit", Name:"EditTicket", cs:0}` |
| Name starts like this | `{Type:"Text", Name:"Total:", mm:1}` |
| Name contains something | `{Type:"Text", Name:"members", mm:2}` |
| A pattern | `{Type:"Text", Name:"^(Qty\|Records)", mm:"RegEx"}` |
| The second one that matches | `{Type:"Button", Name:"Search", index:2}` |
| The last one that matches | `{Type:"Button", index:-1}` |
| Either of the two | `[{Name:"Accept"}, {Name:"OK"}]` |
| All except one | `{Type:"Button", not:{Name:"Exit"}}` |

Texts that change (`Total: $ 91,000.00`) are searched by their beginning, with
`mm:1`. It is worth looking at them **empty and with data**: sometimes the
beginning changes too.

## 4. Wait

`Click()` notifies the other program and **does not wait for it to finish**.
After a click you have to wait for what has to appear, not for a fixed amount of
time:

```autohotkey
f.FindElement({Type:"Button", Name:"Search"}).Click()
field := f.WaitElement({Type:"Edit", Name:"TXTRESULT", cs:0}, 5000)
if !IsObject(field)
    MsgBox("The result did not appear.")
```

- `WaitElement(condition, ms)` returns 0 if it does not appear in time. **Without
  the milliseconds it waits forever.**
- `WaitElementNotExist(condition, ms)` waits for it to disappear.
- `WinWait(title, ms)` waits for a window or a dialog. In ARK the time is the
  second value and is in milliseconds.

## 5. Answer a dialog

While a dialog is open, the buttons of the window behind it are disabled. First
answer the dialog:

```autohotkey
if WinWait("Confirm", 5000)
    UIA.ElementFromHandle("Confirm").FindElement({Type:"Button", Name:"Accept"}).Click()
```

## 6. Errors

If something cannot be done, there is an error you can catch:

```autohotkey
try {
    f.FindElement({Type:"Edit", Name:"TXTAMOUNT", cs:0}).Value := "1500.50"
} catch as e {
    MsgBox("Could not write the amount.`n" . e.Message)
}
```

| Message | What happens |
|---|---|
| `window ... not found` | There is no window with that title |
| `An element matching the condition was not found` | The control is not there, or has another name: check with F8 |
| `the control is disabled` | It is disabled, many times because of an open dialog |
| `the control did not take the focus` | An open dialog, or another field that does not let it leave (`Valid`) |
| `the field did not let its text be erased` | The field is read-only |
| `the text does not fit in the field` | The text is longer than the field |
| `the list did not move to that item` | That option could not be chosen |
| `the program is not responding` | The program is busy or hung |

`ElementExist(condition)` is for asking without an error: it returns 0 if it is
not there.

## 7. Before saving something that cannot be undone

1. After writing or choosing, read `Value` and check that it stayed.
2. Compare the totals the program shows with your own.
3. Ask the user, with "No" as the marked option (`"YesNo Default2"`).
4. If an unexpected dialog appears, stop and show it; do not accept it blindly.

## 8. Record a macro

In the Inspector, **Record macro** records what is done in other programs and
builds a script that repeats it.

1. Open the program and press **Record macro**. The Inspector is
   minimized so it does not cover anything.
2. Do the steps at a normal pace.
3. **Ctrl+F8** finishes. The *Macro* window returns with the script, which can be corrected there.
4. **Test** runs it, minimized until the macro ends; **Save...** leaves it in an `.ark`, which works on its own.
   Ctrl+F8 also stops the macro while it runs.
5. **Clear** discards what was recorded, finished or not, and **Record** starts another one.

The macro has only the steps. The functions they use are in the library
`Lib\macros.ark`, which explains each one:

```ahk
#Include <macros>
UseProgram("psp.exe", "C:\...\psp.exe")   ; opens it if needed
PressKeys("", "^n")                       ; "" is the main window
EnterText("New Image", [{Type:"Edit", AutomationId:"1029", index:1}], "9")
EnterText("New Image", [{Type:"ComboBox", AutomationId:"1139"}], "Green")
ClickControl("New Image", [{Type:"Button", Name:"OK", cs:0}])
```

Keep in mind:

- **Passwords**: Windows does not let them be read, so the Inspector does not
  record them and the `EnterText(...)` step is added by hand. `EnterText` sets it
  without checking how it ended up (`IsPassword` of the element says whether
  the field is a password field). It remains in readable text inside the `.ark`.
- A field records **the value it ends up with**, not each keystroke. To use
  another datum, change the last text of the `EnterText` line.
- Enter, Escape, Del, F1 to F12 (except F8) and Ctrl+letter are recorded. The
  other combinations (Alt+letter, arrows, space) are not.
- Each step waits up to 10 seconds for its control to appear, but does not know
  whether the program finished processing. After a slow step, add `Sleep(3000)`.
- On a canvas (drawing, selecting) there are no controls: the point inside
  the canvas is recorded. When repeating, the image has to have the same size and zoom.
- The macro starts with the program as it was when recording. If a dialog was
  left open, close it before testing: while it is open, the main window does not respond.
- Some programs take time to say what each control is. There another thing is
  recorded: the point inside the form or the bar, and the keys as they are.

  ```ahk
  ClickPoint("Monthly report", 756, 511)   ; Print
  ClickPoint("Preview", 147, 46)
  PressKeys("", "1{Enter}")
  ```

  The form can be elsewhere on the screen, but it has to have the same size and
  title, and before starting it has to be open the same as when recording.
  Before each step it waits for the program to be free, and only presses if that
  window is in that place. The name at the end is a help; it is missing if the
  window had already closed when recording finished. Drags, the mouse wheel and
  the `+` key next to Enter are not recorded (the one on the numeric keypad is).
  In menus, click each level.
- `#Include <macros>` looks for the library in the `Lib` folder next to the
  macro and in the one next to `ark.exe`. The installer brings this last one.
  If it is missing, **Save...** leaves a copy next to the macro; to use the
  macro on another PC, also bring that `Lib` folder.
- `UseProgram("psp.exe")` always goes before the first step.
- The Inspector has to run as `.ark`, not compiled to `.exe`.

## Functions to copy

Change the window title and the names of the controls:

```autohotkey
WINDOW := "Members"

; A control of the window; if it does not appear in 3 seconds, a clear error.
Control(type, name) {
    c := UIA.ElementFromHandle(WINDOW).WaitElement({Type: type, Name: name, cs: 0}, 3000)
    if !IsObject(c)
        throw Error("Could not find " . name . " in " . WINDOW . ".")
    return c
}

; Write or choose, and check that it stayed. For texts: a number or a date can be
; shown with another format (1500 -> 1,500.00).
SetField(type, name, text) {
    c := Control(type, name)
    c.Value := text
    if (Trim(c.Value) != Trim(text))
        throw Error(name . " ended up as " . c.Value . ".")
}

; Wait for a dialog from the window and click a button. If another one appears, stop and show it.
AnswerDialog(title, seconds := 20, button := "Accept") {
    hwnd := WinExist(WINDOW), limit := A_TickCount + seconds * 1000
    Loop {
        ; An open dialog disables the window behind it.
        id := DllCall("user32\IsWindowEnabled", "Ptr", hwnd) ? 0 : DllCall("user32\GetLastActivePopup", "Ptr", hwnd, "Ptr")
        dialog := "ahk_id " . id
        if (id and id != hwnd and DllCall("user32\IsWindowVisible", "Ptr", id) and WinGetTitle(dialog) != "")
            break
        if (A_TickCount > limit)
            throw Error("The dialog " . title . " did not appear.")
        Sleep(200)
    }
    Sleep(300)
    if (WinGetTitle(dialog) != title)
        throw Error("Another dialog appeared: " . WinGetTitle(dialog) . "`n" . WinGetText(dialog))
    UIA.ElementFromHandle(dialog).FindElement({Type: "Button", Name: button}).Click()
    limit := A_TickCount + 5000
    while DllCall("user32\IsWindow", "Ptr", id) {
        if (A_TickCount > limit)
            throw Error("The dialog " . title . " did not close.")
        Sleep(50)
    }
}
```

With them, a complete script looks like this:

```autohotkey
F6:: {
    try {
        SetField("Edit", "txtName", "Ana Perez")
        SetField("ComboBox", "CBOTYPE", "Fee")
        Control("Button", "Save").Click()
        AnswerDialog("Confirm")
        MsgBox("Saved.")
    } catch as e {
        MsgBox("Could not save.`n" . e.Message)
    }
}
```

## Reference

The complete list of functions, methods and properties is in `ARKUI.md`, section
"Controls of other programs: `UIA`".
