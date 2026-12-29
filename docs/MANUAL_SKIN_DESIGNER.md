# Visual designer for `.arkskin` skins

`arkskin-designer.exe` is the visual appearance editor for AutoRustKey. It works
on a **catalog** with all controls and containers, applies the skin live and
exports a `.arkskin` that `ark.exe` loads without touching the `.arkui`.

## 1. How to open it

```powershell
# With the installed executable, next to ark.exe
arkskin-designer.exe

# Opening an existing skin
arkskin-designer.exe examples\demos\showcase-light.arkskin
```

You can also open it from the Start menu as **Skin Designer**.

## 2. Interface

```
+------------------------+--------------------------------------+
| Elements               |  Catalog                             |
|  Window                |  TEXTS   BUTTONS   INPUTS            |
|  Text.title            |  PROGRESS / SLIDER / TABS            |
|  Button                |  LISTS   CONTAINERS AND PANELS       |
|  Button.primary        |                                      |
+------------------------+--------------------------------------+
                                     +---------------------------+
                                     | Properties (floating)     |
                                     | Selector / State          |
                                     | Fill/Text/Border/...      |
                                     +---------------------------+
```

- **Elements**: a list **inside the main window**, not a
  separate window. The **Elements** button shows/hides it; when you hide it, the
  catalog takes up the full width. When you click any control in the catalog,
  the corresponding row is selected automatically in this list.
  The first targets are the types and variants (`Text`, `Text.title`,
  `Button`, `Button.primary`, …). If you open a skin with custom classes they
  appear at the end marked `(skin)`.
- **Catalog**: it shows each type with its classes and states. A click selects
  that target and highlights it. Clicking the background selects `window`. The
  wheel scrolls the catalog if it does not fit.
- **Properties**: **floating** window (it does not take up the full height). You
  can move it, and closing it with the X only hides it; the **Props** button on
  the toolbar shows it again while keeping the selection.
  - **Fill**: solid or vertical two-color gradient.
  - **Text**: color, Font, Size, Weight, Align and Wrap.
  - **Border**: Color, Width, Radius and Padding.
  - **Shadow**: Color with alpha, Blur and Offset.
  - **Extras**: `accent-color`, the four scrollbar colors and the fields
    `Fill (off)`, `Accent (off)` and `Text (off)`, which set
    `disabled-background`, `disabled-accent-color` and `disabled-color`.
  - Each color field has a **sample box**. Clicking it opens the **Windows color
    picker** to choose with the mouse; when you accept, the code
    (`#AARRGGBB` or `#RRGGBB`) and the sample are updated. The current alpha
    is preserved.
- **Apply** (top right) applies the fields to the current selector.

## 3. Default class, type for the general case

- `button` affects **all** buttons.
- `button.primary` affects only those that have `class: primary` in the `.arkui`.
- `.card` / `.dialog` style containers and panels by their class. The format has
  no `panel` selector; the panel uses the class you give it in the `.arkui`.

When you select a sample with a class, the editor uses the selector with the
class; the `Button` entry in the list uses the type selector.

## 4. States

Normal window and the `Hover`, `Pressed`, `Checked`, `Focus` states. When you
change the state, the inspector loads/edits `selector:state` (for example
`button.primary:hover`) and the catalog forces that state on the selected
sample so you can see the result.

## 5. Opening an existing skin

- **Open** reads the `.arkskin` and applies it to the catalog.
- Rules, their order and the properties the editor does not know are preserved;
  a rule you do not touch is saved **byte for byte** as it was (comments
  included).
- Classes/types that are not in the catalog are added to **Elements** with the
  `(skin)` suffix.
- **Save** writes the opened file. **Save As** lets you choose another one.
- **Export** copies the `.arkskin` to the clipboard.

If there are unsaved changes, **New**, **Open** and closing the main window ask
for confirmation with a native prompt ("Save changes to ...?" with Yes / No / Cancel):
Yes saves before continuing (if the file was never opened or saved, it opens
**Save As**), No discards the changes and Cancel leaves the editor as it was.
Reverting a property to its original value does not count as an unsaved change.

## 6. Limits the editor reflects

- Gradients are vertical only and use **two** colors.
- One state per selector (the engine only stores one).
- No variables, imports, animations or `font-style: italic`.
- `text` and `listview` are different types.
- The skin only overrides what it declares; the rest follows the base theme
  (selector **Base theme**: Dark/Light for the preview).
- The per-cell colors of the `ListView` are not part of the skin.
- `#id` selectors are not shown in the catalog (there is no real instance), but
  they are preserved when opening and saving.

## 7. Recommended flow

1. Open the designer (or an existing skin).
2. Select an element and its state.
3. Change the colors/properties and click **Apply**.
4. Check the catalog; change the state to see `hover`/`pressed`.
5. **Save** or **Export** and load the skin in your app with `ArkUI.LoadSkin(...)`.
