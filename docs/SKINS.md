# `.arkskin` skins — live window appearance

A skin is a text file with **CSS-like rules** that AutoRustKey applies to the
window and its controls. It is loaded at runtime, so the appearance can be
changed **without recreating the window or losing the state** of the controls.

- Example with three skins and an `.arkui`: `examples/demos/1_showcase.ark` +
  `.arkui` (`ArkUI.LoadSkin`).
- The **shipped** skins (all in `examples/demos/`, installed in `Examples`):

  | File | Name | Palette |
  |---|---|---|
  | `showcase-light.arkskin` | Light | Showcase 1, light |
  | `showcase-night.arkskin` | Night | Showcase 1, dark |
  | `showcase-aurora.arkskin` | Aurora | Showcase 1, light pink and violet |
  | `2_desktop.arkskin` | Desktop | Demo 2, glass and dock |
  | `3_manual-light.arkskin` | Light | Demo 3, light with teal accent |
  | `3_manual-dark.arkskin` | Dark | Demo 3, dark with teal accent |

## 0. Visual editor

`arkskin-designer.exe` (installed next to `ark.exe`) edits a skin while showing
a catalog of controls and containers, applies changes live and opens/saves
`.arkskin` files while preserving the properties it does not know. Manual:
[`MANUAL_SKIN_DESIGNER.md`](MANUAL_SKIN_DESIGNER.md).

## 1. How it is loaded

Skins apply to `.arkui` windows. Load one from the `.ark` script with
`ArkUI.LoadSkin`:

```ahk
#ArkUI "app.arkui"

ArkUI.LoadSkin(A_ScriptDir . "\showcase-light.arkskin")
ArkUI.LoadSkin("showcase-light.arkskin")  ; also looked up next to the script
```

- The change is **live**: it does not recreate controls or lose their state.
- If the path does not exist as is, it is looked up **next to the script**
  (`A_ScriptDir`).
- If the file cannot be read, the call throws a runtime error with the exact
  path it tried to open.
- Skins are accepted in UTF-8 (with or without BOM) and in **UTF-16 with BOM**
  (LE or BE). A file with an invalid encoding gives an error with a message,
  never a silently empty skin.
- `Gui().LoadSkin(path)` runs without error, but `Gui()` uses native controls;
  there is no `g.Skin` property.

## 2. Format

```css
/* comment */
window {
    background: linear-gradient(#1e1e2e, #15151f);
}

text.title {
    font-size: 30;
    font-weight: bold;
    color: #ffb347;
}

button.primary:hover {
    background: linear-gradient(#ffb066, #ff8a8f);
}
```

- Comments: `/* ... */`, and `//` or `;` at the start of a line.
- An unknown property (for example `backgroud`) is ignored and `ark.exe` warns
  on stderr: ``ark: warning: 3_manual-light.arkskin: window: unknown property `backgroud` (ignored)``.
  It is visible with `--console` when running `LoadSkin`, and with `--check`,
  which validates every `"...arkskin"` path written in quotes in the script
  (relative to the script folder, like `A_ScriptDir . "\3_manual-light.arkskin"`).
- `#id` is the control id in the `.arkui` (or its `vName`).
- Selectors: `type`, `#id`, `.class` and the states `:hover`, `:pressed`,
  `:checked`, `:focus`, `:disabled` (they can be combined: `button.primary:hover`).
- Specificity: `#id` (100) > `.class` (10) > `:state` (10) > `type` (1); at
  equal specificity the rule that appears lower wins.
- The bracket format is also accepted (`[button]`, `[button:hover]`).

### Control types

`window`, `text`, `button`, `edit`, `checkbox`, `radio`, `progress`, `slider`,
`listbox`, `listview`, `dropdownlist`, `combobox`, `tab`, `picture`, `toggle`.

`DropDownList` and `ComboBox` use their own selectors (`dropdownlist` and
`combobox`): their colors apply to both the closed field and the dropped-down
list. The shipped skins define both selectors. If you only declare
`listbox`, that does not replace the dropdown rules.

