# ARK compatibility with AutoHotkey v2

Generated with `ark --compat > docs\AHK_V2_COMPATIBILITY.md`; do not edit by hand
(`cargo test` fails if it is out of date). A function counts as
implemented if `ark --check` recognizes it; a variable, if the interpreter
gives it a value; a method, if its class dispatcher handles it; a
directive, if ARK does something with it; a syntax construct, if its test
script runs and gives the result of AHK v2. Being implemented does not
guarantee that it accepts all AHK v2 options. The reference lists
and test scripts are in `crates/ark-cli/src/ahk_v2.rs`. Object
properties are not counted yet.

| | AHK v2 | In ARK | Missing |
|---|---|---|---|
| Functions | 376 | 376 (100 %) | 0 |
| Variables `A_*` | 132 | 132 (100 %) | 0 |
| Methods | 146 | 146 (100 %) | 0 |
| Directives | 19 | 19 (100 %) | 0 |
| Syntax | 72 | 72 (100 %) | 0 |

## Missing functions (0)



## Missing variables (0)



## Missing methods (0)



## Missing directives (ignored) (0)



## Missing syntax (0)


## Known behaviour differences (7)

Written by hand in `ahk_v2::BEHAVIOUR`: they cannot be detected by running.

- In an `.arkui` window (which AHK does not have), a second event from the same control waits for its running handler to finish.
- `.arkui` is drawn with GDI+: its controls are not Win32 windows, so they have no HWND of their own. `ControlClick` on them fires their `Click` event. `Gui()` uses native Windows controls, like AHK.
- `GuiCtrl.GetPos` of a `.arkui` control returns the box ARK stores; it does not see what anchors move when resizing.
- Extensions: ARK accepts functions and methods that AHK does not have (`g.Wait()`, `DbOpen`, `HtmlPrint`, `UIA`...). A script can use those names for its own things: its own take precedence.
- `class {` without a name and some meaningless expressions (`x < not y`): AHK accepts them when loading; ARK rejects them.
- If `#HotIf` takes longer than the Windows limit (300 ms) on a key-release hotkey (`F1 up::`), that hotkey may be missed.
- A `Ctrl`, `Shift` or `Alt` that the script itself sends when firing a hotkey from its `Send` may not be seen with `GetKeyState` inside that hotkey.

## Implemented functions (376)

