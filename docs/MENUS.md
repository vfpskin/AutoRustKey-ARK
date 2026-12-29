# Menus, menu bar and system tray

AutoRustKey implements AHK v2's `Menu()`, `MenuBar()` / `Gui.MenuBar` and the
system tray (`A_TrayMenu`, `TraySetIcon`, `TraySetTooltip`,
`TrayRemoveIcon`) **without external crates**. Popup menus use Win32 `HMENU`
(`CreatePopupMenu` + `AppendMenuW`) and `TrackPopupMenu`; a `MenuBar` is drawn
inside ARK's custom bar on `.arkui` windows, or connected to a native `Gui()`
window with `SetMenu` / `DrawMenuBar`. The tray icon uses `Shell_NotifyIconW` on
a hidden window.

## The model and `HMENU`

A `Menu()` **is not** a live `HMENU`: it is a **model** (`MenuModel`) that lives
in the interpreter. Every time `Show()` is called the model is **compiled** into
a new `HMENU`, shown and destroyed. The practical consequence is good:

```ahk
m := Menu()
m.Add("Open", Open)
m.Check("Open")
m.Show()          ; compiled here, with "Open" already checked
m.Uncheck("Open")
m.Show()          ; compiled again, without the check mark
```

There is no need to "rebuild" the menu or signal changes: the script can add,
check, rename or disable between two openings.

The **item ids are unique throughout the process** (a global counter). This is
necessary because a submenu is a nested model whose ids coexist with the
parent's in the same root `HMENU`: if they were reused, choosing an item in a
submenu would trigger another menu's callback.

## `Menu()`

```ahk
m := Menu()
```

### Methods

| Method | What it does |
|---|---|
| `m.Add(Text, Handler?)` | Adds an item at the end. With no arguments it adds a **separator**. |
| `m.Add(Text, SubMenu)` | Adds a **submenu** (the second argument is another `Menu()`). |
| `m.Insert(Before, Text, Handler?)` | Inserts **before** the `Before` item; with `""`, at the end. |
| `m.Delete(Text?)` | Deletes the item with that text (case-insensitive). With no argument, **deletes all**. |
| `m.DeleteAll()` | Deletes all items. |
| `m.Rename(Old, New)` | Changes the text. The id and handler are kept. |
| `m.SetColor(Color?, Submenus := true)` | Background color; with no color, the normal one. |
| `m.SetIcon(Text, "path.ico")` | Item icon. `.ico` only (see limitations). |
| `m.Check(Text)` / `m.Uncheck(Text)` | Checks / unchecks. |
| `m.ToggleCheck(Text)` | Flips the check mark. |
| `m.Enable(Text)` / `m.Disable(Text)` / `m.ToggleEnable(Text)` | Enables / disables (gray) / flips. |
| `m.SetDefault(Text)` | **Double-click** item on the tray icon (only `A_TrayMenu`). |
| `m.Count` | **Property** (not a method): number of items, **not counting separators**. |
| `m.Show(X?, Y?)` | Opens the menu and returns the text of the chosen item (see below). |

An item is named by its text or by its position (`"2&"`). If it does not exist,
`TargetError` is thrown, as in AHK v2. `Add` with the text of an item that
already exists changes it, it does not repeat it.

`m.Count` is a property, so it is read without parentheses: `n := m.Count`. It
also updates itself after every change.

### `Show()` and handlers

`Show()` is **modal**: it blocks the script inside `TrackPopupMenu` until the
user chooses an item or closes the menu. After that:

- if an item was chosen, **its handler is called** with `(Text, Position, Menu)`
  and `Show()` **also returns the text**;
- if it was canceled (click outside or `Esc`), it returns `""` and calls nobody.

```ahk
m := Menu()
m.Add("Open", OnChoose)
m.Add("Exit", OnChoose)

OnChoose(item, pos, menu) {
    FileAppend("chosen: " . item . " (" . pos . ")`n", A_ScriptDir . "\menu.log")
}

