//! Reference lists of AutoHotkey v2.0 functions, variables, methods,
//! directives and syntax, for
//! `ark --compat` (docs/AHK_V2_COMPATIBILITY.md). Written from the v2.0 docs
//! index; classes that are called like functions (`Gui()`, `Map()`) included.
//! shortcut: hand-written list, refresh it when AHK v2.1 is the target.

pub const FUNCTIONS: &[&str] = &[
    "Abs", "ACos", "Array", "ASin", "ATan", "BlockInput", "Buffer", "CallbackCreate",
    "CallbackFree", "CaretGetPos", "Ceil", "Chr", "Click", "ClipboardAll", "ClipWait",
    "ComCall", "ComObjActive", "ComObjArray", "ComObjConnect", "ComObject", "ComObjFlags",
    "ComObjFromPtr", "ComObjGet", "ComObjQuery", "ComObjType", "ComObjValue", "ComValue",
    "ControlAddItem", "ControlChooseIndex", "ControlChooseString", "ControlClick",
    "ControlDeleteItem", "ControlFindItem", "ControlFocus", "ControlGetChecked",
    "ControlGetChoice", "ControlGetClassNN", "ControlGetEnabled", "ControlGetExStyle",
    "ControlGetFocus", "ControlGetHwnd", "ControlGetIndex", "ControlGetItems",
    "ControlGetPos", "ControlGetStyle", "ControlGetText", "ControlGetVisible", "ControlHide",
    "ControlHideDropDown", "ControlMove", "ControlSend", "ControlSendText",
    "ControlSetChecked", "ControlSetEnabled", "ControlSetExStyle", "ControlSetStyle",
    "ControlSetText", "ControlShow", "ControlShowDropDown", "CoordMode", "Cos", "Critical",
    "DateAdd", "DateDiff", "DetectHiddenText", "DetectHiddenWindows", "DirCopy", "DirCreate",
    "DirDelete", "DirExist", "DirMove", "DirSelect", "DllCall", "Download", "DriveEject",
    "DriveGetCapacity", "DriveGetFileSystem", "DriveGetLabel", "DriveGetList",
    "DriveGetSerial", "DriveGetSpaceFree", "DriveGetStatus", "DriveGetStatusCD",
    "DriveGetType", "DriveLock", "DriveRetract", "DriveSetLabel", "DriveUnlock", "Edit",
    "EditGetCurrentCol", "EditGetCurrentLine", "EditGetLine", "EditGetLineCount",
    "EditGetSelectedText", "EditPaste", "EnvGet", "EnvSet", "Error", "Exit", "ExitApp", "Exp",
    "FileAppend", "FileCopy", "FileCreateShortcut", "FileDelete", "FileEncoding", "FileExist",
    "FileGetAttrib", "FileGetShortcut", "FileGetSize", "FileGetTime", "FileGetVersion",
    "FileInstall", "FileMove", "FileOpen", "FileRead", "FileRecycle", "FileRecycleEmpty",
    "FileSelect", "FileSetAttrib", "FileSetTime", "Float", "Floor", "Format", "FormatTime",
    "GetKeyName", "GetKeySC", "GetKeyState", "GetKeyVK", "GetMethod", "GroupActivate",
    "GroupAdd", "GroupClose", "GroupDeactivate", "Gui", "GuiCtrlFromHwnd", "GuiFromHwnd",
    "HasBase", "HasMethod", "HasProp", "HotIf", "HotIfWinActive", "HotIfWinExist",
    "HotIfWinNotActive", "HotIfWinNotExist", "Hotkey", "Hotstring", "IL_Add", "IL_Create",
    "IL_Destroy", "ImageSearch", "IndexError", "IniDelete", "IniRead", "IniWrite", "InputBox",
    "InputHook", "InstallKeybdHook", "InstallMouseHook", "InStr", "Integer", "IsAlnum",
    "IsAlpha", "IsDigit", "IsFloat", "IsInteger", "IsLabel", "IsLower", "IsNumber",
    "IsObject", "IsSet", "IsSetRef", "IsSpace", "IsTime", "IsUpper", "IsXDigit", "KeyHistory",
    "KeyWait", "ListHotkeys", "ListLines", "ListVars", "ListViewGetContent", "Ln",
    "LoadPicture", "Log", "LTrim", "Map", "Max", "MemberError", "MemoryError", "Menu",
    "MenuBar", "MenuFromHandle", "MenuSelect", "MethodError", "Min", "Mod", "MonitorGet",
    "MonitorGetCount", "MonitorGetName", "MonitorGetPrimary", "MonitorGetWorkArea",
    "MouseClick", "MouseClickDrag", "MouseGetPos", "MouseMove", "MsgBox", "Number", "NumGet",
    "NumPut", "ObjAddRef", "ObjBindMethod", "Object", "ObjFromPtr", "ObjFromPtrAddRef",
    "ObjGetBase", "ObjGetCapacity", "ObjHasOwnProp", "ObjOwnPropCount", "ObjOwnProps",
    "ObjPtr", "ObjPtrAddRef", "ObjRelease", "ObjSetBase", "ObjSetCapacity",
    "OnClipboardChange", "OnError", "OnExit", "OnMessage", "Ord", "OSError", "OutputDebug",
    "Pause", "Persistent", "PixelGetColor", "PixelSearch", "PostMessage", "ProcessClose",
    "ProcessExist", "ProcessGetName", "ProcessGetParent", "ProcessGetPath",
    "ProcessSetPriority", "ProcessWait", "ProcessWaitClose", "PropertyError", "Random",
    "RegCreateKey", "RegDelete", "RegDeleteKey", "RegExMatch", "RegExReplace", "RegRead",
    "RegWrite", "Reload", "Round", "RTrim", "Run", "RunAs", "RunWait", "Send", "SendEvent",
    "SendInput", "SendLevel", "SendMessage", "SendMode", "SendPlay", "SendText",
    "SetCapsLockState", "SetControlDelay", "SetDefaultMouseSpeed", "SetKeyDelay",
    "SetMouseDelay", "SetNumLockState", "SetRegView", "SetScrollLockState",
    "SetStoreCapsLockMode", "SetTimer", "SetTitleMatchMode", "SetWinDelay", "SetWorkingDir",
    "Shutdown", "Sin", "Sleep", "Sort", "SoundBeep", "SoundGetInterface", "SoundGetMute",
    "SoundGetName", "SoundGetVolume", "SoundPlay", "SoundSetMute", "SoundSetVolume",
    "SplitPath", "Sqrt", "StatusBarGetText", "StatusBarWait", "StrCompare", "StrGet",
    "String", "StrLen", "StrLower", "StrPtr", "StrPut", "StrReplace", "StrSplit", "StrTitle",
    "StrUpper", "SubStr", "Suspend", "SysGet", "SysGetIPAddresses", "Tan", "TargetError",
    "Thread", "TimeoutError", "ToolTip", "TraySetIcon", "TrayTip", "Trim", "Type",
    "TypeError", "UnsetError", "UnsetItemError", "ValueError", "VarSetStrCapacity",
    "VerCompare", "WinActivate", "WinActivateBottom", "WinActive", "WinClose", "WinExist",
    "WinGetClass", "WinGetClientPos", "WinGetControls", "WinGetControlsHwnd", "WinGetCount",
    "WinGetExStyle", "WinGetID", "WinGetIDLast", "WinGetList", "WinGetMinMax", "WinGetPID",
    "WinGetPos", "WinGetProcessName", "WinGetProcessPath", "WinGetStyle", "WinGetText",
    "WinGetTitle", "WinGetTransColor", "WinGetTransparent", "WinHide", "WinKill",
    "WinMaximize", "WinMinimize", "WinMinimizeAll", "WinMinimizeAllUndo", "WinMove",
    "WinMoveBottom", "WinMoveTop", "WinRedraw", "WinRestore", "WinSetAlwaysOnTop",
    "WinSetEnabled", "WinSetExStyle", "WinSetRegion", "WinSetStyle", "WinSetTitle",
    "WinSetTransColor", "WinSetTransparent", "WinShow", "WinWait", "WinWaitActive",
    "WinWaitClose", "WinWaitNotActive", "ZeroDivisionError",
];

