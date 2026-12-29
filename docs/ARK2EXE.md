# Ark2Exe — compiler with GUI

`ark2exe.exe` packages an `.ark` and its `.arkui` into a standalone executable. It
is the Ahk2Exe equivalent for AutoRustKey.

## Interface

| Field | What to put |
|---|---|
| **Script** | Entry script. `Browse...` filters `*.ark`. |
| **Save as** | The `.exe` to create; if left empty, the name of the `.ark` is used. |
| **Icon** | Optional `.ico` of the executable. |
| **Interpreter** | The `ark.exe` that goes inside the `.exe`. By default, the one next to `ark2exe.exe`. |
| **Open the folder when done** | Opens Explorer with the `.exe` selected. |

`Convert` creates the `.exe`. The line below says how it went (green or red) and
the box shows the compiler output.

## What it embeds

- The text of the `.ark`.
- The `.arkui` referenced with `#ArkUI "..."`.
- The icon, if given.
- The files of each `FileInstall`.

`.arkskin` skins are **not** embedded on their own: distribute them next to the
`.exe`, or put them inside with `FileInstall` and load them from where it leaves
them, as `tools/ark2exe.ark` does. The images used by the `.ark` are not
packaged automatically either.

## Command line

The same GUI can be used without interaction:

```powershell
ark2exe.exe app.ark App.exe
ark2exe.exe app.ark App.exe app.ico
```

The compiler core is also in `ark.exe`:

```powershell
ark.exe --compile app.ark --out App.exe --icon app.ico
ark.exe --compile app.ark --arch x86 --out App-x86.exe
```

In a compiled `.exe`, `A_IsCompiled` is `1`, `A_ScriptDir` points to the
folder of the executable and the embedded `.arkui` is validated against `#ArkUI`.

## Current limitations

- No UPX compression.
- No version metadata editable from the GUI.
- It carries `#Include` and `FileInstall` files inside; `.arkskin` files go separately.
- Ahk2Exe resource directives (`;@Ahk2Exe-...`) are not interpreted.

The 0.1.48 fix guarantees that the icon is patched **before** adding the
`ARKCMP1` footer; if it were done the other way around, the `.exe` would lose the
embedded script.