> **`text` and `listview` are different types.** Styling `text` does not change
> the grid: a `listview { … }` rule is required for the `ListView`. If it does
> not exist, the control uses the base theme colors (and a light skin would
> leave the grid dark).

### Properties

| Property | Values | Notes |
|---|---|---|
| `background` | color or `linear-gradient(a, b)` | Background. On `window` it is the window background. |
| `color` | color | Text color. |
| `font-family` | text | e.g. `Segoe UI`. |
| `font-size` | number (px) | In every number, decimals are rounded (`11.5` is 12); a value that is not a number gives a warning in `--check`. |
| `font-weight` | `normal` / `bold` | |
| `border-color` | color | |
| `border-width` | number (px) | `0` = no border. |
| `radius` | number (px) | `999` = fully rounded. |
| `padding` | number (px) | Inner padding. With two values (`8 14`, vertical and horizontal) the horizontal one is used. |
| `shadow` | number | Shadow blur (`none`/`0` = no shadow). |
| `shadow-color` | color | Accepts alpha (`#AARRGGBB`). |
| `shadow-offset` | number (px) | Vertical offset. |
| `transform` | `scale()`, `rotate()`, `translate()`, `skew()` | See "CSS effects". |
| `transition` | `property 300ms curve` | See "CSS effects". |
| `accent-color` | color | `progress` bar, `slider` thumb, active tab, checked `checkbox`/`radio`, lit track of `toggle`. |
| `disabled-background` | color | Exact background of a disabled `toggle`. |
| `disabled-accent-color` | color | Exact lit track of a disabled `toggle`. |
| `disabled-color` | color | Exact text of a disabled `toggle`. |
| `align` | `left` / `center` / `right` | Aligns the control label. **Does not** affect `ListView` cells or headers: use `lv.ModifyCol(N, "Right")` per column. |
| `wrap` | `true` / `false` | Line wrapping in `Text`: the text is distributed across lines within the control width. Opt-in: without this property the text is clipped. The `.arkui` `wrap: true` property wins over the skin. |
| `text-overflow` | `ellipsis` / `clip` | `Text` on one line that does not fit: `ellipsis` ends it in `…`. By default it is clipped. |
| `scrollbar-track` | color | Track of the `ListView` / `ListBox` scrollbar. If missing, it is derived from `color` with alpha. |
| `scrollbar-thumb` | color | The thumb that is dragged. |
| `scrollbar-arrow` | color | The two little triangles (up/down). |
| `scrollbar-arrow-bg` | color | Background of the small box around each triangle. If omitted, the triangle sits directly on the track. |

A container declared in `.arkui` without `class` paints no surface: it only
arranges its children. Give it a class (or create a `#id` rule) when you want
background, border or radius.

### Field, grid and title bar properties

| Selector | Property | Effect |
|---|---|---|
| `edit` | `placeholder`, `prefix`, `suffix`, `hint`, `clearable` | Hint text when empty, dim prefix (`$`), dim suffix (`auto`) and a drawn key on the right (`F2`). Better to declare them in the `.arkui` (same names). |
| `edit`, `button`… | `focus-ring` | 3 px halo outside the border when the control has focus (`#382E7D4F` = green at 22%). |
| `edit`, `text`, `listview` | `placeholder-color`, `muted-color` | Color of hint text and secondary text. |
| `button` | `hint` | Key next to the text (`Enter ↵`); the pair is centered together. |
| `listview` | `row-height`, `header-height` | Row and header height (26 and 28 by default). No header: `-Hdr` option in `Gui.Add("ListView", "-Hdr", ...)`, as in AHK v2. |
| `listview` | `header-background`, `header-color`, `header-font-family`, `header-font-size`, `header-font-weight` | Flat header without dividers, with its own font. |
| `listview` | `selection-background`, `selection-color`, `selection-bar` | Soft selection and 3 px accent bar on the left. |
| `listbox`, `dropdownlist`, `combobox`, `treeview`, `monthcal`, `datetime` | `selection-background`, `selection-color` | Selected item or day. Without them, the accent. |
| `listview` | `stripe: false`, `row-line-color`, `cell-padding` | No zebra striping, 1 px separator between rows, padding around each cell. |
| `listview` | `chip-*`, `badge-*`, `box-*`, `strong-font-family` | Colors and font for styled columns (see below). |
| `window` | `title-background`, `title-color` | Custom title bar with a different color from the window background. |