pub const VARIABLES: &[&str] = &[
    "A_AhkPath", "A_AhkVersion", "A_AllowMainWindow", "A_AppData", "A_AppDataCommon",
    "A_Args", "A_Clipboard", "A_ComputerName", "A_ComSpec",
    "A_ControlDelay", "A_CoordModeCaret", "A_CoordModeMenu", "A_CoordModeMouse",
    "A_CoordModePixel", "A_CoordModeToolTip", "A_Cursor", "A_DD", "A_DDD", "A_DDDD",
    "A_DefaultMouseSpeed", "A_Desktop", "A_DesktopCommon", "A_DetectHiddenText",
    "A_DetectHiddenWindows", "A_EndChar", "A_EventInfo", "A_FileEncoding", "A_HotkeyInterval",
    "A_HotkeyModifierTimeout", "A_Hour", "A_IconFile", "A_IconHidden", "A_IconNumber",
    "A_IconTip", "A_Index", "A_InitialWorkingDir", "A_Is64bitOS", "A_IsAdmin", "A_IsCompiled",
    "A_IsCritical", "A_IsPaused", "A_IsSuspended", "A_KeyDelay", "A_KeyDelayPlay",
    "A_KeyDuration", "A_KeyDurationPlay", "A_Language", "A_LastError", "A_LineFile",
    "A_LineNumber", "A_ListLines", "A_LoopField", "A_LoopFileAttrib", "A_LoopFileDir",
    "A_LoopFileExt", "A_LoopFileFullPath", "A_LoopFileName", "A_LoopFilePath",
    "A_LoopFileShortName", "A_LoopFileShortPath", "A_LoopFileSize", "A_LoopFileSizeKB",
    "A_LoopFileSizeMB", "A_LoopFileTimeAccessed", "A_LoopFileTimeCreated",
    "A_LoopFileTimeModified", "A_LoopReadLine", "A_LoopRegKey", "A_LoopRegName",
    "A_LoopRegTimeModified", "A_LoopRegType", "A_MaxHotkeysPerInterval", "A_MDay",
    "A_MenuMaskKey", "A_Min", "A_MM", "A_MMM", "A_MMMM", "A_Mon", "A_MouseDelay",
    "A_MouseDelayPlay", "A_MSec", "A_MyDocuments", "A_Now", "A_NowUTC", "A_OSVersion",
    "A_PriorHotkey", "A_PriorKey", "A_ProgramFiles", "A_Programs", "A_ProgramsCommon",
    "A_PtrSize", "A_RegView", "A_ScreenDPI", "A_ScreenHeight", "A_ScreenWidth", "A_ScriptDir",
    "A_ScriptFullPath", "A_ScriptHwnd", "A_ScriptName", "A_Sec", "A_SendLevel", "A_SendMode",
    "A_Space", "A_StartMenu", "A_StartMenuCommon", "A_Startup", "A_StartupCommon",
    "A_StoreCapsLockMode", "A_Tab", "A_Temp", "A_ThisFunc", "A_ThisHotkey", "A_TickCount",
    "A_TimeIdle", "A_TimeIdleKeyboard", "A_TimeIdleMouse", "A_TimeIdlePhysical",
    "A_TimeSincePriorHotkey", "A_TimeSinceThisHotkey", "A_TitleMatchMode",
    "A_TitleMatchModeSpeed", "A_TrayMenu", "A_UserName", "A_WDay", "A_WinDelay", "A_WinDir",
    "A_WorkingDir", "A_YDay", "A_Year", "A_YWeek", "A_YYYY",
];

