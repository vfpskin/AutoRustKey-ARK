# Manual: how `.ark`, `.arkui` and `.arkskin` work together

This document explains the **union of the three formats** used by an
AutoRustKey application with a declarative interface: the `.ark` script, the
`.arkui` layout document and the `.arkskin` skin. It is meant for readers who
have already seen the `3_manual` demo (`examples/demos/3_manual.ark`) and want
to understand *who does what* and in what order.

- Visual designer manual: [`MANUAL_ARKUI_DESIGNER.md`](MANUAL_ARKUI_DESIGNER.md).
- Short reference for the `.arkui` format: [`ARKUI.md`](ARKUI.md).
- Reference for internal panels: [`PANELS.md`](PANELS.md).
- Full reference for skins: [`SKINS.md`](SKINS.md).

---

## 1. The mental model: three layers, one application

| File | Layer | What it describes | Who reads it | When |
|---|---|---|---|---|
| `.ark` | **Logic** | Data, handlers, events, dynamic panels, timers, SQLite | `ark.exe` (interpreter) | Always |
| `.arkui` | **Structure** | Window, floating panels, tree of containers and controls, sizes, alignment, handler names | `ark.exe` (`ark-ui` crate) | At startup, if `#ArkUI` is present |
| `.arkskin` | **Appearance** | Colors, fonts, borders, gradients, shadows, states | `ark.exe` (`ark-gui` backend) | When loaded or changed live |

The golden rule:

> **`.arkui` decides where everything is and what it is called; `.ark` decides
> what happens when you interact; `.arkskin` decides how it looks.**

A `.arkui` **contains no logic**: only the *name* of the handler
(`on.click: Save`). An `.arkskin` **contains no structure**: only style rules.
An `.ark` **contains no layout coordinates** when it uses `.arkui`: the engine
calculates the layout.

---

## 2. Lifecycle of an application with the three files

```
ark.exe demo.ark
   │
   ├─ 1. Reads demo.ark and looks for the #ArkUI directive
   │       #ArkUI "demo.arkui"
   │
   ├─ 2. Resolves the path from the folder of the .ark
   │       demo.arkui  →  Document::parse()  →  Document::validate()
   │
   ├─ 3. Creates the GUI (hidden) with the controls and panels from the .arkui
   │       ArkUI["id"] and ArkUI.Panels["id"] become available to the script
   │
   ├─ 4. Runs the auto-execute section of the .ark
   │       opens SQLite, applies skin, configures columns, shows panels...
   │
   ├─ 5. Shows the window and enters the event loop
   │
   └─ 6. Each click/change/size → .ark handler → ArkUI["id"] → repaint
```

Details:

- Without `#ArkUI`, behavior is as usual: the traditional AutoRustKey GUI
  remains intact.
- `#ArkUI` is processed **before** the AHK parser, so `--check` also validates
  the `.arkui` document and warns if it is missing or invalid.
- The directive can appear only **once**, must be relative to the `.ark` and
  must end in `.arkui`. Example: `#ArkUI "app.arkui"`.
- Skin load order depends on the script: the skin can be loaded from the
  auto-execute section, before showing the window.

### 2.1 Directives interpreted by ARK

`#Requires` is **optional**: it is not needed in the examples or in the
templates. If it appears, ARK validates the AutoHotkey version and the
architecture against `2.0.31`; it does not ignore it. That is why the examples
no longer include it.

| Directive | Behavior |
|---|---|
| `#ArkUI "file.arkui"` | ARK-specific: loads the declarative layout. Once, and relative to the `.ark`. |
| `#Include` / `#IncludeAgain` | Expands the file at that point; `#Include` deduplicates. |
| `#SingleInstance Off/Ignore/Force/Prompt` | Controls the second instance of the script. |
| `#HotIf` / `#IfWinActive` / `#IfWinExist` | Condition for the following hotkeys. `#HotIf` accepts any expression (`#HotIf Mode = 1`). |
| `#SuspendExempt` | Exempts the following hotkeys from `Suspend`. |
| `#Requires AutoHotkey v2.0` | Optional; if present, it is validated against AHK 2.0.31 and the architecture. |
| `#Warn`, `#MaxThreads...`, `#Persistent` | No semantics of their own in ARK; do not use them as if they existed. |

---

## 3. The `.ark` layer: the brain

### 3.1 Minimum structure of a script with `.arkui`