`ListView` column styles, in the `ModifyCol` options:
`Chip` (soft pill), `Badge` (filled pill, e.g. "NEW"), `Boxes`
(each word in its own small box: `"2 2 2"`), `Strong` (`strong-font-family`) and
`Muted` (`muted-color`). E.g.: `lv.ModifyCol(6, "131 Chip")`.
`s<N>` sets the font size of that column (cells, not the header):
`lv.ModifyCol(9, "146 Muted s11")`.
`chip-palette: #bg #fg, #bg #fg, ...` (on `listview`) gives each value of a
`Chip` column its own color pair, chosen by the first word of the cell: a
numeric code takes pair `n % count` (`21` and `22` never match); a text takes a
stable hash. Without `chip-palette`, all use `chip-background`/`chip-color`.

### Grouped grid, per-value chips, sidebar and panel veil

| Selector | Property | Effect |
|---|---|---|
| `listview` | `chip-map: PAID #bg #fg, PEND #bg #fg, …` | Color pair per word: the `Chip` cell containing `PEND` takes that pair (wins over `chip-palette`). |
| `listview` | `chip-min-width` | Minimum width of each pill, so `PAID`/`PEND`/`DUE` line up. |
| `listview` | `chip-dot-color` | Color of the dot drawn in the corner of a pill whose cell ends in `" •"`. |
| `listview` | `group-background`, `group-color` | Band and title of group rows (`lv.Modify(n, "Group")`). |
| `sidebar` | `selection-background`, `selection-color`, `selection-bar` | Selected item with its own background and accent bar on the left. |
| `sidebar` | `badge-background`, `badge-color`, `badge-alert-background` | Dim `#N` counter; `#*N` uses the alert color. |
| `sidebar` | `header-font-size`, `header-color` | Section titles (`~SERVICES`) smaller and bottom-aligned. |
| `window.<class>` (panel) | `backdrop: #AARRGGBB` | Veil that darkens the whole window (sidebar included) behind the visible panel. |

### Selection chips, avatars, filled hint key and background image

| Selector | Property | Effect |
|---|---|---|
| `dropdownlist`, `combobox` | `dot-color` | 8 px dot before the text (chip-style selector: `● Green Lake ⌄`). |
| `dropdownlist`, `combobox` | `arrow-color` | Simple arrow of that color and **without** the separator line. |
| `listview` | `chip-height`, `chip-radius` | Height and radius of the `Chip` column pill. With `chip-height` the chip is an avatar: square while the text fits (`chip-height: 24; chip-radius: 7;`). |
| `button`, `edit` | `hint-background` | The hint key (`F9`) is filled with that color (accepts alpha, `#261C1745`) instead of outlined. |
| container with `class` | `background-image`, `background-position` | Decorative image at natural size, clipped to the box, above the background and below the children. The relative path is resolved against the `.arkskin` folder. Position: `left`/`center`/`right` + `top`/`bottom` (default `left top`). |

### Cards, tabs and grid with groups

| Selector | Property | Effect |
|---|---|---|
| any | `radius: 10 10 0 0` | Per-corner radius as in CSS (top-left, top-right, bottom-right, bottom-left): the top takes the first and the bottom the third. Also `radius-bottom: 0`. Tabs attached to the content, footer of a card (`radius: 0 0 12 12`). |
| any | `border-top: 4 #0E9F8E` | Color stripe above the box that follows the corner curve (KPI cards). Also `border-top-color` / `border-top-width`. |
| `button` | `hint-color`, `hint-radius` | Text color and radius of the hint key (`999` = pill). |
| `button` | `fit: content` | The box is painted only around the icon and text, aligned according to `text-align` (a pill "12 tasks left" to the right of a row). |
| `text` | `chip-background`, `chip-color`, `chip-font-size`, `chip-radius` | With a text ``"↑ +5`tvs 5.887 last month"``, the part before the tab goes in a pill and the rest beside it in `muted-color`. |
| `listview` | `hover-background` | Background of the row under the mouse (also covers column colors, like `tr:hover td`). |
| `listview` | `suffix-map: ▲ #15803D, ▼ #C2410C` | A cell that ends in `" ▲"` draws that sign smaller and in that color (`"$ 4.997.500 ▼"`). |
| `listview` | `tag-map`, `tag-radius` | `Tags` column: segments separated by `|` equal to a key (`MAIL`, `PRESENTATION PDF`; keys accept spaces) are drawn as a label with those colors. |
| `listview` | `code-background`, `code-color`, `code-font-family` | `Tags` column: the segment that has a path (`\\`) is drawn as code (Consolas by default). |