/// The variables of the list above that a script may assign.
const WRITABLE: &[&str] = &[
    "a_allowmainwindow", "a_clipboard", "a_controldelay", "a_coordmodecaret", "a_coordmodemenu", "a_coordmodemouse",
    "a_coordmodepixel", "a_coordmodetooltip", "a_defaultmousespeed", "a_detecthiddentext", "a_detecthiddenwindows",
    "a_eventinfo", "a_fileencoding", "a_hotkeyinterval", "a_hotkeymodifiertimeout", "a_iconhidden", "a_icontip", "a_index",
    "a_keydelay", "a_keydelayplay", "a_keyduration", "a_keydurationplay", "a_lasterror", "a_listlines",
    "a_maxhotkeysperinterval", "a_menumaskkey", "a_mousedelay", "a_mousedelayplay", "a_regview", "a_scriptname",
    "a_sendlevel", "a_sendmode", "a_storecapslockmode", "a_titlematchmode", "a_titlematchmodespeed", "a_windelay",
    "a_workingdir",
];

const CLASSES: &[&str] = &[
    "Any", "Array", "BoundFunc", "Buffer", "Class", "ClipboardAll", "Closure", "ComObjArray", "ComObject", "ComValue",
    "ComValueRef", "Enumerator", "Error", "File", "Float", "Func", "Gui", "IndexError", "InputHook", "Integer", "Map",
    "MemberError", "MemoryError", "Menu", "MenuBar", "MethodError", "Number", "Object", "OSError", "Primitive",
    "PropertyError", "RegExMatchInfo", "String", "TargetError", "TimeoutError", "TypeError", "UnsetError",
    "UnsetItemError", "ValueError", "VarRef", "ZeroDivisionError",
];