```ahk
#ArkUI "app.arkui"

; --- auto-execute: prepare data and controls ---------------------------
db := SqliteDB(A_LocalAppData . "\my.db")
ArkUI.LoadSkin(A_ScriptDir . "\theme.arkskin")
ArkUI["list"].ModifyCol(1, "200")
ArkUI["list"].ModifyCol(3, "110 Right")   ; header and cells to the right

; --- handlers: the names must match the .arkui -------------------------
Save(ctrl, event) {
    ArkUI["status"].Text := "Saved: " . ArkUI["name"].Value
}

Quit(gui, event) {
    ExitApp()
}
```

### 3.2 What `.ark` provides

| Responsibility | Typical form |
|---|---|
| Declare the directive | `#ArkUI "app.arkui"` |
| Access a declared control | `ArkUI["id"].Text`, `.Value`, `.ModifyCol()`, `.Stretch` |
| Handle a declared event | `Save(ctrl, event)` with 2 parameters |
| Handle window close | `Quit(gui, event)` from `on.close` |
| Change appearance live | `ArkUI.LoadSkin(path)` |
| Create floating panels | Declared in the `.arkui`: `panel <id> { ... }` block |
| Open/close a declared panel | `ArkUI.Panels["id"].Show()` / `.Hide()` |
| Dynamic panels (created in a loop) | `ArkUI.Panel("x… y… w… h… Dismiss")` |
| Center a dynamic panel | `panel.Center()`; declared panels center themselves on `Show()` |
| Persist data | `SqliteDB(...)`, `db.Query(...)`, `db.Exec(...)` |
| Repeat tasks | `SetTimer(...)` |

The global `ArkUI` object is the same GUI object that the document creates;
that is why it works both to read controls and to load skins or create panels.

### 3.3 Handler rule

The `.arkui` stores only an **ASCII identifier** per event:

```text
control save {
  on.click: Save
}
```

The `.ark` must define a function with that exact name and two parameters:

```ahk
Save(ctrl, event) {
    ; ctrl  = control object that fired the event
    ; event = "click"
}
```

If the name does not exist, the click simply does not find the handler: always
check the spelling in both files. For `window.on.close`, the first argument is
the GUI object and the second is `"close"`.

### 3.4 Panels: declarative structure, lifecycle in the script

Panels are not Windows windows: they are regions that live inside the client
area of the main GUI, share skin and focus, and do not appear in the taskbar.
In `arkui 3` **they are defined in the `.arkui`**, with their own layout tree
and no coordinates:

```text
panel new_book {
  width: 430
  height: 380
  position: center
  radius: 14
  dismiss: true
  visible: false
  on.close: CancelBook

  stack vertical body {
    spacing: 6
    padding: 18
    control edit title {
      text: ""
      width: fill
      height: 34
      class: input
    }
  }
}
```

The script only keeps the reference and decides when to open it:

```ahk
newPanel := ArkUI.Panels["new_book"]
newPanel.Show()
ArkUI["title"].Value := ""
```

`Show()` resolves centering on the GUI thread, so it works the same with the
window at its initial size, maximized or resized (`follow-window: true` also
repositions the panel on resize). The dynamic API `ArkUI.Panel("x… y…")` is
still available for panels created at run time. See [`PANELS.md`](PANELS.md).

### 3.5 Comments in `.ark`

There are two forms, as in AHK v2:

```ahk
; one-line comment
x := 1  ; also at the end of a line

/*
   Block comment: it only opens at the start of a line
   (spaces before it are allowed).
*/
y := 2

/* another block
*/ w := 4   ; code after `*/` at the start of a line runs
```

- `;` comments from its position to the end of the line.
- `/*` opens a block only at the **start of a line** (after spaces).
- `*/` closes it at the **start or end of a line**. Code after `*/` at the start
  of a line runs.
- They do not nest: the closing `*/` ends the block.
- `x := 1 /* c */` is an **error** (`Missing operand.`): the `/*` is not at the
  start of a line.
- A block without `*/` **silently comments out the rest of the file**.
- Block comments are discarded **before** resolving `#Include` and `#ArkUI`,
  so a commented directive is not expanded and does not fail if it points to
  a file that does not exist.
- The block does not change line numbering: parser errors and `A_LineNumber`
  still point to the real line number.

Traps to keep in mind:

| What you write | What happens |
|---|---|
| `a := 10 // 3` | **Not a comment**: `//` is integer division, `a` is 3. |
| `Send "a /* b"` | The `/*` is inside a string: it is text, not a comment opener. |
| `; see /* weird` | The `/*` is after a `;`: it belongs to the line comment. |

In `.arkui`, `;`, `//` and `/* ... */` are accepted; in `.arkskin`, `/* ... */`,
`//` and `;` at the start of a line. See §4.4 and §5.3.

### 3.6 Tests: `ark --test`

A test file is a normal `.ark` with functions whose name starts with `Test_`.
Each one is a test: it passes if it finishes without an error.

```ahk
#Include "..\lib\members.ark"

Test_AddMember() {
    s := AddMember("Ana", 1990)
    AssertEq(s.Name, "Ana")
    Assert(s.Id > 0, "the member has an id")
}
```

```
ark.exe --test tests\test_members.ark   ; one file
ark.exe --test tests                    ; every test_*.ark in the folder
```

- First it runs the top-level part of the file (setup); then each `Test_*` in
  the order in which it is written.
- `Assert(cond, msg?)` fails if `cond` is false. `AssertEq(actual, expected,
  msg?)` compares as text (`4` and `"4"` are equal) and shows both values; for
  objects use `Assert`.
- Any error inside the test also makes it fail, with the line.
- Exit code: 0 if all pass; 1 if any fails or there are no tests. Useful for
  a `.bat` or a scheduled task.
- Hotkeys are not installed and the window loop is not started: a test that
  calls `MsgBox` stays waiting. Example: `examples\tests\test_lenguaje.ark`.

---

### 3.7 See what happens: `ark --trace`

`ark.exe --trace app.ark` writes `app.trace.log` next to the script, with one
line per window event, timer, hotkey and menu item, and the time since startup:

```
     642 ms  gui    gui1 button c2 click -> __ark_lambda_1
     650 ms  gui    gui1 button c3 click (no handler)
    1001 ms  timer  UpdateClock
    1500 ms  hotkey ^j
```

It is most useful for the "I click and nothing happens" case: if the event
appears with `(no handler)`, it arrived but `OnEvent` was not registered; if it
does not appear, the click never reached the window. The file is written line
by line, so nothing is lost even if the script ends with `ExitApp` or with an
error.

---

## 4. The `.arkui` layer: the skeleton

### 4.1 Header and blocks

```text
arkui 3

designer {
  grid-step: 10
}

window {
  title: "My application"
  width: 1040
  height: 700
  min-width: 900
  min-height: 610
  theme: dark
  on.close: Quit
}

grid root {
  rows: 1
  columns: 1

  stack vertical content {
    spacing: 12
    padding: 18

    control button save {
      text: "Save"
      width: 120
      height: 32
      class: primary
      on.click: Save
    }
  }
}

panel filters {
  width: 360
  height: 240
  position: center
  dismiss: true
  visible: false

  grid body {
    rows: 1
    columns: 1
    padding: 14
    control edit search {
      text: ""
      width: fill
      height: 30
    }
  }
}
```

- The first line must be `arkui 3` (or `arkui 2` for documents without
  panels). `arkui 1` documents are read and migrated in memory to a
  `grid root` + `stack vertical content`; when saved from the designer they
  are written as `arkui 3` if they have panels and `arkui 2` if not. A
  `panel` block requires the `arkui 3` header.
- `designer { grid-step: N }` is only a visual guide for the designer. The
  runtime **ignores** that value.
- `window { ... }` defines the title, initial size, minimums, theme (`dark`,
  `light`, `blue`, `red`, `green`, `nord`, `sunset`), `caption: false` (no
  title bar or min/max/close buttons) and window events (`on.close`,
  `on.size`).
- The root of the tree **must be a `grid`**. Inside it you can nest `grid` and
  `stack`, and add `control`.
- Each `panel <id> { ... }` block (only in `arkui 3`) defines a floating panel:
  `width`, `height`, `position` (`center`/`top-left`), `offset-x`, `offset-y`,
  `radius`, `dismiss`, `visible`, `follow-window`, `class`, `on.close` and a
  `grid`/`stack` root with the controls. The `.ark` accesses it with
  `ArkUI.Panels["<id>"]` and its controls with `ArkUI["<id>"]`.

### 4.2 Containers