`Abs`, `ACos`, `Array`, `ASin`, `ATan`, `BlockInput`, `Buffer`,
`CallbackCreate`, `CallbackFree`, `CaretGetPos`, `Ceil`, `Chr`, `Click`,
`ClipboardAll`, `ClipWait`, `ComCall`, `ComObjActive`, `ComObjArray`,
`ComObjConnect`, `ComObject`, `ComObjFlags`, `ComObjFromPtr`, `ComObjGet`,
`ComObjQuery`, `ComObjType`, `ComObjValue`, `ComValue`, `ControlAddItem`,
`ControlChooseIndex`, `ControlChooseString`, `ControlClick`,
`ControlDeleteItem`, `ControlFindItem`, `ControlFocus`, `ControlGetChecked`,
`ControlGetChoice`, `ControlGetClassNN`, `ControlGetEnabled`,
`ControlGetExStyle`, `ControlGetFocus`, `ControlGetHwnd`, `ControlGetIndex`,
`ControlGetItems`, `ControlGetPos`, `ControlGetStyle`, `ControlGetText`,
`ControlGetVisible`, `ControlHide`, `ControlHideDropDown`, `ControlMove`,
`ControlSend`, `ControlSendText`, `ControlSetChecked`, `ControlSetEnabled`,
`ControlSetExStyle`, `ControlSetStyle`, `ControlSetText`, `ControlShow`,
`ControlShowDropDown`, `CoordMode`, `Cos`, `Critical`, `DateAdd`, `DateDiff`,
`DetectHiddenText`, `DetectHiddenWindows`, `DirCopy`, `DirCreate`,
`DirDelete`, `DirExist`, `DirMove`, `DirSelect`, `DllCall`, `Download`,
`DriveEject`, `DriveGetCapacity`, `DriveGetFileSystem`, `DriveGetLabel`,
`DriveGetList`, `DriveGetSerial`, `DriveGetSpaceFree`, `DriveGetStatus`,
`DriveGetStatusCD`, `DriveGetType`, `DriveLock`, `DriveRetract`,
`DriveSetLabel`, `DriveUnlock`, `Edit`, `EditGetCurrentCol`,
`EditGetCurrentLine`, `EditGetLine`, `EditGetLineCount`,
`EditGetSelectedText`, `EditPaste`, `EnvGet`, `EnvSet`, `Error`, `Exit`,
`ExitApp`, `Exp`, `FileAppend`, `FileCopy`, `FileCreateShortcut`,
`FileDelete`, `FileEncoding`, `FileExist`, `FileGetAttrib`,
`FileGetShortcut`, `FileGetSize`, `FileGetTime`, `FileGetVersion`,
`FileInstall`, `FileMove`, `FileOpen`, `FileRead`, `FileRecycle`,
`FileRecycleEmpty`, `FileSelect`, `FileSetAttrib`, `FileSetTime`, `Float`,
`Floor`, `Format`, `FormatTime`, `GetKeyName`, `GetKeySC`, `GetKeyState`,
`GetKeyVK`, `GetMethod`, `GroupActivate`, `GroupAdd`, `GroupClose`,
`GroupDeactivate`, `Gui`, `GuiCtrlFromHwnd`, `GuiFromHwnd`, `HasBase`,
`HasMethod`, `HasProp`, `HotIf`, `HotIfWinActive`, `HotIfWinExist`,
`HotIfWinNotActive`, `HotIfWinNotExist`, `Hotkey`, `Hotstring`, `IL_Add`,
`IL_Create`, `IL_Destroy`, `ImageSearch`, `IndexError`, `IniDelete`,
`IniRead`, `IniWrite`, `InputBox`, `InputHook`, `InstallKeybdHook`,
`InstallMouseHook`, `InStr`, `Integer`, `IsAlnum`, `IsAlpha`, `IsDigit`,
`IsFloat`, `IsInteger`, `IsLabel`, `IsLower`, `IsNumber`, `IsObject`,
`IsSet`, `IsSetRef`, `IsSpace`, `IsTime`, `IsUpper`, `IsXDigit`,
`KeyHistory`, `KeyWait`, `ListHotkeys`, `ListLines`, `ListVars`,
`ListViewGetContent`, `Ln`, `LoadPicture`, `Log`, `LTrim`, `Map`, `Max`,
`MemberError`, `MemoryError`, `Menu`, `MenuBar`, `MenuFromHandle`,
`MenuSelect`, `MethodError`, `Min`, `Mod`, `MonitorGet`, `MonitorGetCount`,
`MonitorGetName`, `MonitorGetPrimary`, `MonitorGetWorkArea`, `MouseClick`,
`MouseClickDrag`, `MouseGetPos`, `MouseMove`, `MsgBox`, `Number`, `NumGet`,
`NumPut`, `ObjAddRef`, `ObjBindMethod`, `Object`, `ObjFromPtr`,
`ObjFromPtrAddRef`, `ObjGetBase`, `ObjGetCapacity`, `ObjHasOwnProp`,
`ObjOwnPropCount`, `ObjOwnProps`, `ObjPtr`, `ObjPtrAddRef`, `ObjRelease`,
`ObjSetBase`, `ObjSetCapacity`, `OnClipboardChange`, `OnError`, `OnExit`,
`OnMessage`, `Ord`, `OSError`, `OutputDebug`, `Pause`, `Persistent`,
`PixelGetColor`, `PixelSearch`, `PostMessage`, `ProcessClose`,
`ProcessExist`, `ProcessGetName`, `ProcessGetParent`, `ProcessGetPath`,
`ProcessSetPriority`, `ProcessWait`, `ProcessWaitClose`, `PropertyError`,
`Random`, `RegCreateKey`, `RegDelete`, `RegDeleteKey`, `RegExMatch`,
`RegExReplace`, `RegRead`, `RegWrite`, `Reload`, `Round`, `RTrim`, `Run`,
`RunAs`, `RunWait`, `Send`, `SendEvent`, `SendInput`, `SendLevel`,
`SendMessage`, `SendMode`, `SendPlay`, `SendText`, `SetCapsLockState`,
`SetControlDelay`, `SetDefaultMouseSpeed`, `SetKeyDelay`, `SetMouseDelay`,
`SetNumLockState`, `SetRegView`, `SetScrollLockState`,
`SetStoreCapsLockMode`, `SetTimer`, `SetTitleMatchMode`, `SetWinDelay`,
`SetWorkingDir`, `Shutdown`, `Sin`, `Sleep`, `Sort`, `SoundBeep`,
`SoundGetInterface`, `SoundGetMute`, `SoundGetName`, `SoundGetVolume`,
`SoundPlay`, `SoundSetMute`, `SoundSetVolume`, `SplitPath`, `Sqrt`,
`StatusBarGetText`, `StatusBarWait`, `StrCompare`, `StrGet`, `String`,
`StrLen`, `StrLower`, `StrPtr`, `StrPut`, `StrReplace`, `StrSplit`,
`StrTitle`, `StrUpper`, `SubStr`, `Suspend`, `SysGet`, `SysGetIPAddresses`,
`Tan`, `TargetError`, `Thread`, `TimeoutError`, `ToolTip`, `TraySetIcon`,
`TrayTip`, `Trim`, `Type`, `TypeError`, `UnsetError`, `UnsetItemError`,
`ValueError`, `VarSetStrCapacity`, `VerCompare`, `WinActivate`,
`WinActivateBottom`, `WinActive`, `WinClose`, `WinExist`, `WinGetClass`,
`WinGetClientPos`, `WinGetControls`, `WinGetControlsHwnd`, `WinGetCount`,
`WinGetExStyle`, `WinGetID`, `WinGetIDLast`, `WinGetList`, `WinGetMinMax`,
`WinGetPID`, `WinGetPos`, `WinGetProcessName`, `WinGetProcessPath`,
`WinGetStyle`, `WinGetText`, `WinGetTitle`, `WinGetTransColor`,
`WinGetTransparent`, `WinHide`, `WinKill`, `WinMaximize`, `WinMinimize`,
`WinMinimizeAll`, `WinMinimizeAllUndo`, `WinMove`, `WinMoveBottom`,
`WinMoveTop`, `WinRedraw`, `WinRestore`, `WinSetAlwaysOnTop`,
`WinSetEnabled`, `WinSetExStyle`, `WinSetRegion`, `WinSetStyle`,
`WinSetTitle`, `WinSetTransColor`, `WinSetTransparent`, `WinShow`, `WinWait`,
`WinWaitActive`, `WinWaitClose`, `WinWaitNotActive`, `ZeroDivisionError`