/// What a name of AHK v2 is, for the errors it gives when loading a script.
pub fn known(name: &str) -> Option<ark_script::Known> {
    use ark_script::Known;
    let is = |list: &[&str]| list.iter().any(|n| n.eq_ignore_ascii_case(name));
    if name.starts_with("a_") {
        return (name != "a_args" && is(VARIABLES)).then(|| Known::Var(is(WRITABLE)));
    }
    if is(CLASSES) {
        return Some(Known::Class);
    }
    ark_runtime::ahk_parameters(name).map(|(least, most)| Known::Func(least, most))
}

/// Built-in methods of AHK v2.0 classes, and the ARK class that implements
/// them (`None` when ARK has no such object). Properties are not listed.
/// `GuiCtrl` joins the methods of every control type; `Object` holds those of
/// `Any`/`Object`, which every object has.
pub const METHODS: &[(&str, Option<&str>, &[&str])] = &[
    ("Array", Some("Array"), &["Clone", "Delete", "Get", "Has", "InsertAt", "Pop", "Push", "RemoveAt"]),
    ("Map", Some("Map"), &["Clear", "Clone", "Delete", "Get", "Has", "Set"]),
    (
        "Object",
        Some("Object"),
        &[
            "Clone", "DefineProp", "DeleteProp", "GetMethod", "GetOwnPropDesc", "HasBase",
            "HasMethod", "HasOwnProp", "HasProp", "OwnProps",
        ],
    ),
    ("Func", Some("Func"), &["Bind", "Call", "IsByRef", "IsOptional"]),
    (
        "Gui",
        Some("Gui"),
        &[
            "Add", "AddActiveX", "AddButton", "AddCheckBox", "AddComboBox", "AddCustom",
            "AddDateTime", "AddDropDownList", "AddEdit", "AddGroupBox", "AddHotkey", "AddLink",
            "AddListBox", "AddListView", "AddMonthCal", "AddPicture", "AddProgress", "AddRadio",
            "AddSlider", "AddStatusBar", "AddTab", "AddTab2", "AddTab3", "AddText", "AddTreeView",
            "AddUpDown", "Destroy", "Flash", "GetClientPos", "GetPos", "Hide", "Maximize",
            "Minimize", "Move", "OnEvent", "Opt", "Restore", "SetFont", "Show", "Submit",
        ],
    ),
    (
        "GuiCtrl",
        Some("GuiCtrl"),
        &[
            "Add", "Choose", "Delete", "DeleteCol", "Focus", "Get", "GetChild", "GetCount",
            "GetNext", "GetParent", "GetPos", "GetPrev", "GetSelection", "GetText", "Insert",
            "InsertCol", "Modify", "ModifyCol", "Move", "OnCommand", "OnEvent", "OnNotify", "Opt",
            "Redraw", "SetFont", "SetFormat", "SetIcon", "SetImageList", "SetParts", "SetText",
            "UseTab",
        ],
    ),
    (
        "File",
        Some("File"),
        &[
            "Close", "RawRead", "RawWrite", "Read", "ReadChar", "ReadDouble", "ReadFloat",
            "ReadInt", "ReadInt64", "ReadLine", "ReadShort", "ReadUChar", "ReadUInt",
            "ReadUShort", "Seek", "Write", "WriteChar", "WriteDouble", "WriteFloat", "WriteInt",
            "WriteInt64", "WriteLine", "WriteShort", "WriteUChar", "WriteUInt", "WriteUShort",
        ],
    ),
    (
        "Menu",
        Some("Menu"),
        &[
            "Add", "AddStandard", "Check", "Delete", "Disable", "Enable", "Insert", "Rename",
            "SetColor", "SetIcon", "Show", "ToggleCheck", "ToggleEnable", "Uncheck",
        ],
    ),
    ("RegExMatchInfo", Some("RegExMatchInfo"), &["Len", "Name", "Pos"]),
    ("InputHook", Some("InputHook"), &["KeyOpt", "Start", "Stop", "Wait"]),
];

