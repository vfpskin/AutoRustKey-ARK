# ARK demos

Three demos, everything in English. The installer ships the files listed in
`installer/demos.txt`.

| # | Files | What it shows | How to use it |
|---|---|---|---|
| 1 | `1_showcase.ark` + `.arkui` + 3 skins | **The ARK showcase**: a seven-page application (Home, Form, Data, Agenda, Report, Effects and Notices) with every control, a sidebar, cards that slide in, animated fields, a PDF report and floating notices | Sidebar to change page; Light, Night and Aurora themes; `F9` saves the form |
| 2 | `2_desktop.ark` + `.arkui` + `.arkskin` | **A whole desktop in one window**: landscapes drawn by the script that follow the time of day, a glass bar and dock, widgets (clock, weather, month, moon, music, year) and eleven windows that can be dragged and snapped | Double-click a title to zoom; right-click the background for the menu; the calculator takes the keyboard |
| 3 | `3_manual.ark` + `.arkui` + 2 skins | **The manuals, live**: thirteen pages (controls, text and buttons, gradients, 83 effects, motion, lists, list colors, SQLite, panels and menus, dialogs, keys and mouse, the language, native windows and other programs). A strip at the bottom always shows the line of code that just ran and what it returned | Pick a subject on the left and touch things; `Dark skin` switches the looks. `The language` shows the real source of each example |

The weather in demo 2 comes from `open-meteo.com`, for the city of the time zone
set in Windows (only the coordinates of that city are sent); without internet it
shows a fixed value. Notes and settings are kept in
`%APPDATA%\ARK\desktop.ini`.

## Running them

```powershell
ark.exe examples\demos\1_showcase.ark
ark.exe examples\demos\2_desktop.ark
ark.exe examples\demos\3_manual.ark
```

Demo 3 keeps its members in `%TEMP%\ark_manual.db`. It never uses the internet.

`Lib` holds the library for `#Include <macros>`; it is not a demo.