## Implemented variables (132)

`A_AhkPath`, `A_AhkVersion`, `A_AllowMainWindow`, `A_AppData`,
`A_AppDataCommon`, `A_Args`, `A_Clipboard`, `A_ComputerName`, `A_ComSpec`,
`A_ControlDelay`, `A_CoordModeCaret`, `A_CoordModeMenu`, `A_CoordModeMouse`,
`A_CoordModePixel`, `A_CoordModeToolTip`, `A_Cursor`, `A_DD`, `A_DDD`,
`A_DDDD`, `A_DefaultMouseSpeed`, `A_Desktop`, `A_DesktopCommon`,
`A_DetectHiddenText`, `A_DetectHiddenWindows`, `A_EndChar`, `A_EventInfo`,
`A_FileEncoding`, `A_HotkeyInterval`, `A_HotkeyModifierTimeout`, `A_Hour`,
`A_IconFile`, `A_IconHidden`, `A_IconNumber`, `A_IconTip`, `A_Index`,
`A_InitialWorkingDir`, `A_Is64bitOS`, `A_IsAdmin`, `A_IsCompiled`,
`A_IsCritical`, `A_IsPaused`, `A_IsSuspended`, `A_KeyDelay`,
`A_KeyDelayPlay`, `A_KeyDuration`, `A_KeyDurationPlay`, `A_Language`,
`A_LastError`, `A_LineFile`, `A_LineNumber`, `A_ListLines`, `A_LoopField`,
`A_LoopFileAttrib`, `A_LoopFileDir`, `A_LoopFileExt`, `A_LoopFileFullPath`,
`A_LoopFileName`, `A_LoopFilePath`, `A_LoopFileShortName`,
`A_LoopFileShortPath`, `A_LoopFileSize`, `A_LoopFileSizeKB`,
`A_LoopFileSizeMB`, `A_LoopFileTimeAccessed`, `A_LoopFileTimeCreated`,
`A_LoopFileTimeModified`, `A_LoopReadLine`, `A_LoopRegKey`, `A_LoopRegName`,
`A_LoopRegTimeModified`, `A_LoopRegType`, `A_MaxHotkeysPerInterval`,
`A_MDay`, `A_MenuMaskKey`, `A_Min`, `A_MM`, `A_MMM`, `A_MMMM`, `A_Mon`,
`A_MouseDelay`, `A_MouseDelayPlay`, `A_MSec`, `A_MyDocuments`, `A_Now`,
`A_NowUTC`, `A_OSVersion`, `A_PriorHotkey`, `A_PriorKey`, `A_ProgramFiles`,
`A_Programs`, `A_ProgramsCommon`, `A_PtrSize`, `A_RegView`, `A_ScreenDPI`,
`A_ScreenHeight`, `A_ScreenWidth`, `A_ScriptDir`, `A_ScriptFullPath`,
`A_ScriptHwnd`, `A_ScriptName`, `A_Sec`, `A_SendLevel`, `A_SendMode`,
`A_Space`, `A_StartMenu`, `A_StartMenuCommon`, `A_Startup`,
`A_StartupCommon`, `A_StoreCapsLockMode`, `A_Tab`, `A_Temp`, `A_ThisFunc`,
`A_ThisHotkey`, `A_TickCount`, `A_TimeIdle`, `A_TimeIdleKeyboard`,
`A_TimeIdleMouse`, `A_TimeIdlePhysical`, `A_TimeSincePriorHotkey`,
`A_TimeSinceThisHotkey`, `A_TitleMatchMode`, `A_TitleMatchModeSpeed`,
`A_TrayMenu`, `A_UserName`, `A_WDay`, `A_WinDelay`, `A_WinDir`,
`A_WorkingDir`, `A_YDay`, `A_Year`, `A_YWeek`, `A_YYYY`