In `chip-map` the key also accepts spaces (the last two values are the
colors).

A **button** with text ``"Collectors`t19"`` shows the part after the tab as a
hint key (a tab badge) and replaces the skin's `hint`.

Selectors with **multiple classes**: `button.tab.active` requires both classes
(`class: tab active` in the `.arkui`, or `ctrl.Class := "tab active"`) and
weighs more than `button.tab`. Class names accept `-` (`kpi-value`).

ARK column options for `ModifyCol` (added to the `Chip`, `Strong`… style):

| Option | Effect |
|---|---|
| `Sep` | Vertical line on the left of the column (header and rows). |
| `Dot` | Dot in the text color before the pill (`● OK`). |
| `Round6` | Radius of that column's pill (labels `AIMOGASTA`). |
| `HB#EDEFF6` / `HC#4A5270` | Background and text of that column's header. |
| `Tags` | Per-segment cell style (see `tag-map`). A segment that is an image path (`.png`, `.ico`, `.bmp`, `.jpg`, `.gif`) is drawn as an icon the height of a label. |

A column title with `` `n `` (``"PREVIOUS MONTH`nMEMBERS"``) builds a two-line
header: the group goes on top, smaller, and spans the following columns up to
the next one that opens another group; all headers are bottom-aligned and a
title that does not fit wraps to two lines.

`font-family: Inter Bold` (and any `"<Family> Bold"`) is drawn as the base
family in bold: in static TTFs "Inter Bold" is not a family of its own and used
to fall back to the generic font.

In the grid, a cell with no letters or numbers (`"·"`) is drawn as dim text,
without a pill, and in a normal cell the text after a tab
(``"MAIN OFFICE`tNIS 1000339"``) is smaller and dim next to the main text. A
group row accepts `"path\icon.png>TITLE"` in the first cell and the second cell
as dim detail.

`picture` takes `padding` like the other controls: for an exact 16 px icon,
`picture { padding: 0; }`.

Font weights: `font-weight` only distinguishes normal/bold. For Medium or
SemiBold use the family name registered by the static font:
`font-family: Inter SemiBold;`.

Fonts that AutoRustKey installs in `fonts\` (OFL; `ark.exe` registers them at
startup; if they are already installed in Windows the installer does not copy
them):

| Family | Names for `font-family` |
|---|---|
| Inter | `Inter`, `Inter Medium`, `Inter SemiBold`, `Inter Bold` |
| Plus Jakarta Sans | `Plus Jakarta Sans`, `Plus Jakarta Sans Medium`, `Plus Jakarta Sans SemiBold`, `Plus Jakarta Sans Bold`, `Plus Jakarta Sans ExtraBold` |
| JetBrains Mono | `JetBrains Mono`, `JetBrains Mono Medium`, `JetBrains Mono SemiBold`, `JetBrains Mono Bold` |

### Semantic palette (from the skin)

The nine classes with Bootstrap names (`primary`, `secondary`, `success`,
`danger`, `warning`, `info`, `light`, `dark`, `link`) **are declared by each
skin**: the runtime brings no colors of its own for them. A skin that does not
declare them paints those controls with its normal style, like any other
nonexistent class.

The shipped skins already declare them, derived from their own accent and
background:

| Class | Background |
|---|---|
| `primary` | the skin accent |
| `secondary` | the desaturated accent |
| `success` / `danger` / `warning` / `info` | green / red / amber / light blue, with the theme saturation and a slight shift toward its hue; somewhat lighter on dark skins |
| `light` / `dark` | neutrals tinted with the theme hue |
| `link` | the window background (transparent if the skin has no `window` rule), no border or shadow; text in the accent, shifted until it reads at 3:1 |

- The text picks `#212529` or white according to contrast (≥ 4.5:1); the
  border is the background 15% darker; `accent-color` takes the background
  (`progress` bar, checked `checkbox`…).