| Container | Syntax | Behavior |
|---|---|---|
| Grid | `grid id { rows: R columns: C ... }` | Grid of `R×C` cells (1–64). Each child can set `row`, `column`, `row-span`, `column-span`; if not, it is placed in the first free cell. |
| Vertical stack | `stack vertical id { ... }` | Stacks children from top to bottom; the main axis is Y. |
| Horizontal stack | `stack horizontal id { ... }` | Places children from left to right; the main axis is X. |

Container properties:

| Property | Meaning |
|---|---|
| `width` / `height` | `Auto`, `Fill`, `N` px or `N%` (1–100) |
| `margin` | Outer space inside the parent: `N`, `vertical horizontal` or `top right bottom left` (≥ 0) |
| `gap` or `spacing` | Distance between children |
| `padding` | Inner space of the container; accepts the same three forms as `margin` |
| `align` | `Start`, `Center`, `End`, `Stretch` on the **cross** axis |
| `class` | CSS class applied by the skin |
| `rows` / `columns` | Only in `grid` |

A container without `class` is invisible: it only distributes space. To give
it a background or border, assign it a class and define it in `.arkskin`.

Every container starts with `padding: 8` and `gap`/`spacing: 8`; set them to
`0` if you do not want them. `padding` does not shrink a fixed size: if a
control with `height: 32` does not fit in the inner area of a 36 px row but
does fit in the outer box, the padding gives way and the control keeps its
32 px, centered.

### 4.3 Controls

```text
control combobox category {
  text: "All|Programming|Design|Data"
  width: 20%
  height: 30
  class: input
  on.change: OnCategoryChange
}
```

| Property | Meaning |
|---|---|
| `text` | Initial text; in lists, values separated by `|` |
| `width` / `height` | `Auto`, `Fill`, px or `%` |
| `margin` | Outer space |
| `align` | `Start`, `Center`, `End`, `Stretch` or `Inherit` (inherits from the stack) |
| `wrap` | `Text`: wrap the text to the width. `Edit`: turns wrapping on/off (with `rows`) |
| `rows` | Multiline `Edit`: number of lines (same as `rN` in the `.ark`) |
| `class` | Class for the skin |
| `row`, `column`, `row-span`, `column-span` | Placement in a parent grid |
| `on.<event>` | Handler in the `.ark` |

Supported control types: `button`, `text`, `edit`, `checkbox`, `radio` /
`radiobutton`, `progress`, `slider`, `listbox`, `listview`, `dropdownlist`,
`combobox`, `tab`, `picture`, `datetime`, `monthcal`, `treeview`, `statusbar`,
`groupbox`. Valid events are `click`, `change`, `submit`, `focus`,
`gotfocus`, `losefocus`, `lostfocus`, `doubleclick`, `colclick`, `itemselect`,
`contextmenu`
(and `close`, `size` only on the window).

### 4.4 Syntax rules

- Line comments `;` and `//` outside quoted values. `/* ... */` block comments
  are also accepted, may span lines, and text inside double quotes is left
  alone.
- Strings in `"..."` with escapes `\"`, `\\`, `\n`, `\r`, `\t`.
- IDs, classes and handlers: ASCII identifiers; IDs must be unique.
- Sizes are limited to 1…16384 px.
- No `x`/`y` positions are stored: rectangles are calculated with
  `Document::arrange(width, height)` when showing or resizing.

### 4.5 Common validation errors

| Message | Cause |
|---|---|
| `expected 'arkui 2' or 'arkui 3' as the first line` | Header is missing or wrong |
| `missing 'window { ... }' block` | There is no window block |
| `missing root 'grid ...' block` | The root is not a grid |
| `duplicate layout id` | Two nodes with the same ID |
| `grid ... has no free cells` | Children do not fit in the declared rows/columns |
| `unknown theme` | Unrecognized theme |
| `invalid handler name` | The handler is not a valid ASCII identifier |

---

## 5. The `.arkskin` layer: the skin

### 5.1 Connection with `.arkui`

`.arkui` assigns `class: name` to controls and containers; the skin defines the
`.name { ... }` rule. That is why containers with `class: sidebar`,
`class: hero` or `class: data_grid` change appearance when you load another
`.arkskin` without rebuilding the window.

```css
.sidebar {
    background: linear-gradient(#ffffff, #e8efff);
    border-color: #4c6fa8;
    border-width: 1;
    radius: 12;
}

.primary {
    background: linear-gradient(#ffb066, #ff8a8f);
    color: #201018;
}
```