## Implemented methods (146)

`Array.Clone`, `Array.Delete`, `Array.Get`, `Array.Has`, `Array.InsertAt`,
`Array.Pop`, `Array.Push`, `Array.RemoveAt`, `Map.Clear`, `Map.Clone`,
`Map.Delete`, `Map.Get`, `Map.Has`, `Map.Set`, `Object.Clone`,
`Object.DefineProp`, `Object.DeleteProp`, `Object.GetMethod`,
`Object.GetOwnPropDesc`, `Object.HasBase`, `Object.HasMethod`,
`Object.HasOwnProp`, `Object.HasProp`, `Object.OwnProps`, `Func.Bind`,
`Func.Call`, `Func.IsByRef`, `Func.IsOptional`, `Gui.Add`, `Gui.AddActiveX`,
`Gui.AddButton`, `Gui.AddCheckBox`, `Gui.AddComboBox`, `Gui.AddCustom`,
`Gui.AddDateTime`, `Gui.AddDropDownList`, `Gui.AddEdit`, `Gui.AddGroupBox`,
`Gui.AddHotkey`, `Gui.AddLink`, `Gui.AddListBox`, `Gui.AddListView`,
`Gui.AddMonthCal`, `Gui.AddPicture`, `Gui.AddProgress`, `Gui.AddRadio`,
`Gui.AddSlider`, `Gui.AddStatusBar`, `Gui.AddTab`, `Gui.AddTab2`,
`Gui.AddTab3`, `Gui.AddText`, `Gui.AddTreeView`, `Gui.AddUpDown`,
`Gui.Destroy`, `Gui.Flash`, `Gui.GetClientPos`, `Gui.GetPos`, `Gui.Hide`,
`Gui.Maximize`, `Gui.Minimize`, `Gui.Move`, `Gui.OnEvent`, `Gui.Opt`,
`Gui.Restore`, `Gui.SetFont`, `Gui.Show`, `Gui.Submit`, `GuiCtrl.Add`,
`GuiCtrl.Choose`, `GuiCtrl.Delete`, `GuiCtrl.DeleteCol`, `GuiCtrl.Focus`,
`GuiCtrl.Get`, `GuiCtrl.GetChild`, `GuiCtrl.GetCount`, `GuiCtrl.GetNext`,
`GuiCtrl.GetParent`, `GuiCtrl.GetPos`, `GuiCtrl.GetPrev`,
`GuiCtrl.GetSelection`, `GuiCtrl.GetText`, `GuiCtrl.Insert`,
`GuiCtrl.InsertCol`, `GuiCtrl.Modify`, `GuiCtrl.ModifyCol`, `GuiCtrl.Move`,
`GuiCtrl.OnCommand`, `GuiCtrl.OnEvent`, `GuiCtrl.OnNotify`, `GuiCtrl.Opt`,
`GuiCtrl.Redraw`, `GuiCtrl.SetFont`, `GuiCtrl.SetFormat`, `GuiCtrl.SetIcon`,
`GuiCtrl.SetImageList`, `GuiCtrl.SetParts`, `GuiCtrl.SetText`,
`GuiCtrl.UseTab`, `File.Close`, `File.RawRead`, `File.RawWrite`, `File.Read`,
`File.ReadChar`, `File.ReadDouble`, `File.ReadFloat`, `File.ReadInt`,
`File.ReadInt64`, `File.ReadLine`, `File.ReadShort`, `File.ReadUChar`,
`File.ReadUInt`, `File.ReadUShort`, `File.Seek`, `File.Write`,
`File.WriteChar`, `File.WriteDouble`, `File.WriteFloat`, `File.WriteInt`,
`File.WriteInt64`, `File.WriteLine`, `File.WriteShort`, `File.WriteUChar`,
`File.WriteUInt`, `File.WriteUShort`, `Menu.Add`, `Menu.AddStandard`,
`Menu.Check`, `Menu.Delete`, `Menu.Disable`, `Menu.Enable`, `Menu.Insert`,
`Menu.Rename`, `Menu.SetColor`, `Menu.SetIcon`, `Menu.Show`,
`Menu.ToggleCheck`, `Menu.ToggleEnable`, `Menu.Uncheck`,
`RegExMatchInfo.Len`, `RegExMatchInfo.Name`, `RegExMatchInfo.Pos`,
`InputHook.KeyOpt`, `InputHook.Start`, `InputHook.Stop`, `InputHook.Wait`