- Each class brings its `:hover` and `:pressed`, so the generic `button:hover`
  does not override it.
- They are ordinary `.class` rules: they beat `button { … }` and lose against
  `#id`. **Editing a class changes only that class in that skin.** If the skin
  also has a hand-made type rule (`button.primary { … }`), that one wins on
  buttons; the `.primary` from the block covers the rest of the controls.
- The shipped skins define the nine classes with their own colors.

To add the block to your own skin, or regenerate it after changing the accent:

```powershell
.\tools\generar_paleta_skins.ps1                      # all the ones in examples\
.\tools\generar_paleta_skins.ps1 -Path mi-skin.arkskin
```

The accent is taken from `.primary`, otherwise from `accent-color`, otherwise
from the first `button.<class>`. Hand-written text outside the block is not
touched, and a class that the skin already declares (`.danger { … }`) is not
generated.

```text
control button save { text: "Save" class: success }
control button delete { text: "Delete" class: danger }
```

Class names are **case-sensitive**, as in CSS: `class: card` matches `.card`,
but `class: Card` **does not** match `.card`. If the class does not exist, the
control uses the default style without warning; check the exact spelling (and
that the rule is in the loaded skin).

The four scrollbar keys also accept the unhyphenated form (`scrollbg`,
`scrollthumb`, `scrollarrow`, `scrollarrowbg`) because the same parser is used
for inline options. Example:

```css
listview {
    background: #12121f;
    color: #f2f2ff;
    scrollbar-track: #2a1a4a;
    scrollbar-thumb: #ff2ec4;
    scrollbar-arrow: #00e5ff;
    scrollbar-arrow-bg: #1b1030;
}
```

The `showcase-*.arkskin` and `3_manual-*.arkskin` skins already set
`scrollbar-track` and `scrollbar-thumb` on `listview` and `listbox`; use them as
a reference.

### Gradients

`background: linear-gradient(a, b)` paints a **vertical** gradient: `a` is on
top and `b` at the bottom. Valid on any control, on the window background and
on a panel's classes.

- Only **the two endpoints** are used. A CSS gradient with three or more stops
  (`linear-gradient(#a, #b, #c)`) keeps `#a` and `#c`: the intermediate steps
  are ignored.
- The gradient is drawn from edge to edge of the box: `radius`, `border-width`
  and `shadow` combine with it without clipping it.
- To change it from the `.ark` without touching the skin:
  `ctrl.SetBackground(a, b)` or `panel.SetBackground(a, b)`
  (see [`PANELS.md`](PANELS.md)).
- A **container** in the `.arkui` is painted by its class: `stack vertical card
  { class: card_1 }` in the layout and `.card_1 { background: linear-gradient(a, b); }`
  in the skin. The container is an internal `GroupBox`, so it accepts the same
  properties as any box: background, border, radius and shadow.
- `button` and `button.class` are different rules, and `:hover` / `:pressed` go
  in a third one. If you define `button.class` without `button.class:hover`, the
  gradient does not change on hover (automatic highlighting only acts when the
  skin has no `:hover` rule).
- Full reference: six cards and five buttons that only carry `class:` in the
  `.arkui` get their gradient from the skin.

### Progress ring (`progressring`)

| Property | Effect |
|---|---|
| `accent-color` | Progress arc (rounded ends). |
| `track-color` | Ring track, the missing part. Defaults to the theme border color. |
| `color`, `font-family`, `font-size`, `font-weight` | Center number (bold by default, 3 × the theme size). |
| `muted-color` | Subtitle color (uses the theme font). |
| `subtitle-size` | Subtitle size in px. Default, 30% of `font-size`. |
| `thickness` | Ring thickness in px (better in the `.arkui`). |
| `countdown` | `true`: starts full and empties (better in the `.arkui`). |
| `background`, `border-color`, `radius` | Optional: box behind the ring. Without them only the ring is visible. |