/// AHK v2.0 directives.
pub const DIRECTIVES: &[&str] = &[
    "#ClipboardTimeout", "#DllLoad", "#ErrorStdOut", "#HotIf", "#HotIfTimeout", "#Hotstring",
    "#Include", "#IncludeAgain", "#InputLevel", "#MaxThreads", "#MaxThreadsBuffer",
    "#MaxThreadsPerHotkey", "#NoTrayIcon", "#Requires", "#SingleInstance", "#SuspendExempt",
    "#UseHook", "#Warn", "#WinActivateForce",
];

/// AHK v2 syntax, each with a script that checks itself with `AssertEq`. It
/// counts as supported only if ARK parses it, runs it without error and gets
/// the result AHK v2 gives. Every loop is bounded, so a missing `Until` or
/// `break` cannot hang `ark --compat`.
pub const SYNTAX: &[(&str, &str)] = &[
    // Control flow
    ("If / Else If / Else", "r := 0\nif (1 > 2)\n    r := 1\nelse if (2 > 1)\n    r := 2\nelse\n    r := 3\nAssertEq(r, 2)"),
    ("While", "n := 0\nwhile n < 3\n    n += 1\nAssertEq(n, 3)"),
    ("Loop N", "n := 0\nLoop 4\n    n += A_Index\nAssertEq(n, 10)"),
    ("Loop ... Until", "n := 0\nLoop 10 {\n    n += 1\n} Until n = 3\nAssertEq(n, 3)"),
    ("Loop Parse", "s := \"\"\nLoop Parse \"a,b\", \",\"\n    s .= A_LoopField\nAssertEq(s, \"ab\")"),
    ("Loop Parse CSV", "s := \"\"\nLoop Parse 'x,\"y,z\"', \"CSV\"\n    s .= \"[\" A_LoopField \"]\"\nAssertEq(s, \"[x][y,z]\")"),
    ("Loop Files", "n := 0\nLoop Files A_WinDir \"\\*.exe\"\n    n += 1\nAssert(n > 0)"),
    ("Loop Read", "n := 0\nLoop Read A_WinDir \"\\win.ini\"\n    n += 1\nAssert(n > 0)"),
    ("Loop Reg", "n := 0\nLoop Reg \"HKLM\\SOFTWARE\\Microsoft\", \"K\"\n    n += 1\nAssert(n > 0)"),
    ("For k, v in", "s := 0\nfor k, v in [10, 20]\n    s += k * v\nAssertEq(s, 50)"),
    ("For over Map", "s := \"\"\nfor k, v in Map(\"a\", 1, \"b\", 2)\n    s .= k v\nAssertEq(s, \"a1b2\")"),
    ("Break / Continue", "n := 0\nLoop 10 {\n    if (A_Index = 2)\n        continue\n    if (A_Index = 4)\n        break\n    n += 1\n}\nAssertEq(n, 2)"),
    ("Break N / Continue N", "n := 0\nLoop 3 {\n    Loop 3 {\n        n += 1\n        continue 2\n    }\n}\nLoop 3 {\n    Loop 3 {\n        n += 10\n        break 2\n    }\n}\nAssertEq(n, 13)"),
    ("Break with label", "n := 0\nexterior:\nLoop 3 {\n    n += 1\n    Loop 3\n        break exterior\n}\nAssertEq(n, 1)"),
    ("Continue with label", "n := 0\nexterior:\nLoop 3 {\n    Loop 3 {\n        n += 1\n        continue exterior\n    }\n}\nAssertEq(n, 3)"),
    ("Switch / Case", "r := \"\"\nswitch \"b\" {\n    case \"a\", \"b\": r := \"ab\"\n    default: r := \"otro\"\n}\nAssertEq(r, \"ab\")"),
    ("Try / Catch / Finally", "r := \"\"\ntry {\n    throw Error(\"x\")\n} catch Error as e {\n    r := e.Message\n} finally {\n    r .= \"!\"\n}\nAssertEq(r, \"x!\")"),
    ("Try / Else", "r := 0\ntry {\n    x := 1\n} catch {\n    r := 2\n} else {\n    r := 1\n}\nAssertEq(r, 1)"),
    ("Catch of a custom class", "class MiError extends Error {\n}\nr := \"\"\ntry\n    throw MiError(\"m\")\ncatch MiError as e\n    r := \"propio\"\nAssertEq(r, \"propio\")"),
    ("Goto and labels", "r := 1\nGoto Fin\nr := 2\nFin:\nAssertEq(r, 1)"),
    // Functions
    ("Optional parameters", "F(a, b := 2) {\n    return a + b\n}\nAssertEq(F(1), 3)"),
    ("Optional parameter without value (x?)", "F(x?) {\n    return IsSet(x)\n}\nAssertEq(F(), 0)"),
    ("Variadic parameters (p*)", "F(p*) {\n    return p.Length\n}\nAssertEq(F(1, 2, 3), 3)"),
    ("Array expanded in another ([a, b*])", "l := [2, 3]\nm := [1, l*]\nAssertEq(m.Length, 3)"),
    ("Several fields per line in a class", "class A {\n    static a := 1, b := this.a + 1\n}\nAssertEq(A.b, 2)"),
    ("Method as a value (this.M.Bind(this))", "class A {\n    static M(n) => n + 1\n    static F() => this.M.Bind(this)\n}\nf := A.F()\nAssertEq(f(2), 3)"),
    ("Call with expanded Array (F(a*))", "F(a, b) {\n    return a + b\n}\nl := [1, 2]\nAssertEq(F(l*), 3)"),
    ("By-reference parameters (&x)", "Inc(&x) {\n    x += 1\n}\nn := 1\nInc(&n)\nAssertEq(n, 2)"),
    ("Nested functions", "Ext() {\n    Int() {\n        return 5\n    }\n    return Int()\n}\nAssertEq(Ext(), 5)"),
    ("Arrow functions", "f := (x, y) => x * y\nAssertEq(f(3, 4), 12)"),
    ("Named arrow functions (F(x) => x)", "F(x, y := Max(1, 2)) => x * y\nAssertEq(F(3), 6)"),
    ("Closures by reference", "F() {\n    n := 1\n    g := () => n\n    n := 2\n    return g()\n}\nAssertEq(F(), 2)"),
    ("Function as a value (f := StrLen)", "f := StrLen\nAssertEq(f(\"abc\"), 3)"),
    ("static variables", "F() {\n    static n := 0\n    n += 1\n    return n\n}\nF()\nAssertEq(F(), 2)"),
    ("Global in a function", "g := 1\nF() {\n    global g\n    g := 5\n}\nF()\nAssertEq(g, 5)"),
    ("Local in a function", "x := 1\nF() {\n    local x := 2, y := x + 1\n    return y\n}\nAssertEq(F(), 3)\nAssertEq(x, 1)"),
    // Operators
    ("Exponentiation **", "AssertEq(2 ** 10, 1024)"),
    ("Bit operators & | ^ << >>", "AssertEq((6 & 3) | (1 << 2) ^ 1, 7)\nAssertEq(16 >> 2, 4)"),
    ("Logical shift >>>", "AssertEq(-1 >>> 60, 15)"),
    ("Bitwise NOT ~", "AssertEq(~0, -1)"),
    ("Integer division //", "AssertEq(9 // 2, 4)"),
    ("Compound assignment //=", "n := 7\nn //= 2\nAssertEq(n, 3)"),
    ("RegEx match ~=", "AssertEq(\"abc\" ~= \"c\", 3)"),
    ("Operator ?? (value if unset)", "AssertEq(nada_aqui ?? 5, 5)"),
    ("Operator is", "AssertEq([] is Array, true)"),
    ("Ternary ? :", "AssertEq(1 ? \"s\" : \"n\", \"s\")"),
    ("Comparison == and !==", "AssertEq(\"a\" = \"A\", true)\nAssertEq(\"a\" == \"A\", false)\nAssertEq(\"a\" !== \"A\", true)"),
    ("Implicit concatenation", "s := \"a\"\nAssertEq(s \"b\" (1 + 1), \"ab2\")"),
    ("Increment ++ and --", "n := 1\nm := n++\nAssertEq(m n, \"12\")\nAssertEq(--n, 1)"),
    ("Assignment in an expression", "if (p := InStr(\"abc\", \"b\"))\n    AssertEq(p, 2)"),
    ("Comma operator", "a := 1, b := 2\nAssertEq(a + b, 3)"),
    ("Dynamic variable %name%", "n := \"x\"\nx := 5\nAssertEq(%n%, 5)"),
    ("Function by name %name%()", "n := \"StrLen\"\nAssertEq(%n%(\"abc\"), 3)\nF() {\n    return 7\n}\nm := \"F\"\nAssertEq(%m%() + %(\"F\")%(), 14)"),
    ("Scientific notation", "AssertEq(1e3 \"\", \"1000.0\")"),
    // Strings
    ("Single quotes", "AssertEq('a\"b', \"a\" Chr(34) \"b\")"),
    ("Escapes `n `t", "AssertEq(StrLen(\"a`tb`n\"), 4)"),
    ("Continuation section ( )", "s := \"\n(\nuno\ndos\n)\"\nAssertEq(s, \"uno`ndos\")"),
    // Objects
    ("Classes and __New", "class C {\n    __New(v) {\n        this.v := v\n    }\n}\nAssertEq(C(4).v, 4)"),
    ("Inheritance extends / super", "class A {\n    F() {\n        return 1\n    }\n}\nclass B extends A {\n    F() {\n        return super.F() + 1\n    }\n}\nAssertEq(B().F(), 2)"),
    ("Arrow methods in classes (F() => x)", "class C {\n    F() => 7\n}\nAssertEq(C().F(), 7)"),
    ("get / set properties", "class C {\n    P {\n        get => 5\n    }\n}\nAssertEq(C().P, 5)"),
    ("static properties", "class C {\n    static n := 3\n}\nAssertEq(C.n, 3)"),
    ("static methods", "class C {\n    static Doble(x) {\n        return x * 2\n    }\n}\nAssertEq(C.Doble(2), 4)"),
    ("Meta-functions __Get / __Set / __Call", "class C {\n    __Get(n, p) => n\n    __Call(n, p) => p.Length\n    __Set(n, p, v) {\n        this.DefineProp(n, {Value: v * 2})\n    }\n}\nc := C()\nc.x := 2\nAssertEq(c.x c.color c.F(1, 2), \"4color2\")"),
    ("__Enum (iterable object)", "class C {\n    l := [1, 2]\n    __Enum(n) => this.l.__Enum(n)\n}\ns := \"\"\nfor v in C()\n    s .= v\nAssertEq(s, \"12\")"),
    ("Parameterized properties (P[n])", "class C {\n    P[n] => n * 2\n}\nAssertEq(C().P[4], 8)"),
    ("Concatenate a dynamic variable (\"a\" %n%)", "x := 5\nn := \"x\"\nAssertEq(\"a\" %n%, \"a5\")"),
    ("Nested classes", "class A {\n    class B {\n        static v := 1\n    }\n}\nAssertEq(A.B.v, 1)"),
    ("__Item (indexable object)", "class C {\n    __Item[k] {\n        get => k * 2\n    }\n}\nAssertEq(C()[3], 6)"),
    ("Dynamic method obj.%name%()", "class C {\n    F() {\n        return 7\n    }\n}\nm := \"F\"\nAssertEq(C().%m%(), 7)"),
    ("Literals {} and []", "o := {a: 1}\nl := [1, 2]\nAssertEq(o.a + l[2], 3)"),
    ("Negative index in Array", "l := [1, 2, 3]\nAssertEq(l[-1], 3)"),
];

/// Known differences in behaviour with AHK v2, written by hand (they cannot be
/// detected by running a snippet). Each one is a candidate to fix.
pub const BEHAVIOUR: &[&str] = &[
    "In an `.arkui` window (which AHK does not have), a second event from the same control waits for its running handler to finish.",
    "`.arkui` is drawn with GDI+: its controls are not Win32 windows, so they have no HWND of their own. `ControlClick` on them fires their `Click` event. `Gui()` uses native Windows controls, like AHK.",
    "`GuiCtrl.GetPos` of a `.arkui` control returns the box ARK stores; it does not see what anchors move when resizing.",
    "Extensions: ARK accepts functions and methods that AHK does not have (`g.Wait()`, `DbOpen`, `HtmlPrint`, `UIA`...). A script can use those names for its own things: its own take precedence.",
    "`class {` without a name and some meaningless expressions (`x < not y`): AHK accepts them when loading; ARK rejects them.",
    "If `#HotIf` takes longer than the Windows limit (300 ms) on a key-release hotkey (`F1 up::`), that hotkey may be missed.",
    "A `Ctrl`, `Shift` or `Alt` that the script itself sends when firing a hotkey from its `Send` may not be seen with `GetKeyState` inside that hotkey.",
];