### 5.2 Selectors and specificity

`type`, `#id`, `.class` and states `:hover`, `:pressed`, `:checked`, `:focus`.
They can be combined: `button.primary:hover`. Specificity: `#id` (100) >
`.class` (10) > `:state` (10) > `type` (1); on a tie, the lower rule wins. The
bracket form (`[button:hover]`) is also accepted.

### 5.3 Main properties

`background` (color or `linear-gradient(a, b)`), `color`, `font-family`,
`font-size`, `font-weight`, `border-color`, `border-width`, `radius`, `padding`,
`shadow`, `shadow-color`, `shadow-offset`, `accent-color`, `align`, `wrap`
(line wrapping of `Text`, opt-in),
`scrollbar-track`, `scrollbar-thumb`, `scrollbar-arrow`, `scrollbar-arrow-bg`.
Colors: `#RGB`, `#RRGGBB`, `#AARRGGBB`, `rgb()`, `rgba()` or names.

The gradient is **vertical** and **two-color** (`a` at the top, `b` at the
bottom); in a CSS with three or more stops only the first and the last are
used. To change it from the `.ark` without touching the skin, use
`SetBackground` (§5.5).

The `.arkskin` accepts three comment forms: block `/* ... */` (also across
several lines), line `//` and `;` when it opens the line.

A skin **does not replace the theme**: it only overrides what it declares. If
you make a light skin, cover `text`, `edit`, `listbox`, `listview`,
`dropdownlist`, `combobox`, `checkbox`, `radio`, `tab`, `progress` and `slider`
too. The ARK title bar uses the `window` rule.

### 5.4 Loading and encoding

```ahk
ArkUI.LoadSkin(A_ScriptDir . "\theme-ocean.arkskin")
```

- If the path does not exist as given, it is searched next to the script
  (`A_ScriptDir`).
- UTF-8 (with or without BOM) and UTF-16 with BOM (LE or BE) are accepted.
- The change is **live**: it does not recreate controls or lose state.
- Colors set with `lv.SetCellColor()` / `ColorIf` are not part of the skin
  and survive the change.

### 5.5 Changing the background live: `SetBackground`

The skin sets the starting background; the script can change it whenever it
wants, without reloading it:

```ahk
ArkUI.Panels["fire"].SetBackground("#22C1C3", "#FDBB2D")   ; gradient
ArkUI["box"].SetBackground("#8E2DE2")                       ; solid
ArkUI["box"].SetBackground("")                              ; not valid: error
```

- Two colors: vertical gradient (the first at the top).
- One color: a true flat fill, with no remnants of the previous gradient.
- Accepts `#RGB`, `#RRGGBB`, `#AARRGGBB`, `rgb()`, `rgba()` and names.
- An invalid color **throws an error**: it does not leave the old background
  as if nothing had happened.
- It wins over the skin until the next `ArkUI.LoadSkin()`.

---

## 6. Worked example: the three files in action

The following walk-through uses a small book-library application as a
self-contained example: `library.ark`, `library.arkui` and four
`theme-*.arkskin` files.

| Step | File | What happens |
|---|---|---|
| 1 | `library.ark` | `#ArkUI "library.arkui"` activates the declarative interface. |
| 2 | `library.arkui` | Declares a 1040×700 `window`, `grid root`, `stack app`, toolbar, sidebar at 30%, `table_panel` with `ListView books`. |
| 3 | `library.arkui` | Assigns `class: app_shell`, `hero`, `sidebar`, `data_grid`, `primary`, etc., and events `on.change: OnSkinChange`, `on.doubleclick: OnShowDetails`, `on.close: OnClose`. |
| 4 | `library.ark` | Creates `library.db` in `%LOCALAPPDATA%\AutoRustKey\Examples`, seeds six books and defines the handlers. |
| 5 | `library.ark` | `ArkUI.LoadSkin(A_ScriptDir . "\theme-slate.arkskin")` loads the slate theme; the skin selector calls `ArkUI.LoadSkin()` with the other three. |
| 6 | `library.ark` | `ArkUI["books"].ModifyCol(...)`, `Stretch := true` and `ReloadBooks()` fill the grid from SQLite. |
| 7 | `library.arkui` | Declares the `new_book` and `summary` panels with their controls, `position: center`, `dismiss` and `visible: false`. |
| 8 | `library.ark` | "New book" and "Summary" call `ArkUI.Panels["…"].Show()`; the runtime centers the panel on the GUI thread. |
| 9 | Runtime | A click fires the handler; the handler queries/updates SQLite and writes to `ArkUI["status"].Text`. |