Each ring can have its own color with an `#id` rule (the `.arkui` id or the
`vName`): `#cpu { accent-color: #7C86FF; }`.

### Colors

`#RGB`, `#RRGGBB`, `#AARRGGBB`, `rgb(r, g, b)`, `rgba(r, g, b, a)` and names
(`Red`, `White`, `LightBlue`, `Orange`, …). **Hexadecimal is RGB**, not the BGR
of `COLORREF`.

## 3. What a skin must cover

A skin **does not** replace the theme: it only overrides what it declares. What
it does not declare stays with the runtime base theme (dark). So, when writing
a light skin you must explicitly cover:

- `text` (+ `.title`, `.subtitle`, `.section`, `.muted`, `.status`) — text
  colors;
- `edit`, `listbox`, `listview`, `dropdownlist`, `combobox` — backgrounds of
  the input surfaces;
- `checkbox` and `radio` — `color` (label text) and `background` (circle or
  box); if missing, they inherit the theme text color and become unreadable on
  a light skin;
- `sidebar` — `background`, `color`, `accent-color` (selected item),
  `border-color`/`border-width` and `radius`; the collapsed/expanded width is
  declared in the `.arkui`;
- `toggle` — `background` is the off track, `accent-color` the on track, `color`
  the label, `radius` the track radius and `border-color`/`border-width` the
  outline. `:hover` and `:disabled` states; the latter accepts
  `disabled-background`, `disabled-accent-color` and `disabled-color` to set
  the disabled colors without mixing them with the theme;