## Implemented directives (19)

`#ClipboardTimeout`, `#DllLoad`, `#ErrorStdOut`, `#HotIf`, `#HotIfTimeout`,
`#Hotstring`, `#Include`, `#IncludeAgain`, `#InputLevel`, `#MaxThreads`,
`#MaxThreadsBuffer`, `#MaxThreadsPerHotkey`, `#NoTrayIcon`, `#Requires`,
`#SingleInstance`, `#SuspendExempt`, `#UseHook`, `#Warn`, `#WinActivateForce`

## Implemented syntax (72)

- If / Else If / Else
- While
- Loop N
- Loop ... Until
- Loop Parse
- Loop Parse CSV
- Loop Files
- Loop Read
- Loop Reg
- For k, v in
- For over Map
- Break / Continue
- Break N / Continue N
- Break with label
- Continue with label
- Switch / Case
- Try / Catch / Finally
- Try / Else
- Catch of a custom class
- Goto and labels
- Optional parameters
- Optional parameter without value (x?)
- Variadic parameters (p*)
- Array expanded in another ([a, b*])
- Several fields per line in a class
- Method as a value (this.M.Bind(this))
- Call with expanded Array (F(a*))
- By-reference parameters (&x)
- Nested functions
- Arrow functions
- Named arrow functions (F(x) => x)
- Closures by reference
- Function as a value (f := StrLen)
- static variables
- Global in a function
- Local in a function
- Exponentiation **
- Bit operators & | ^ << >>
- Logical shift >>>
- Bitwise NOT ~
- Integer division //
- Compound assignment //=
- RegEx match ~=
- Operator ?? (value if unset)
- Operator is
- Ternary ? :
- Comparison == and !==
- Implicit concatenation
- Increment ++ and --
- Assignment in an expression
- Comma operator
- Dynamic variable %name%
- Function by name %name%()
- Scientific notation
- Single quotes
- Escapes `n `t
- Continuation section ( )
- Classes and __New
- Inheritance extends / super
- Arrow methods in classes (F() => x)
- get / set properties
- static properties
- static methods
- Meta-functions __Get / __Set / __Call
- __Enum (iterable object)
- Parameterized properties (P[n])
- Concatenate a dynamic variable ("a" %n%)
- Nested classes
- __Item (indexable object)
- Dynamic method obj.%name%()
- Literals {} and []
- Negative index in Array