chosen := m.Show()
if (chosen = "") {
    ; the user closed the menu without choosing
}
```

Without coordinates (`m.Show()`) the menu appears at the **cursor**; with
`m.Show(x, y)` at the given point. The position the handler receives is
**1-based** within its menu.

In headless mode (`--no-dialog`, `ARK_NO_DIALOG=1`, or a session without a
desktop) `Show()` **opens nothing and returns `""`**: this way a probe or a
scheduled task does not hang waiting for a click that will never come.

## The window menu bar: `MenuBar()`

AHK v2 declares `class MenuBar extends Menu`. AutoRustKey respects it: a
`MenuBar()` is a `Menu()` with a different `Type()` and **no `Show()`** (trying
to open a bar as a popup menu throws an exception, just as in AHK v2). It is
built with the same methods, `Menu()` submenus are attached to it, and it is
assigned to a window:

```ahk
mb := MenuBar()
fileMenu := Menu()
fileMenu.Add("&Open...", OnChoose)     ; handler(Text, Position, Menu)
fileMenu.Add("&Save", OnChoose)
fileMenu.Add()                         ; separator
fileMenu.Add("&Exit", OnExitApp)
mb.Add("&File", fileMenu)

g := Gui("", "Editor")
g.MenuBar := mb                         ; can be done BEFORE g.Show()
g.Show("w640 h380")
g.Wait()

OnChoose(item, pos, menu) {
    ; `menu` is the Menu where the item lives, not the root bar
}
```

`g.MenuBar := ""` **removes** the bar. The property can also be read: it is `""`
until assigned, and `Type(g.MenuBar)` returns `"MenuBar"` afterwards. As an ARK
extension there are also the classic API `GuiSetMenuBar(id, mb)` /
`GuiSetMenuBar(id, "")` (alias `GuiMenuBar`) and the method `g.SetMenuBar(mb)`.
The guided example is `examples/demos/3_manual.ark`.

### Custom bar and native bar

A native `Gui()` window is a Windows window like AutoHotkey v2: Windows draws
the title bar and, when `g.MenuBar` is set, the native menu row. `NativeTitleBar`
is not an option of `Gui()`: `Gui("NativeTitleBar ...")` gives
`Invalid option.`; `-Caption` removes the title bar.

In an `.arkui` window, ARK's custom title bar is used by default. It draws the
top-level `MenuBar` items next to the icon and title. Submenus open below their
label. A top-level item with a direct handler acts as an action/link; `SetIcon`
can add an `.ico` icon to it. If the label is empty, only has spaces, or uses
zero-width characters (`Chr(8203)`, `Chr(8204)`, `Chr(8205)`, BOM), the entry is
drawn as a square 26×26 button with the icon centered; that is how you make
icon-only buttons in the bar. Actions can be added and removed after assigning
the bar. The background, text and border of the custom bar follow the window's
active skin; color changes and live action changes are shown in
`examples/demos/3_manual.ark`. The custom bar is drawn inside the client area
and shares its double-buffered repaint, with working ARK minimize,
maximize/restore and close buttons. Set `caption: false` in the `.arkui`
`window { }` block to remove the title bar.

### How it works inside

- The interpreter stores **models** (`MenuModel`), never `HMENU`: only the model
  crosses to the GUI thread through `GuiCmd::SetMenuBar { model, reply }`.
- In an `.arkui` window, the GUI thread keeps the model and draws its labels on
  the ARK bar; `TrackPopupMenu` shows the submenus and returns the chosen id. In
  a native `Gui()`, the same model is compiled to an `HMENU` and connected with
  `SetMenu` / `DrawMenuBar`.
- Both paths publish `"menuselect"` with the same id. The interpreter calls the
  handler of `Menu.Add(Text, Handler)` with `(Text, 1-based Position, Menu)`,
  where `Menu` is the menu that owns the item. That third argument is the menu
  where the item was added, **not** the root bar.
- AHK v2 has no `MenuSelect` event. If the item **has no** handler, ARK falls
  back to the normal event model and supports `g.OnEvent("MenuSelect", …)` as an
  extension; `GuiWait` returns `[ItemText, "menuselect"]` (the internal numeric
  id is translated to the item text).
- **Live changes**: `Add`, `Insert`, `Delete`, `Check`, `Enable`, `Rename`… on
  the bar or on any of its submenus rebuild the attached bar without assigning it
  again. The runtime keeps the parent→submenu links and resolves a *live* copy of
  each model on every refresh (with a depth cap in case a script attaches a menu
  to itself).

### Bar limitations

- The `&` accelerator **is part of the name**: the handler receives the text as
  written (e.g. `"&Open..."`) and `Check`/`Delete` must include it when looking
  up the item by name. This is the same criterion AHK v2 uses to identify items.
- The custom bar uses the window theme, but popup menus are still native Windows
  menus. A native `Gui()` window uses the Windows frame and menu row.
- Item ids travel in the low 16 bits of `WM_COMMAND`; the counter is global and
  unique per process, just like in popup menus.
- A `MenuBar` **should not** be used as a submenu of another menu (in AHK v2
  submenus are `Menu`). ARK accepts it because it is the same base class, but a
  script that does so is not portable.

## System tray

`A_TrayMenu` is a `Menu()` already created, with **id 0**: the menu that opens
with the **right button** on the icon. It brings the standard AHK v2 items, with
their same names, and whatever the script adds goes below:

| Item | What it does |
|---|---|
| `&Reload Script` | `Reload()` |
| `&Suspend Hotkeys` | Suspends or resumes hotkeys; stays checked |
| `&Pause Script` | Pauses or resumes; stays checked |
| `E&xit` | `ExitApp()` (runs the `OnExit` callbacks) |

`A_TrayMenu.Delete()` removes them (with everything else) and
`A_TrayMenu.AddStandard()` puts them back at the end. `&Open`, `&Help`,
`&Window Spy` and `&Edit Script` are missing: ARK does not have those windows.

```ahk
A_TrayMenu.Add("Show", OnChoose)
A_TrayMenu.Add()
A_TrayMenu.Add("Exit", OnChoose)
A_TrayMenu.SetDefault("Show")     ; double-click on the icon