- `tab` — background and `accent-color` of the active tab;
- `progress`, `slider` — `accent-color`; `track-color` is the `slider` track
  (without it the theme's remains);
- `updown` — `background`, `color` and `border-color`.

The shipped skins already cover all of that and serve as a template.

### Custom title bar

An `.arkui` window using ARK's title bar takes the header from the `window` rule
of the active skin: `background` accepts a color or gradient, `color` determines
the text and `border-color` the bottom border. It does not require a new
selector. When the skin changes, the header and the rest of the window are
repainted together. A native `Gui()` window uses the Windows title bar and does
not take skin colors; `Gui("-Caption")` removes its title bar, and
`caption: false` in `.arkui` removes the ARK title bar.

### CSS effects: `transition`, `transform`, `@keyframes` and `::before`

An effect copied from a page can be pasted almost unchanged. `transition` goes
in the normal rule (animates on enter and leave) and the change goes in
`:hover`, `:pressed`, `:focus`, `:checked` or `:disabled`:

```css
.grow       { transition: transform 300ms ease-out; }
.grow:hover { transform: scale(1.1) rotate(4deg); }
```

- `transform`: `translate`, `translateX/Y` (px), `rotate` (`deg`, `rad`,
  `turn`), `scale`, `scaleX/Y`, `skew`, `skewX/Y`, or `none`. Rotates around
  `transform-origin` (center by default) and is always applied in the order
  move, rotate, skew, scale. `translateZ` and `perspective` are accepted and do
  nothing.
- `transition: property duration curve delay`, several separated by commas.
  Properties: `all`, `background-color`, `color`, `border`, `radius`
  (`border-radius`), `shadow` (`box-shadow`), `transform`, `opacity` and the
  position of `::before` / `::after` (`left`, `width`...). Curves: `ease`,
  `linear`, `ease-in`, `ease-out`, `ease-in-out` and `cubic-bezier(...)`. Also
  `transition-property`, `-duration`, `-timing-function` and `-delay`.
- Lines with a prefix (`-webkit-`, `-moz-`, `-ms-`, `-o-`) are skipped.
- A card (container with `class`) carries with it what is inside. Texts, images
  and cards with effects respond to `:hover`; the script does not receive
  `mouseover` for that.
- The click and `:hover` still count over the control's original position: so a
  button that moves does not flicker when the mouse leaves it.
- Each declaration goes on a single line.
- `@keyframes name { 0% {...} 50%, 75% {...} to {...} }` with `animation:
  name 1s ease-in-out 300ms infinite alternate forwards`, several separated by
  comma, or `animation-name`, `-duration`, `-delay`, `-timing-function`,
  `-iteration-count`, `-direction` and `-fill-mode`. `translate` is in px.
- `::before` and `::after`: two extra boxes per control, drawn between the
  background and the text (`z-index` does not change that). They are positioned
  with `top`, `right`, `bottom`, `left`, `width` and `height` (px or %) and
  carry background, border, radius, shadow and effects. `content` must be `""`.
  Only on buttons, texts and cards.
- The `::before` / `::after` background can be `linear-gradient(135deg, #FFF 45%,
  #AAA 50%, ...)` or `radial-gradient(...)`.
- Also: `opacity`, `overflow: hidden` (clips those boxes), `border: 2px solid
  #2098D1`, `box-shadow: 0 3px 12px rgba(...)` or `inset 0 0 10px ...` (the
  horizontal offset and the spread are ignored) and rules for several selectors
  (`.a:hover, .b:hover { }`).
- `opacity` reaches the whole control (text, image, list) and, on a card,
  everything inside.
- A rule that brings only `animation-delay`, `transition-timing-function`, etc.
  completes the `animation` / `transition` of another rule.
- There is no `filter`, 3D, `steps()` or `@media`. The triangle made with
  transparent borders is replaced by a square rotated 45 degrees (see the speech
  bubbles in demo 3, `examples/demos/3_manual`).
- It applies to what ARK draws (`.arkui`), not to native `Gui()` controls.

### Glass, dock and tooltips (demo 2)

| Property | Values | Effect |
|---|---|---|
| `backdrop-filter` | `blur(18px) saturate(1.5)` | Blurs what is behind the panel or card. Needs a `background` with alpha. |
| `magnify` | number, e.g. `1.5` | Dock: the controls in the container grow as the mouse approaches, up to that scale. |
| `pointer-events` | `none` | The mouse passes through. On a panel only its controls count. |
| `focus-ring` | `tab` | The focus ring appears only when arriving with Tab, not with a click. With a color it is still the ring color. |

`tooltip { }` styles the tooltips declared with `tooltip:` in `.arkui`.

Examples: loading indicators start the animation from the script with
`ctrl.Class := "moving-bar"`, cards can come in one after another, and a line
can grow under the active field.

## 4. Honest limitations

- **`ListView` colors (`SetCellColor`, `ColorIf`, …) are not part of the
  skin**: they are control state and survive a skin change. If the new skin is
  a different tone, manually set colors may clash; they can be removed with
  `lv.ClearColor("All")` and applied again.
- There is no CSS-style inheritance (`@import`, variables, `calc()`).
- `font-style: italic` is ignored (GDI+ draws without italics).
- The `:hover`/`:pressed`/`:focus` states of a control are resolved when
  painting; if the skin does not define them, the runtime applies automatic
  lightening/darkening only on buttons.

## 5. Reproducible verification

```bash
./target/debug/ark.exe --check examples/demos/1_showcase.ark
timeout 10s ./target/debug/ark.exe --console examples/demos/1_showcase.ark
```

In the demo, the three theme buttons in the `THEME` section switch between
Light, Night and Aurora, and the status bar shows the active theme. Changing
the skin keeps the data and the selected row.

## Vertical tabs in `sidebar`

```css
sidebar.tabs {
    background: #1A4590;  color: #B8C7E6;  padding: 8;
    selection-style: tab;  tab-radius: 14;
    selection-background: #EDF1FA;  selection-color: #1A4590;
    selection-bar: #F5A524;          /* mark on the left */
    hover-background: #1AFFFFFF;  hover-color: #FFFFFF;
    icon-tint: true;                 /* single-color PNG, tinted */
    tooltip-background: #0D0F10;  tooltip-color: #F4F4F2;  /* also ToolTip() */
    badge-background: #F5A524;  badge-color: #2A1A00;
}
```

`selection-background` must be the content background so the tab blends with
it. The tooltip appears only with the narrow bar.