## ARK-specific functions (94)

`assert`, `asserteq`, `bitand`, `bitcount`, `bitnot`, `bitor`, `bitxor`,
`clipget`, `clipset`, `closesplash`, `comvalueref`, `dbbegin`,
`dbbusytimeout`, `dbchanges`, `dbclose`, `dbcommit`, `dbexec`,
`dbexecscript`, `dblastinsertrowid`, `dbnull`, `dbopen`, `dbquery`,
`dbquerymap`, `dbqueryobjects`, `dbqueryrow`, `dbrollback`, `dirlist`,
`fileselectfile`, `fileselectfolder`, `filewrite`, `gettitlematchmode`,
`guiadd`, `guiapplyskin`, `guicreate`, `guidestroy`, `guifocus`,
`guigetfocusedctrl`, `guigettext`, `guigetvalue`, `guiloadskin`,
`guimenubar`, `guisetchecked`, `guisetenternext`, `guisetfocus`,
`guisetitems`, `guisetmenubar`, `guisetradius`, `guisetskin`, `guisetstyle`,
`guisettext`, `guisettitle`, `guisetvalue`, `guishow`, `guiwait`,
`htmlprint`, `htmltopdf`, `lv_add`, `lv_clearcolor`, `lv_clearcolors`,
`lv_colorbyvalue`, `lv_colorif`, `lv_delete`, `lv_deletecol`,
`lv_getcellcolor`, `lv_getcount`, `lv_getnext`, `lv_gettarget`, `lv_gettext`,
`lv_insert`, `lv_insertcol`, `lv_modify`, `lv_modifycol`, `lv_setcellcolor`,
`lv_setcolumncolor`, `lv_setcontrol`, `lv_setrowcolor`, `lv_settarget`,
`null`, `pow`, `removetooltip`, `soundnote`, `splashscreen`, `sqlitedb`,
`strcharat`, `strcontains`, `strleft`, `strmid`, `strright`,
`traydeleteicon`, `trayremoveicon`, `traysettip`, `traysettooltip`,
`wingettextfast`, `xlsxwrite`

## ARK-specific variables (6)

`a_arkversion`, `a_arkbuild`, `a_arkpath`, `a_suspendexempt`,
`a_localappdata`, `a_iselevated`

## ARK-specific methods (47)

`Array.hasbase`, `Array.sort`, `Gui.hasprop`, `Gui.loadskin`, `Gui.panel`,
`Gui.setmenubar`, `Gui.setminsize`, `Gui.settitle`, `Gui.wait`,
`GuiCtrl.asegurarvisible`, `GuiCtrl.clear`, `GuiCtrl.clearcolor`,
`GuiCtrl.clearcolors`, `GuiCtrl.clickedcol`, `GuiCtrl.collapse`,
`GuiCtrl.colorbyvalue`, `GuiCtrl.colorif`, `GuiCtrl.ensurevisible`,
`GuiCtrl.expand`, `GuiCtrl.getcellcolor`, `GuiCtrl.getsel`,
`GuiCtrl.getselected`, `GuiCtrl.getvalue`, `GuiCtrl.scrollto`,
`GuiCtrl.selectall`, `GuiCtrl.selectedtext`, `GuiCtrl.setanchor`,
`GuiCtrl.setbackground`, `GuiCtrl.setbadge`, `GuiCtrl.setcellcolor`,
`GuiCtrl.setchecked`, `GuiCtrl.setcolumncolor`, `GuiCtrl.setcolumns`,
`GuiCtrl.setheaders`, `GuiCtrl.setimage`, `GuiCtrl.setitems`,
`GuiCtrl.setrowcolor`, `GuiCtrl.setrows`, `GuiCtrl.setsel`,
`GuiCtrl.setselected`, `GuiCtrl.settime`, `GuiCtrl.setvalue`, `Map.count`,
`Map.hasbase`, `Menu.deleteall`, `Menu.setdefault`, `Object.ownpropcount`