The result: changing the `.arkui` rearranges the interface, changing the
`.arkskin` recolors it and changing the `.ark` changes the behavior, without
mixing responsibilities.

---

## 7. Compilation and distribution

```powershell
ark.exe --check  examples\demos\3_manual.ark
ark.exe --compile examples\demos\3_manual.ark --out Manual.exe
```

- `--check` validates the `.ark` **and** the referenced `.arkui`, without
  opening windows.
- `--compile` generates a self-contained `.exe`: it copies the interpreter
  and adds a format-2 footer:

  ```text
  [script][ui][script_len][ui_len][script_crc][ui_crc][version][ARKCMP1\0]
  ```

- `--icon file.ico` patches the icon **before** adding the footer; the `.exe`
  keeps the script and the `.arkui` embedded.
- `--arch x86|x64` looks for `ark-x86.exe`/`ark-x64.exe` next to the
  interpreter; `--bin` lets you point to another interpreter.
- In the compiled `.exe`, `A_IsCompiled` is `1` and `A_ScriptDir` points to
  the executable's folder.
- The resulting executable **does not need** the external `.arkui`, but it
  **does need the `.arkskin` files** loaded by the script: skins **are not
  embedded**. That is why the installer copies the `3_manual-*.arkskin` files
  next to the example.
- Skin paths are resolved against `A_ScriptDir`; in an installation that is
  the `Examples` folder under `%LOCALAPPDATA%\AutoRustKey`.

Pending in Ark2Exe for future versions: version metadata
(`--set-version`/`--set-company`), executable compression, embedding of
arbitrary files and a graphical wizard. The core (`--compile`, `--icon`,
`--arch`, embedded `.arkui` and `A_IsCompiled`) is already working.

---

## 8. Troubleshooting

| Symptom | Likely cause | Solution |
|---|---|---|
| `panel blocks require the arkui 3 header` | Declarative panel with header 2 | Change the first line to `arkui 3` |
| `ArkUI.Panels` does not exist | Runtime without support for declarative panels | Update `ark.exe` |
| `cannot read .arkui file ...` | Wrong `#ArkUI` path | The path is relative to the folder of the `.ark` |
| `embedded .arkui ... does not match #ArkUI` | You compiled with a different `.arkui` than the current one | Recompile with an updated `ark.exe` |
| The grid looks dark with a light skin | Missing `listview` rule in the skin | Add `listview { background… color… }` |
| Containers do not change color | The class does not match the skin | Check `class:` in `.arkui` and `.class` in `.arkskin` |
| Panels come out off-center | Calculation with `WinGetClientPos` on a dynamic panel | Use `panel.Center()`; in declared panels use `position: center` |
| The handler does not respond | Different name or wrong signature | Same identifier in `on.*` and function `(ctrl, event)` |

---

## 9. Best practices

1. Start with the `.arkui`: choose stable IDs and check that `--check` accepts
   it before writing logic.
2. Use descriptive IDs (`save`, `books`, `category`): they are the only
   interface between `.arkui` and `.ark`.
3. Always put the logic in the `.ark`; do not try to put code in the `.arkui`.
4. Design skins with `class`, not IDs: that way one theme works for several
   windows.
5. Keep the `.arkskin` files next to the `.ark`; the installer already does.
6. Recompile the `.exe` when you change the `.ark` or the `.arkui`; there is
   no need to recompile if you only change a skin.
7. For maximized windows, remember `ArkUI.Show("Maximize")` in the
   auto-execute section of the `.ark`.

---

## 10. References

- [`ARKUI.md`](ARKUI.md) — full syntax of the declarative format.
- [`PANELS.md`](PANELS.md) — declarative panels in `.arkui`, dynamic panels
  and `Panel.Center()`.
- [`SKINS.md`](SKINS.md) — properties and selectors of `.arkskin`.
- [`MANUAL_ARKUI_DESIGNER.md`](MANUAL_ARKUI_DESIGNER.md) — designer manual.
- `examples/demos/3_manual.ark` / `.arkui` + `3_manual-*.arkskin` — live demo
  of the three formats together.