TraySetIcon(A_ScriptDir . "\icono.ico")
TraySetTooltip("My script — 3 active tasks")
```

| Function | What it does |
|---|---|
| `TraySetIcon(path)` | Sets the icon (`.ico`) in the tray and in the script's windows: title bar, taskbar and Alt+Tab. Returns **1** if it loaded and **0** if not. To change only the windows' icon: `TraySetIcon(path)` and then `TrayRemoveIcon()`. |
| `TraySetTooltip(text)` (alias `TraySetTip`) | Tooltip text when hovering the mouse. |
| `TrayRemoveIcon()` (alias `TrayDeleteIcon`) | Removes the icon. The thread stays alive: `TraySetIcon` puts it back. |

The icon is there **from the moment the script starts**, as in AHK v2, with the
script name as tooltip; `#NoTrayIcon` prevents it. In a script with `.arkui` it
appears only when the tray is touched (`A_TrayMenu.Add`, `TraySetIcon`,
`TraySetTooltip`).

### When clicks are handled

The tray **cannot live in the script thread**: `Shell_NotifyIconW` needs a window
with a message queue and the interpreter is linear (it has no message loop of
its own). That is why there is a **separate thread** (`ark-tray`) with its hidden
window `ArkTrayWindow` and its loop. When the user clicks an item, the id stays
in a **queue** that the interpreter collects at the points where it "breathes":

1. **`Sleep()`** — the natural point,
2. **timers** (`SetTimer`) when they fire,
3. **`g.Wait()`** — the GUI wait loop wakes up every 100 ms while the tray is
   active, so a click is handled even if the window is inactive.

Honest consequence: **if the script does not sleep or wait for events, a tray
click is not handled until it does**. A typical tray script ends in a wait loop,
so in practice you do not notice; but a script doing a long one-minute
calculation will not handle the icon until it finishes.

The handler receives `(Text, Position, Menu)`, as in `Show()`. The position is
the item's position within `A_TrayMenu` (1-based, not counting separators).

## Limitations (and why)

- **Icons: `.ico` only.** `LoadImageW` with `LR_LOADFROMFILE` does not convert a
  `.png` into an `HICON`. `TraySetIcon("logo.png")` returns **0** and leaves the
  previous icon; to use a PNG you have to convert it to `.ico` first.
- **`Show()` is modal.** While a menu is open, the script is stopped inside
  `TrackPopupMenu`: timers do not run, tray clicks are not handled and nothing
  that depends on the interpreter repaints.
- **`Gui.AddMenu` does not exist.** AHK v2 does not have it: the bar is set with
  the `Gui.MenuBar` property (see the previous section). A context menu on a
  button is still `Menu.Show(x, y)`.
- **No `TrayTip` with icon/timeout.** `TraySetTooltip` changes the icon text;
  there is no notification balloon.
- **The tooltip is truncated to 127 UTF-16 units** (`szTip` of
  `NOTIFYICONDATAW`). An emoji counts as two, so a text with emojis is cut
  earlier than its visible length suggests.
- **One icon per process.** The icon id is fixed (`1`): two different scripts
  have two icons, but one script cannot have two.
