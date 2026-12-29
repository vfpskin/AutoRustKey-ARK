# Styled popups — `MsgBox`, `ToolTip`, `TrayTip` and `SplashScreen`

> Only in a script with `.arkui` windows. Without them, `MsgBox`, `InputBox`, `ToolTip` and
> `TrayTip` are the Windows ones, the same as in AutoHotkey v2.

Extension of AutoRustKey (AHK v2 only has `MsgBox`/`ToolTip`/`TrayTip`,
and Windows draws them). Here the four notices are painted with the **same theme
and the same `.arkskin`** as the windows, so they stop looking like grey boxes
and become part of the application.

| Notice | Function | Modal | Closes by itself |
|---|---|---|---|
| Dialog | `MsgBox(Text, Title, Options)` | **yes** (blocks the script) | no |
| Bubble next to the cursor | `ToolTip(Text, X, Y)` | no | with `RemoveToolTip()` |
| Notification | `TrayTip(Text, Title, ms)` | no | yes (5 s by default) |
| Splash screen | `SplashScreen(Text, Title, ms, Png)` | no | yes (`ms = 0` → `CloseSplash()`) |

## What they look like

```
┌─────────────────────────────────────────────┐
│  ┌──┐  Unsaved changes                      │ · vector icon in a pill
│  │? │  There are 3 invoices not saved.      │   the color of the message
│  └──┘  Do you want to save them before exit?│ · title and text on the right
├─────────────────────────────────────────────┤ · separate footer, another tone
│                  [ Yes ] [ No ] [ Cancel ]  │ · buttons on the right
└─────────────────────────────────────────────┘
   (the application window stays behind a dark veil)
```

- The card uses the `text.card` rule of the skin (`background`, `border-color`,
  `radius`). If the skin does not define it, one is built from the theme
  (`panel` + `border` + `border_radius + 4`), so **it also looks good without
  a skin**.
- The `MsgBox` (redesigned in 0.1.92) is a modern dialog: vector icon in a
  rounded pill on the left, bold title and text in a softer tone aligned to
  its right, and a **footer** separated by a thin line with the buttons on the
  right. Width between 400 and 540 px according to the text.
- Icon colors: the **question** uses the skin accent (it is the app asking);
  info blue, success green, warning amber and error red, in lighter tones when
  the card is dark to keep contrast.
- **Modal veil**: if the foreground window belongs to the script, its client
  area is darkened (black `WS_EX_LAYERED` window at 35 %, it swallows clicks)
  and the `MsgBox` is centered over it. Without its own window, it is centered
  on the screen.
- Primary button: `button.primary` (with `:hover`/`:pressed`); if the skin does
  not define it, the accent color. Secondary buttons are painted with the
  card background and an outline, so the fill marks the recommended action.
- The focus ring appears only when navigating with the keyboard (`Tab`, arrows),
  like `:focus-visible` on the web.
- The color of the toast stripe and the splash bar is the one of the **primary
  button of the skin** (or the theme accent).
- The corners are truly rounded: the window is clipped with
  `CreateRoundRectRgn`, and `CS_DROPSHADOW` gives it the shadow.

## `MsgBox`

```ahk
r := MsgBox("Save the changes?", "Confirm", "YesNoCancel Icon?")
; r is "OK", "Cancel", "Yes" or "No"
```

- **Button options**: `OK` (default), `OKCancel`, `YesNo`,
  `YesNoCancel`, `RetryCancel`, `AbortRetryIgnore`. They are accepted in any
  order and case-insensitive.
- **Icons**: `Iconi` (info), `Icon!` (warning), `Iconx` (error), `Icon?`
  (question) and `Icon+` (success, extension). Also `Warning`, `Error`,
  `Question`, `Success` and their equivalents `Aviso`/`Pregunta`/`Exito`.
- **Order**: as in Windows, the affirmative one on the left: "Yes | No | Cancel",
  "OK | Cancel". The texts are given by Windows, in its language.
- **Default button**: `Default2`, `Default3`, `Default4` choose which one
  starts focused and receives `Enter`.
- **Timeout**: `T10` closes the dialog after 10 seconds and returns
  `Timeout`, as in AHK v2. Accepts decimals (`T0.5`).
- **Keyboard**: `Enter` presses the focused button, `Esc` cancels (or "No"/"Abort"),
  `Tab`/`→` move to the next button and `Shift+Tab`/`←` to the previous one.
- **Mouse**: you can drag the dialog from anywhere that is not a button; the
  buttons respond to `hover` and `pressed`.
- Returns **the button name**, same as AHK v2: `OK`, `Cancel`, `Yes`,
  `No`, `Abort`, `Retry` or `Ignore`.

## `ToolTip`

```ahk
ToolTip("Saving...", -1, -1)   ; -1 = next to the cursor
Sleep(800)
RemoveToolTip()
```

- **Screen** coordinates. With negative `X` or `Y` it is placed next to the
  cursor (the default AHK behavior).
- It is a `topmost` window without activation: it does not steal focus.
- Calling again **replaces** the previous one; `RemoveToolTip()` removes it.
- If the skin of the active window has `tooltip-background` in some rule
  (the bubble of the `sidebar`), the `ToolTip` uses that background and
  `tooltip-color` with bold lettering: this way the ToolTips of the buttons
  (`on.mouseover`) look the same as the bubble of the tabs. Without that
  property, the usual card.

## `TrayTip`

```ahk
TrayTip("3 members were saved.", "Club", 5000)
```

- Appears at the bottom right of the **work area** (respects the taskbar:
  `SPI_GETWORKAREA`).
- Closes by itself after the indicated `ms` (5000 by default) or on click.
- The third argument of AHK v2 is an options string; here a number of
  milliseconds is also accepted. A new `TrayTip` replaces the previous one.

## `SplashScreen`

```ahk
SplashScreen("Loading club data...", "AutoRustKey", 2000, A_ScriptDir . "\ark_logo.png")
; ... work ...
CloseSplash()        ; only needed if ms = 0
```

- Centered on the screen, with logo (optional), title, text and a decorative
  progress bar.
- Without a logo it draws a **monogram** with the initial of the title over a
  circle of the accent color.
- `ms = 0` leaves it open until `CloseSplash()`.

## Which skin they use

Each popup uses the **theme and `.arkskin` of the active ARK window**
(`GetForegroundWindow`), which is what makes a `MsgBox` opened from a specific
window come out with its skin even if another window loaded another one later.
If no ARK window is in front (for example, a hotkey that fires from another
application), the last loaded skin and the global theme are used.

There is no separate style setting for `MsgBox`: there is no `MsgBox.Skin` or
appearance parameter. The dialog reuses:

- the **theme** (`Theme`) of that window (or of the `.arkui` that created it), and
- the **full skin** that window loaded with `g.LoadSkin(...)`,
  `ArkUI.LoadSkin(...)` or `GuiLoadSkin(...)`.

Practical consequences:

| Case | What `MsgBox` uses |
|---|---|
| A window with focus and skin | Its theme and its skin. |
| Several windows with different skins | The one of the window that has focus, not the last loaded. |
| No ARK window in front | The last loaded skin (fallback) and the global theme. |
| No skin loaded at all | Only the base theme (dark/light); the dialog still has the card, buttons and typography of the theme. |
| `GuiApplySkin` per control | Does not change the skin of popups; it only affects that control. |

The dialog is built when it is opened: if you change the skin while it is visible,
the change will be seen in the **next** notice, not the one already on screen.
`MsgBox` accepts the **classes** of the skin for its card and its buttons
(`text.card`/`.card`, `button`, `button.primary`), so a normal skin already
styles it without extra configuration.

## Implementation details

- Everything lives in `crates/ark-gui/src/dialogs.rs`. It reuses `Look` (a
  `GuiWindow` without a window) to resolve theme + skin rules with the same
  `resolve()` as the real controls.
- The **size is calculated once**, measuring the text with GDI+ before creating
  the window (`wrap()` breaks by words and returns the lines and the width).
- The dialog runs a modal loop on the script thread (like `MessageBoxW`);
  the other three live in their own thread with `SetTimer` for automatic
  closing, so the script keeps working.
- They are painted with double buffering (`CreateCompatibleBitmap` + `BitBlt`),
  like the windows, so they do not flicker.

## Limitations

- Popups cannot be moved by code (`Move`), only by dragging the dialog from its
  header.
- `ToolTip` uses screen coordinates; there is no `CoordMode`.
