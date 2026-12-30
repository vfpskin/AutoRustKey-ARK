#![windows_subsystem = "windows"]

//! `ark.exe` — load an .ahk/.ark script, register its hotkeys and run them.

use std::fs;
use std::path::Path;
use std::sync::mpsc;
use std::sync::{Arc, Mutex};

use ark_hotkey::alt_tab::AltTab;
use ark_hotkey::condition::{
    parse_condition, parse_win_target, Condition, WinTarget,
};
use ark_hotkey::hotstring::{HotstringDef, Options};
use ark_hotkey::keys::{key_from_name, parse_hotkey, Key};
use ark_hotkey::{start, Engine, Entry, Flags};
use ark_runtime::Interpreter;
use ark_script::{AssignTarget, Expr, Function, Item, parse, SingleInstanceMode, Stmt};

mod ahk_v2;

/// Termina el proceso soltando antes los objetos COM del script.
fn quit(code: i32) -> ! {
    ark_gui::tray::remove_on_exit();
    ark_win::com::release_all();
    std::process::exit(code)
}

/// Un pánico dentro de un aviso de Windows aborta el proceso, y el informe de
/// errores lo deja congelado: la ventana tapa la pantalla y el gancho del teclado
/// traba las teclas. Se anota el motivo y se sale en el acto.
fn exit_at_once_on_abort() {
    let default = std::panic::take_hook();
    let last = std::sync::Mutex::new(String::new());
    std::panic::set_hook(Box::new(move |info| {
        default(info);
        let mut last = last.lock().unwrap_or_else(|e| e.into_inner());
        if info.payload_as_str().is_some_and(|s| s.contains("cannot unwind")) {
            let _ = std::fs::write(std::env::temp_dir().join("ark_crash.txt"), &*last);
            unsafe { ark_win::TerminateProcess(ark_win::GetCurrentProcess(), 101) };
        }
        *last = format!("ark {}\r\n{info}\r\n", env!("CARGO_PKG_VERSION"));
    }));
}

fn main() {
    exit_at_once_on_abort();
    run();
    quit(0)
}

fn run() {
    let mut args = std::env::args().skip(1);
    let mut script_path = None;
    let mut check_only = false;
    let mut console_flag = false;
    let mut help = false;
    let mut version = false;
    let mut register = None;
    let mut strict = false;
    let mut strict_error = false;
    // Argumentos posicionales despues del script: se exponen como `A_Args`.
    // Los switches de ark.exe se siguen reconociendo en cualquier posicion.
    let mut script_args: Vec<String> = Vec::new();
    // Lote E: opciones del compilador integrado (`ark --compile`).
    let mut compile_src: Option<String> = None;
    let mut compile_icon: Option<String> = None;
    let mut compile_out: Option<String> = None;
    let mut compile_bin: Option<String> = None;
    // Lote E (x64 + Win32): arquitectura del .exe a producir.
    let mut compile_arch: Option<String> = None;
    // Etapa 3 (D4): `ark --test archivo.ark|carpeta`.
    let mut test_target: Option<String> = None;
    // Etapa 3 (A6): `ark --trace script.ark` -> `script.trace.log`.
    let mut trace = false;
    let mut compat = false;

    // Lote E: si ESTE ejecutable lleva un script embebido (fue producido por
    // `ark --compile`), hay que ejecutarlo en vez de buscar un archivo en disco.
    let compiled = ark_compile::Bundle::from_current_exe();

    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--check" => check_only = true,
            "--test" => test_target = args.next(),
            "--trace" => trace = true,
            "--compat" => compat = true,
            "--console" => console_flag = true,
            "--version" | "-v" => version = true,
            "--register" => register = Some(true),
            "--unregister" => register = Some(false),
            // Errors are printed to stderr only; never open a modal box. Needed
            // by any automated caller that cannot click a dialog away.
            "--no-dialog" => set_no_dialog(true),
            // Warn about undefined variables and unimplemented `A_*` names
            // instead of handing back "" in silence (`#Warn` does the same).
            "--strict" => strict = true,
            // Same diagnostics, but `--check` exits non-zero when any warning
            // is found (useful as a CI gate for unknown `A_*` names).
            "--strict-error" => {
                strict = true;
                strict_error = true;
            }
            // Lote E: compila un script en un .exe autónomo.
            "--compile" => {
                match args.next() {
                    Some(s) => compile_src = Some(s),
                    None => {
                        report_error("--compile needs a script path");
                        quit(2);
                    }
                }
            }
            "--icon" => compile_icon = args.next(),
            "--out" => compile_out = args.next(),
            "--bin" => compile_bin = args.next(),
            "--arch" => compile_arch = args.next(),
            "-h" | "--help" => help = true,
            // Those of AutoHotkey, before the script.
            other if compiled.is_none() && script_path.is_none() && other.starts_with('/') && ahk_switch(other) => {
                match other.to_ascii_lowercase().as_str() {
                    "/validate" => check_only = true,
                    "/include" => _ = args.next(),
                    _ => {}
                }
            }
            other => {
                if compiled.is_some() {
                    // Un .exe compilado no recibe un path de script: todos los
                    // posicionales son argumentos para el script (`A_Args`).
                    script_args.push(other.to_string());
                } else if script_path.is_none() {
                    script_path = Some(other.to_string());
                } else {
                    script_args.push(other.to_string());
                }
            }
        }
    }

    // GUI-subsystem binaries start with no console, so `--check`/`--help`
    // launched from a terminal would print nowhere. Attach to the parent
    // console, or allocate one for CLI modes started by double click.
    let cli_mode = check_only
        || console_flag
        || help
        || version
        || register.is_some()
        || test_target.is_some()
        || compat;
    if cli_mode {
        unsafe { ark_win::AttachConsole(0xFFFF_FFFF) };
        if unsafe { ark_win::GetConsoleWindow() }.is_null() {
            unsafe { ark_win::AllocConsole() };
        }
    }

    if version {
        println!("{}", version_text());
        return;
    }
    if help {
        print_help();
        return;
    }
    if let Some(on) = register {
        register_ark(on);
        return;
    }

    // Lote E: modo compilador. Toma `ark.exe` (el intérprete actual), le añade
    // el script embebido y —en Windows— parchea el icono, produciendo un .exe
    // autónomo equivalente a Ahk2Exe.
    if let Some(src) = &compile_src {
        do_compile(
            src,
            &compile_out,
            &compile_icon,
            &compile_bin,
            &compile_arch,
        );
        return;
    }

    if compat {
        print!("{}", compat_markdown());
        return;
    }
    if let Some(target) = &test_target {
        quit(run_tests(target));
    }

    // Hide the console window only when we own it (launched by double-click)
    // and the user did not ask for `--console`.
    if !console_flag {
        let mut process_list = [0u32; 4];
        let count = unsafe {
            ark_win::GetConsoleProcessList(process_list.as_mut_ptr(), process_list.len() as u32)
        };
        if count <= 1 {
            unsafe {
                let hwnd = ark_win::GetConsoleWindow();
                if !hwnd.is_null() {
                    ark_win::ShowWindow(hwnd, ark_win::SW_HIDE);
                }
            }
        }
    }

    // Lote E: un .exe compilado lleva el script embebido; no se lee de disco.
    // La identidad del script (`A_Script*`) pasa a ser la del propio ejecutable,
    // como en AHK v2 compilado.
    let (source, script_abs, path) = if let Some(bundle) = &compiled {
        let exe = std::env::current_exe().unwrap_or_default();
        let abs = if exe.is_absolute() {
            exe
        } else {
            std::env::current_dir().unwrap_or_default().join(exe)
        };
        let name = abs
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| "compiled.exe".into());
        (
            String::from_utf8_lossy(&bundle.script).into_owned(),
            abs.clone(),
            name,
        )
    } else {
        let p = script_path.unwrap_or_else(|| "script.ahk".to_string());
        if !Path::new(&p).exists() {
            report_error(&format!("script not found: {p}"));
            quit(2);
        }
        let src = match fs::read_to_string(&p) {
            Ok(s) => s,
            Err(e) => {
                report_error(&format!("cannot read {p}: {e}"));
                quit(2);
            }
        };
        (src, absolute_script_path(&p), p)
    };

    // Los comentarios de bloque se descartan antes de resolver `#ArkUI` y
    // `#Include`, para que una directiva comentada no se expanda (ni falle si
    // apunta a un archivo inexistente). Se guarda aparte de `source` para que
    // un .exe compilado siga embebiendo el texto original con sus comentarios.
    let comment_free = match ark_script::strip_block_comments(&source) {
        Ok(text) => text,
        Err(e) => {
            report_error(&format!("{path}: {e}"));
            quit(1);
        }
    };

    let ui_document = match ark_ui::script_ui_reference(&comment_free) {
        Ok(reference) => match (
            compiled.as_ref().and_then(|bundle| bundle.ui.as_deref()),
            reference,
        ) {
            (Some(bytes), Some(_)) => match String::from_utf8(bytes.to_vec()) {
                Ok(text) => match ark_ui::Document::parse_lenient(&text) {
                    Ok((document, warnings)) => {
                        report_ui_warnings(&format!("embedded .arkui in {path}"), &warnings);
                        Some(document)
                    }
                    Err(e) => {
                        report_error(&format!("embedded .arkui in {path}: {e}"));
                        quit(1);
                    }
                },
                Err(e) => {
                    report_error(&format!("embedded .arkui in {path} is not UTF-8: {e}"));
                    quit(1);
                }
            },
            (Some(_), None) => {
                report_error(&format!(
                    "compiled bundle {path} contains .arkui data but the script has no #ArkUI directive"
                ));
                quit(1);
            }
            (None, Some(reference)) if compiled.is_some() => {
                report_error(&format!(
                    "compiled script {path} references {reference}, but this executable does not embed its .arkui file; recompile it with the current ark.exe"
                ));
                quit(1);
            }
            (None, Some(reference)) => {
                let ui_path = ark_ui::resolve_script_ui_path(&script_abs, &reference);
                let text = match fs::read_to_string(&ui_path) {
                    Ok(text) => text,
                    Err(e) => {
                        report_error(&format!(
                            "cannot read .arkui file {}: {e}",
                            ui_path.display()
                        ));
                        quit(1);
                    }
                };
                match ark_ui::Document::parse_lenient(&text) {
                    Ok((document, warnings)) => {
                        report_ui_warnings(&ui_path.display().to_string(), &warnings);
                        Some(document)
                    }
                    Err(e) => {
                        report_error(&format!("invalid .arkui file {}: {e}", ui_path.display()));
                        quit(1);
                    }
                }
            }
            (None, None) => None,
        },
        Err(e) => {
            report_error(&format!("{path}: {e}"));
            quit(1);
        }
    };

    // Lote C: las directivas de carga se resuelven ANTES de parsear, igual que
    // AHK v2. Asi `--check`, el parser y los tests ven el mismo texto expandido.
    let pre = match ark_script::preprocess(&comment_free, &script_abs) {
        Ok(p) => p,
        Err(e) => {
            load_error(&e.file.to_string_lossy(), e.line, &e.message);
        }
    };
    pre.remember_origins();
    let _ = SCRIPT_NAME.set(file_name(&script_abs.to_string_lossy()));
    // An error in a line of the script, which does not load.
    let fail = |line: usize, message: &str| -> ! {
        let (file, line) = ark_script::origin(line);
        load_error(&file.unwrap_or_else(|| script_abs.to_string_lossy().into_owned()), line, message)
    };
    // `ark --check` lists what the script has.
    macro_rules! list {
        ($($text:tt)*) => { if check_only { println!($($text)*) } };
    }
    for (what, line) in &pre.requires {
        if let Err(e) = check_requires(what) {
            fail(*line, &e);
        }
    }
    // `--check` es un modo de CI: no debe pelear por la instancia con un script
    // que este corriendo de verdad.
    let (items, global_names, warnings) = match ark_script::parse_checked(&pre.source, &ahk_v2::known) {
        Ok(checked) => checked,
        Err(e) => {
            let text = e.to_string();
            let line = text.strip_prefix("line ").and_then(|t| t.split_once(": ")).and_then(|(n, why)| Some((n.parse().ok()?, why)));
            match line {
                Some((n, why)) => fail(n, why),
                None => fail(1, &text),
            }
        }
    };

    if !check_only && !enforce_single_instance(pre.single_instance, &script_abs, ark_runtime::dialogs_suppressed()) {
        return;
    }

    let mut entries: Vec<Entry> = Vec::new();
    let mut bodies: Vec<Vec<Stmt>> = Vec::new();
    let mut specs: Vec<String> = Vec::new();
    let mut functions: Vec<Function> = Vec::new();
    let mut classes: Vec<ark_script::ClassDef> = Vec::new();
    let mut hotstrings: Vec<HotstringDef> = Vec::new();
    let mut top_level: Vec<Stmt> = Vec::new();
    // `#HotIf` applies to every definition that follows it, until the next one.
    let mut condition = Condition::Always;
    // Expressions only the interpreter can evaluate (`#HotIf MiVariable`).
    let mut hotif: Vec<Expr> = Vec::new();
    let mut hotif_directives = Vec::new();
    // Two of the same key under the same condition: `~` and `$` do not count.
    let mut defined: Vec<(ark_hotkey::keys::Hotkey, String, Condition)> = Vec::new();
    // `#SuspendExempt` exempts the hotkeys defined after it from `Suspend`.
    let mut exempt = false;
    // `#InputLevel`, `#MaxThreadsPerHotkey` and `#MaxThreadsBuffer`.
    let mut per_hotkey = ark_runtime::HotkeyThreads::default();
    let mut attributes: Vec<ark_runtime::HotkeyThreads> = Vec::new();
    // `#Hotstring`: options of those that follow.
    let mut hotstring_options = Options::default();
    let mut thread_directives: Vec<(String, String)> = Vec::new();
    // By [`ark_script::About`]: those of a script without `#Warn`.
    let mut warn_modes = [WarnMode::MsgBox, WarnMode::Off, WarnMode::MsgBox];

    // A script works in its own folder, wherever it was started from.
    let initial_dir = std::env::current_dir().unwrap_or_default();
    if let Some(folder) = script_abs.parent() {
        let _ = std::env::set_current_dir(folder);
    }

    for item in items {
        match item {
            Item::Hotkey { spec, body, line } => {
                let hotkey = match parse_hotkey(&spec) {
                    Ok(h) => h,
                    Err(e) => match e.split_once("\n  Specifically: ") {
                        // Only the key when it could be a name; else the whole line.
                        Some((why, name)) if why == "Invalid key name." && name.chars().all(|c| c.is_alphanumeric() || c == '_') => fail(line, &format!("{why}\n  Specifically: {name}")),
                        Some((_, name)) if spec.trim().contains([' ', '\t']) && spec.trim().starts_with(char::is_alphanumeric) => {
                            fail(line, if name.starts_with(char::is_alphanumeric) { "Unexpected \":\"" } else { "Missing operand." })
                        }
                        Some(_) => fail(line, &format!("Invalid hotkey.\n  Specifically: {}", pre.source.lines().nth(line - 1).unwrap_or("").trim())),
                        None => fail(line, &e),
                    },
                };
                let alt_tab = match body.as_slice() {
                    [Stmt::Call { name, args }] if args.is_empty() => AltTab::from_name(name),
                    _ => None,
                };
                // Several labels with one code, and that code is a key.
                if let [Stmt::Block(at), word] = body.as_slice() {
                    if let ([Stmt::Line(at)], Some(_)) = (at.as_slice(), remap_target(std::slice::from_ref(word))) {
                        fail(*at, ark_script::NO_BRACE);
                    }
                }
                let hotkey = match alt_tab.map(|kind| kind.adapt(hotkey.clone())) {
                    Some(Err(why)) => fail(line, &format!("{why}\n  Specifically: {spec}")),
                    Some(Ok(adapted)) => adapted,
                    None => hotkey,
                };
                let remap = remap_target(&body);
                if let ([Stmt::Call { name, args }], None) = (body.as_slice(), &remap) {
                    if let ("<remap>", Some(Expr::Str(text))) = (name.as_str(), args.first()) {
                        fail(line, &format!("This line does not contain a recognized action.\n  Specifically: {text}"));
                    }
                }
                let mut name = spec.clone();
                if remap.is_none() {
                    let mut twins = defined.iter().filter(|(h, _, _)| h.same(&hotkey)).peekable();
                    // All the variants of a hotkey have the name of the first.
                    if let Some((_, first, _)) = twins.peek() {
                        name = first.clone();
                    }
                    if twins.any(|(_, _, c)| *c == condition) {
                        fail(line, &format!("Duplicate hotkey.\n  Specifically: {spec}"));
                    }
                    defined.push((hotkey.clone(), name.clone(), condition.clone()));
                }
                if let Some((target, mods, typed)) = remap {
                    list!(
                        "remap     {spec:<16} -> {}{}",
                        target.name,
                        condition_note(&condition)
                    );
                    // `F13::F14` is `*F13::`; the modifiers of the target go with it.
                    let hotkey = ark_hotkey::keys::Hotkey { wildcard: true, ..hotkey };
                    entries.push(Entry::remap(hotkey, target).with_mods(mods, typed).with_condition(condition.clone()).with_exempt(exempt).with_level(per_hotkey.level));
                } else {
                    let index = bodies.len();
                    bodies.push(if alt_tab.is_some() { Vec::new() } else { body });
                    specs.push(name);
                    attributes.push(per_hotkey);
                    list!(
                        "hotkey    {spec:<16} ({} statement(s)){}",
                        bodies[index].len(),
                        condition_note(&condition)
                    );
                    entries.push(Entry { alt_tab, ..Entry::new(hotkey, index) }.with_hook(per_hotkey.hook).with_condition(condition.clone()).with_exempt(exempt).with_level(per_hotkey.level));
                }
            }
            Item::Hotstring {
                options,
                trigger,
                replacement,
                line,
                body,
            } => {
                let parsed = match hotstring_options.clone().with(options.trim_matches(':')) {
                    Ok(parsed) => parsed,
                    Err(bad) => {
                        fail(line, &format!("Invalid option.\n  Specifically: {bad}"));
                    }
                };
                let priority = parsed.priority;
                let mut def = HotstringDef::new(parsed, trigger.clone(), replacement.clone()).with_condition(condition.clone());
                def.level = per_hotkey.level;
                def.options.exempt |= exempt;
                if let Some(body) = body {
                    list!(
                        "hotstring {trigger:<16} ({} statement(s)) (line {line}){}",
                        body.len(),
                        condition_note(&condition)
                    );
                    // Like a hotkey body: `A_ThisHotkey` is `:opts:trigger`.
                    def = def.with_action(bodies.len());
                    bodies.push(body);
                    attributes.push(ark_runtime::HotkeyThreads { priority, ..per_hotkey });
                    let opts = if options.is_empty() { "::".to_string() } else { options.clone() };
                    specs.push(format!("{opts}{trigger}"));
                } else {
                    list!(
                        "hotstring {trigger:<16} -> {replacement} (line {line}){}",
                        condition_note(&condition)
                    );
                }
                hotstrings.push(def);
            }
            Item::Function(f) => {
                list!("function  {}({} params)", f.name, f.params.len());
                functions.push(f);
            }
            Item::Class(c) => {
                list!(
                    "class     {}{} ({} method(s), {} field(s))",
                    c.name,
                    c.base
                        .as_ref()
                        .map(|b| format!(" extends {b}"))
                        .unwrap_or_default(),
                    c.methods.len(),
                    c.fields.len()
                );
                // Its `static` fields run here, if nothing named it before.
                top_level.push(Stmt::Expr(Expr::Var(c.name.clone())));
                classes.push(c);
            }
            Item::Directive { text, line } => {
                list!("directive {text}");
                let word = text.split_whitespace().next().unwrap_or("");
                if !directive_is_known(&text) && !ahk_v2::DIRECTIVES.iter().any(|d| d.eq_ignore_ascii_case(word)) {
                    fail(line, &format!("This line does not contain a recognized action.\n  Specifically: {text}"));
                }
                // Lo que ARK no hace se ignora: que `--check` lo diga.
                if check_only && !directive_is_known(&text) {
                    let word = text.split_whitespace().next().unwrap_or("");
                    eprintln!("ark: warning: {path}:{line}: directive `{word}` is not supported (ignored)");
                }
                if let Some(next) = directive_condition(&text, &mut hotif) {
                    match next {
                        Ok(next) => {
                            if let Some((_, rest)) = text.split_once(char::is_whitespace) {
                                hotif_directives.push((rest.trim().to_string(), next.clone()));
                            }
                            condition = next;
                        }
                        Err(e) => {
                            fail(line, &e.to_string());
                        }
                    }
                }
                if !check_only {
                    let (word, rest) = text.split_once(char::is_whitespace).unwrap_or((&text, ""));
                    match word.to_ascii_lowercase().as_str() {
                        "#notrayicon" => ark_gui::tray::set_hidden(true),
                        "#dllload" => {
                            if let Err(e) = load_dll_directive(rest) {
                                fail(line, &e.to_string());
                            }
                        }
                        _ => {}
                    }
                }
                let (word, rest) = text.split_once(char::is_whitespace).unwrap_or((&text, ""));
                let rest = rest.split(" ;").next().unwrap_or("").trim();
                let number = leading_number(rest);
                let on = match rest.to_ascii_lowercase().as_str() {
                    "0" | "false" => Some(false),
                    "" | "1" | "true" => Some(true),
                    _ => None,
                };
                // What is wrong with it, as AHK says it.
                let mut invalid = None;
                match word.to_ascii_lowercase().as_str() {
                    "#suspendexempt" => match on {
                        Some(on) => exempt = on,
                        None => invalid = Some(text.clone()),
                    },
                    "#usehook" => match on {
                        Some(on) => per_hotkey.hook = on,
                        None => invalid = Some(rest.into()),
                    },
                    "#inputlevel" => match number {
                        0..=100 => per_hotkey.level = number as u8,
                        _ => invalid = Some(text.clone()),
                    },
                    "#maxthreadsperhotkey" => per_hotkey.max = number.clamp(1, 255) as usize,
                    "#maxthreadsbuffer" => match on {
                        Some(on) => per_hotkey.buffer = on,
                        None => invalid = Some(rest.into()),
                    },
                    "#errorstdout" => LOAD_TO_STDERR.store(true, std::sync::atomic::Ordering::Relaxed),
                    "#warn" => {
                        let (about, mode) = rest.split_once(',').map_or((rest, ""), |(a, m)| (a.trim(), m.trim()));
                        let kinds: &[ark_script::About] = match about.to_ascii_lowercase().as_str() {
                            "varunset" => &[ark_script::About::VarUnset],
                            "localsameasglobal" => &[ark_script::About::LocalSameAsGlobal],
                            "unreachable" => &[ark_script::About::Unreachable],
                            "" | "all" => &[ark_script::About::VarUnset, ark_script::About::LocalSameAsGlobal, ark_script::About::Unreachable],
                            _ => fail(line, &format!("Parameter #1 invalid.\n  Specifically: {word} {about}")),
                        };
                        let mode = match mode.to_ascii_lowercase().as_str() {
                            "" | "msgbox" => WarnMode::MsgBox,
                            "stdout" => WarnMode::StdOut,
                            "outputdebug" => WarnMode::OutputDebug,
                            "off" => WarnMode::Off,
                            _ => fail(line, &format!("Parameter #2 invalid.\n  Specifically: {mode}")),
                        };
                        kinds.iter().for_each(|k| warn_modes[*k as usize] = mode);
                    }
                    "#hotstring" => {
                        let (first, chars) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
                        match first.to_ascii_lowercase().as_str() {
                            "nomouse" => thread_directives.push(("#nomouse".into(), String::new())),
                            "endchars" if chars.is_empty() => fail(line, &format!("Invalid option.\n  Specifically: {first}")),
                            "endchars" => thread_directives.push(("#endchars".into(), unescape(chars))),
                            _ => match hotstring_options.clone().with(rest) {
                                Ok(options) => hotstring_options = options,
                                Err(_) => invalid = Some(rest.into()),
                            },
                        }
                    }
                    "#maxthreads" | "#hotiftimeout" | "#clipboardtimeout" => thread_directives.push((word.to_ascii_lowercase(), number.to_string())),
                    "#winactivateforce" => thread_directives.push((word.to_ascii_lowercase(), String::new())),
                    _ => {}
                }
                if let Some(what) = invalid {
                    fail(line, &format!("Parameter #1 invalid.\n  Specifically: {what}"));
                }
            }
            Item::Stmt(s) => {
                top_level.push(s);
            }
        }
    }
    // What ARK has besides what AHK has is not a variable without a value.
    let warnings = warnings.into_iter().filter(|w| {
        let low = w.name.to_ascii_lowercase();
        w.about != ark_script::About::VarUnset
            || !ark_runtime::is_builtin_function(&low) && !KNOWN_A_VARS.contains(&low.as_str()) && !matches!(low.as_str(), "uia" | "arkui")
    });
    for w in warnings.filter(|_| compiled.is_none()) {
        let mode = if check_only { WarnMode::StdOut } else { warn_modes[w.about as usize] };
        if warn_modes[w.about as usize] == WarnMode::Off {
            continue;
        }
        let (file, line) = ark_script::origin(w.line);
        let file = file.unwrap_or_else(|| script_abs.to_string_lossy().into_owned());
        let place = if w.about == ark_script::About::LocalSameAsGlobal { format!("  (in function {})", w.place) } else { String::new() };
        let mut shown = format!("{file} ({line}) : ==> Warning: {}", w.message);
        if !w.name.is_empty() {
            shown.push_str(&format!("\n     Specifically: {}{place}", w.name));
        }
        match mode {
            WarnMode::Off => {}
            WarnMode::StdOut => println!("{shown}"),
            WarnMode::OutputDebug => unsafe { ark_win::OutputDebugStringW(ark_win::wide(&shown).as_ptr()) },
            WarnMode::MsgBox => {
                let mut lines = Interpreter::new();
                lines.source = pre.source.lines().map(str::to_string).collect();
                let about = if w.name.is_empty() { String::new() } else { format!("Specifically: {}{place}\n\n", w.name) };
                let text = format!("Warning: {}\n\n{about}{}\nFor more details, read the documentation for #Warn.", w.message, lines.lines_around(w.line));
                let report = ark_runtime::Report { text, plain: shown, stack: String::new(), resumable: true, warning: true };
                match report_runtime(&report) {
                    ark_runtime::Answer::ExitApp => quit(0),
                    ark_runtime::Answer::Edit => {
                        let _ = std::process::Command::new("notepad.exe").arg(&file).spawn();
                    }
                    ark_runtime::Answer::Reload => {
                        let again = std::env::current_exe().map(|exe| std::process::Command::new(exe).args(std::env::args_os().skip(1)).spawn());
                        quit(if matches!(again, Ok(Ok(_))) { 0 } else { 1 });
                    }
                    _ => {}
                }
            }
        }
    }
    if check_only {
        // `pre.files` puede repetir una ruta por cada `#IncludeAgain`; para el
        // resumen se cuentan los ficheros distintos, no las expansioness.
        let included_files = pre
            .files
            .iter()
            .skip(1)
            .collect::<std::collections::HashSet<_>>()
            .len();
        println!(
            "ark: {path} parsed OK ({} hotkey(s), {} hotstring(s), {} function(s), {} class(es), {} include(s))",
            entries.len(),
            hotstrings.len(),
            functions.len(),
            classes.len(),
            included_files
        );
        if !pre.requires.is_empty() {
            println!("ark: #Requires {}", pre.requires.iter().map(|(what, _)| what.as_str()).collect::<Vec<_>>().join(" | "));
        }
        println!(
            "ark: #SingleInstance {}",
            single_instance_label(pre.single_instance)
        );
        check_skin_literals(&comment_free, &script_abs);
        // `--check` never runs the interpreter, so the runtime strict warnings
        // were invisible. Report unknown `A_*` names statically here; the
        // runtime still warns about undefined variables when the script runs.
        // S80-02: una llamada a una función que no existe solo fallaba al
        // ejecutarse esa línea; `--check` la detecta sin correr nada.
        top_level.extend(hotif.into_iter().map(Stmt::Expr));
        let script = walk_script(&functions, &classes, &top_level, &bodies);
        let unresolved = unresolved_calls(&script);
        for u in &unresolved {
            eprintln!("ark: error: {u}");
        }
        if !unresolved.is_empty() {
            report_error(&format!(
                "{path}: {} call(s) to unknown function(s)",
                unresolved.len()
            ));
            quit(1);
        }
        if strict {
            let mut warnings = unknown_a_vars(&pre.source);
            warnings.extend(undefined_variables(&script));
            for w in &warnings {
                eprintln!("ark: warning: {w}");
            }
            eprintln!("ark: {n} strict warning(s)", n = warnings.len());
            if strict_error && !warnings.is_empty() {
                quit(1);
            }
        }
        return;
    }

    if entries.is_empty()
        && hotstrings.is_empty()
        && top_level.is_empty()
        && ui_document.is_none()
    {
        return;
    }

    let has_actions = !entries.is_empty() || !hotstrings.is_empty();

    let bodies = Arc::new(bodies);
    let specs = Arc::new(specs);
    let flags = Arc::new(Flags::default());
    let interpreter = Arc::new(Mutex::new(Interpreter::new()));
    {
        let mut interp = interpreter.lock().unwrap();
        interp.define_functions(functions);
        interp.hotkey_bodies = bodies;
        interp.global_names = Some(global_names);
        interp.source = pre.source.lines().map(str::to_string).collect();
        interp.hotkey_specs = specs;
        interp.hotkey_threads = attributes;
        interp.new_hotkey_threads = per_hotkey;
        interp.hotstring_options = hotstring_options;
        for (word, value) in thread_directives {
            let number = value.parse::<i64>().unwrap_or(0);
            match word.as_str() {
                "#nomouse" => flags.ignore_mouse.store(true, std::sync::atomic::Ordering::Relaxed),
                "#endchars" => flags.set_end_chars(value),
                "#maxthreads" => interp.max_threads = number.clamp(1, 255) as usize,
                "#hotiftimeout" => ark_hotkey::condition::set_reply_timeout(number.max(0) as u64),
                "#clipboardtimeout" => ark_win::set_clipboard_timeout(number),
                "#winactivateforce" => ark_win::set_activate_force(true),
                _ => {}
            }
        }
        interp.hotif = hotif;
        interp.hotif_directives = hotif_directives;
        interp.flags = Some(flags.clone());
        interp.strict = strict;
        // `A_ARKBuild`: mismo commit y fecha que imprime `ark --version`. Lo
        // sella `build.rs` en este crate, así que aquí sí están disponibles.
        interp.build_stamp = format!(
            "{} {}",
            option_env!("ARK_COMMIT").unwrap_or("no-git"),
            option_env!("ARK_BUILD_DATE").unwrap_or("desconocida")
        );
        // Lote E: un .exe compilado marca `A_IsCompiled` y ya no necesita
        // `ark.exe` instalado para correr (el script está embebido arriba).
        interp.is_compiled = compiled.is_some();
        if let Some(bundle) = &compiled {
            let _ = ark_runtime::system::INSTALLED.set(bundle.files.clone());
        }
        interp.initial_dir = initial_dir.to_string_lossy().into_owned();
        // `A_ScriptDir` debe ser **absoluta** (como en AHK v2) aunque el script
        // se pase por ruta relativa: si no, `A_ScriptDir . "\x.db"` produce
        // `\x.db` (raíz de la unidad) y `sqlite3_open` falla con
        // SQLITE_CANTOPEN (14).
        let absolute = &script_abs;
        // `A_Args`: solo los argumentos posicionales posteriores al script.
        interp.args = script_args;
        interp.script_name = absolute
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_default();
        interp.script_dir = absolute
            .parent()
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_default();
        interp.script_path = absolute.to_string_lossy().to_string();
        // After the paths: a `static` field may read `A_ScriptDir`.
        interp.define_classes(classes);
        if trace {
            let log = absolute.with_extension("trace.log");
            match fs::File::create(&log) {
                Ok(file) => {
                    interp.trace = Some((file, std::time::Instant::now()));
                    let shown = log.display().to_string();
                    interp.trace(|| format!("start  {path} (log: {shown})"));
                }
                Err(e) => eprintln!("ark: warning: cannot create {}: {e}", log.display()),
            }
        }
        if let Some(document) = &ui_document {
            if let Err(e) = interp.load_arkui(document) {
                report_error(&format!("could not initialize .arkui: {}", e.message()));
                quit(1);
            }
        }
    }

    let (tx, rx) = mpsc::channel::<usize>();
    // `.arkui` is drawn at 96 dots per inch and Windows stretches it.
    if ui_document.is_none() {
        unsafe { ark_win::SetProcessDPIAware() };
    }
    ark_win::script_thread::begin();
    // Native callbacks (`CallbackCreate`) reach the interpreter through this.
    ark_runtime::share(&interpreter);

    let hotkey_queue = interpreter
        .lock()
        .unwrap()
        .hotkey_queue
        .clone();

    // A thread queues what the hook sends and the one of the script runs it, so
    // a hotkey that is in a `Sleep` or a loop can be interrupted by another.
    interpreter.lock().unwrap().report = report_runtime;
    std::thread::spawn(move || {
        while let Ok(index) = rx.recv() {
            hotkey_queue
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .push_back(index);
            ark_win::script_thread::wake();
        }
    });
    flags.set_written(&entries, &hotstrings);
    let engine = Arc::new(Mutex::new(
        Engine::with_hotstrings(entries, hotstrings).share_flags(flags),
    ));

    // Install the hook *before* the auto-execute section runs, so hotkeys are
    // alive as soon as the script starts.
    let hook_thread = start(engine, tx);
    ark_hotkey::hook::wait_ready();

    ark_gui::tray::start_main_window(&main_title(&script_abs), ui_document.is_none() && !ark_gui::tray::is_hidden());
    // Como AHK v2, el ícono está desde el arranque: así un script sin ventana se
    // puede cerrar. Con `.arkui` sigue apareciendo solo si el script lo usa.
    if ui_document.is_none() {
        let interp = ark_runtime::lock_answering(&interpreter).unwrap();
        interp.tray().set_tip(&interp.script_name);
    }

    // The start of the script ended with an error.
    let mut failed = false;
    // Run top-level statements once at startup (AHK's auto-execute section).
    if !top_level.is_empty() {
        let mut interp = ark_runtime::lock_answering(&interpreter).unwrap();
        interp.keep_first_settings();
        interp.starting(true);
        let ran = interp.exec(&top_level);
        interp.starting(false);
        if ran.is_err() {
            // It was told already, and only its thread ends: the script goes
            // on if something keeps it, as in AHK. With `.arkui` it ends.
            if ui_document.is_some() {
                interp.run_exit_callbacks("Error", 1);
                drop(interp);
                quit(1);
            }
            failed = true;
        }
        interp.end_of_start();
    }

    if ui_document.is_some() {
        let mut interp = match ark_runtime::lock_answering(&interpreter) {
            Ok(interp) => interp,
            Err(poisoned) => poisoned.into_inner(),
        };
        if let Err(e) = interp.show_arkui().and_then(|_| interp.run_arkui_loop()) {
            let context = interp.error_context();
            report_error(&format!(
                "runtime error in .arkui event loop: {}{context}",
                e.message()
            ));
            interp.run_exit_callbacks("Error", 1);
            quit(1);
        }
        let code = interp.exit_code;
        interp.run_exit_callbacks("Exit", code);
        drop(interp);
        quit(code);
    }

    if !has_actions {
        // A GUI-only script stays alive while windows or timers exist.
        loop {
            let idle = {
                let mut interp = match ark_runtime::lock_answering(&interpreter) {
                    Ok(i) => i,
                    Err(p) => p.into_inner(),
                };
                interp.pump_hotkeys();
                interp.tick_timers();
                // Sin `g.Wait()` las ventanas se atienden aquí.
                if let Err(e) = interp.pump_gui_events(None) {
                    interp.tell(&e);
                    interp.run_exit_callbacks("Error", 1);
                    quit(1);
                }
                !interp.has_open_gui() && !interp.is_persistent() && interp.timers.iter().all(|t| !t.enabled) && !interp.has_runtime_hotkeys()
            };
            if idle {
                let mut interp = ark_runtime::lock_answering(&interpreter).unwrap_or_else(|p| p.into_inner());
                let code = interp.exit_code;
                interp.run_exit_callbacks(if failed { "Error" } else { "Exit" }, code);
                drop(interp);
                // Whoever runs it without windows looks at the code.
                quit(if failed && ark_runtime::dialogs_suppressed() { 1 } else { code });
            }
            ark_win::script_thread::wait(10);
        }
    }

    // Hotkeys, timers and windows, while the hook is alive.
    while !hook_thread.is_finished() {
        {
            let mut interp = match ark_runtime::lock_answering(&interpreter) {
                Ok(i) => i,
                Err(p) => p.into_inner(),
            };
            interp.pump_hotkeys();
            interp.tick_timers();
            if let Err(e) = interp.pump_gui_events(None) {
                interp.tell(&e);
                interp.run_exit_callbacks("Error", 1);
                quit(1);
            }
        }
        ark_win::script_thread::wait(10);
    }

    match hook_thread.join() {
        Ok(Ok(())) => {}
        Ok(Err(e)) => report_error(&format!("hook error: {e}")),
        Err(_) => report_error("hook thread panicked"),
    }
}

/// `` `n `` and the others in the argument of a directive.
fn unescape(text: &str) -> String {
    let mut out = String::new();
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        match (c, c == '`') {
            (_, true) => match chars.next() {
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some('s') => out.push(' '),
                Some('r') => out.push('\r'),
                Some(other) => out.push(other),
                None => {}
            },
            _ => out.push(c),
        }
    }
    out
}

/// `#DllLoad [*i ]file`: loads the library before the script starts; `*i`
/// ignores a failure.
fn load_dll_directive(arg: &str) -> Result<(), String> {
    let arg = arg.split(" ;").next().unwrap_or("").trim();
    let arg = arg.trim_matches('"');
    let (optional, file) = match arg.get(..2).filter(|p| p.eq_ignore_ascii_case("*i")) {
        Some(_) => (true, arg[2..].trim()),
        None => (false, arg),
    };
    // A folder, or nothing: where the next ones are looked for.
    if file.is_empty() || std::path::Path::new(file).is_dir() {
        ark_win::set_dll_folder(file);
        return Ok(());
    }
    if ark_win::load_library(file) || optional {
        return Ok(());
    }
    Err(format!("Failed to load DLL.\n  Specifically: {file}"))
}

/// Directives this build acts on (the others are ignored). `#Include`,
/// `#IncludeAgain`, `#Requires` and `#SingleInstance` are taken by the
/// preprocessor; the rest arrive here as `Item::Directive`. Kept honest by
/// `known_directives_are_the_handled_ones`.
const KNOWN_DIRECTIVES: &[&str] = &[
    "#clipboardtimeout", "#errorstdout", "#hotiftimeout", "#hotstring", "#inputlevel", "#maxthreads",
    "#maxthreadsbuffer", "#maxthreadsperhotkey", "#usehook", "#winactivateforce",
    "#dllload", "#hotif", "#include", "#includeagain", "#notrayicon", "#requires", "#singleinstance",
    "#suspendexempt", "#warn",
    // AHK v1, still accepted.
    "#if", "#ifwinactive", "#ifwinexist", "#ifwinnotactive", "#ifwinnotexist",
    // Propia de ARK: la lee `ark_ui::script_ui_reference`.
    "#arkui",
];

fn directive_is_known(text: &str) -> bool {
    let word = text.split_whitespace().next().unwrap_or("").to_ascii_lowercase();
    KNOWN_DIRECTIVES.contains(&word.as_str())
}

/// `ark --compat`: runs one of `ahk_v2::SYNTAX`. True only if it parses, runs
/// without error (its `AssertEq` included) and does not panic.
fn as_str(v: &[String]) -> Vec<&str> {
    v.iter().map(|s| s.as_str()).collect()
}

fn snippet_runs(src: &str) -> bool {
    let Ok(items) = parse(src) else {
        return false;
    };
    let run = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let mut interp = Interpreter::new();
        let mut functions = Vec::new();
        let mut classes = Vec::new();
        let mut stmts = Vec::new();
        for item in items {
            match item {
                Item::Function(f) => functions.push(f),
                Item::Class(c) => classes.push(c),
                Item::Stmt(s) => stmts.push(s),
                _ => {}
            }
        }
        interp.define_functions(functions);
        interp.define_classes(classes);
        interp.exec(&stmts).is_ok()
    }));
    run.unwrap_or(false)
}

/// `ark --compat`: which AHK v2 functions, variables, methods, directives and
/// syntax this build has.
/// The output is docs/AHK_V2_COMPATIBILITY.md; a test keeps them equal.
fn compat_markdown() -> String {
    // A failing snippet may panic: keep its message out of the output.
    let hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(|_| {}));
    let syntax: Vec<(&str, bool)> = ahk_v2::SYNTAX.iter().map(|(name, src)| (*name, snippet_runs(src))).collect();
    std::panic::set_hook(hook);

    let interp = Interpreter::new();
    let has_var = |v: &str| {
        let low = v.to_ascii_lowercase();
        interp.has_builtin_var(&low) || KNOWN_A_VARS.contains(&low.as_str())
    };
    let (funcs_ok, funcs_missing): (Vec<&str>, Vec<&str>) = ahk_v2::FUNCTIONS
        .iter()
        .partition(|f| ark_runtime::is_builtin_function(f));
    let (vars_ok, vars_missing): (Vec<&str>, Vec<&str>) =
        ahk_v2::VARIABLES.iter().partition(|v| has_var(v));
    let in_ahk = |list: &[&str], name: &str| list.iter().any(|a| a.eq_ignore_ascii_case(name));
    let funcs_extra: Vec<&str> = ark_runtime::BUILTIN_FUNCTIONS
        .iter()
        .copied()
        .filter(|f| !in_ahk(ahk_v2::FUNCTIONS, f))
        .collect();
    let vars_extra: Vec<&str> = KNOWN_A_VARS
        .iter()
        .copied()
        .filter(|v| !in_ahk(ahk_v2::VARIABLES, v))
        .collect();
    // Methods, per AHK class: "Class.Method".
    let mut methods_ok: Vec<String> = Vec::new();
    let mut methods_missing: Vec<String> = Vec::new();
    for (class, ark_class, names) in ahk_v2::METHODS {
        for name in *names {
            let has = ark_class.is_some_and(|c| ark_runtime::has_builtin_method(c, name));
            let item = format!("{class}.{name}");
            if has {
                methods_ok.push(item);
            } else {
                methods_missing.push(item);
            }
        }
    }
    let mut methods_extra: Vec<String> = Vec::new();
    for (ark_class, names) in ark_runtime::BUILTIN_METHODS {
        let ahk = ahk_v2::METHODS.iter().find(|(_, c, _)| *c == Some(*ark_class));
        for name in *names {
            if !ahk.is_some_and(|(_, _, list)| in_ahk(list, name)) {
                methods_extra.push(format!("{ark_class}.{name}"));
            }
        }
    }
    let (dirs_ok, dirs_missing): (Vec<&str>, Vec<&str>) =
        ahk_v2::DIRECTIVES.iter().partition(|d| directive_is_known(d));
    let syntax_ok: Vec<&str> = syntax.iter().filter(|(_, ok)| *ok).map(|(n, _)| *n).collect();
    let syntax_missing: Vec<&str> = syntax.iter().filter(|(_, ok)| !*ok).map(|(n, _)| *n).collect();

    let list = |names: &[&str]| {
        let mut out = String::new();
        let mut line = String::new();
        for (i, name) in names.iter().enumerate() {
            let item = format!("`{name}`{}", if i + 1 < names.len() { "," } else { "" });
            if !line.is_empty() && line.len() + item.len() + 1 > 78 {
                out.push_str(line.trim_end());
                out.push('\n');
                line.clear();
            }
            line.push_str(&item);
            line.push(' ');
        }
        out.push_str(line.trim_end());
        out.push('\n');
        out
    };
    let bullets = |names: &[&str]| names.iter().map(|n| format!("- {n}\n")).collect::<String>();
    let pct = |ok: usize, total: usize| ok * 100 / total.max(1);
    let mut md = String::from(
        "# ARK compatibility with AutoHotkey v2\n\n\
         Generated with `ark --compat > docs\\AHK_V2_COMPATIBILITY.md`; do not edit by hand\n\
         (`cargo test` fails if it is out of date). A function counts as\n\
         implemented if `ark --check` recognizes it; a variable, if the interpreter\n\
         gives it a value; a method, if its class dispatcher handles it; a\n\
         directive, if ARK does something with it; a syntax construct, if its test\n\
         script runs and gives the result of AHK v2. Being implemented does not\n\
         guarantee that it accepts all AHK v2 options. The reference lists\n\
         and test scripts are in `crates/ark-cli/src/ahk_v2.rs`. Object\n\
         properties are not counted yet.\n\n\
         | | AHK v2 | In ARK | Missing |\n|---|---|---|---|\n",
    );
    for (what, total, ok) in [
        ("Functions", ahk_v2::FUNCTIONS.len(), funcs_ok.len()),
        ("Variables `A_*`", ahk_v2::VARIABLES.len(), vars_ok.len()),
        ("Methods", methods_ok.len() + methods_missing.len(), methods_ok.len()),
        ("Directives", ahk_v2::DIRECTIVES.len(), dirs_ok.len()),
        ("Syntax", syntax.len(), syntax_ok.len()),
    ] {
        md.push_str(&format!("| {what} | {total} | {ok} ({} %) | {} |\n", pct(ok, total), total - ok));
    }
    for (title, names) in [
        ("Missing functions", funcs_missing.clone()),
        ("Missing variables", vars_missing.clone()),
        ("Missing methods", as_str(&methods_missing)),
        ("Missing directives (ignored)", dirs_missing.clone()),
    ] {
        md.push_str(&format!("\n## {title} ({})\n\n", names.len()));
        md.push_str(&list(&names));
    }
    md.push_str(&format!("\n## Missing syntax ({})\n\n", syntax_missing.len()));
    md.push_str(&bullets(&syntax_missing));
    md.push_str(&format!(
        "\n## Known behaviour differences ({})\n\n\
         Written by hand in `ahk_v2::BEHAVIOUR`: they cannot be detected by running.\n\n",
        ahk_v2::BEHAVIOUR.len()
    ));
    md.push_str(&bullets(ahk_v2::BEHAVIOUR));
    for (title, names) in [
        ("Implemented functions", funcs_ok.clone()),
        ("Implemented variables", vars_ok.clone()),
        ("Implemented methods", as_str(&methods_ok)),
        ("Implemented directives", dirs_ok.clone()),
    ] {
        md.push_str(&format!("\n## {title} ({})\n\n", names.len()));
        md.push_str(&list(&names));
    }
    md.push_str(&format!("\n## Implemented syntax ({})\n\n", syntax_ok.len()));
    md.push_str(&bullets(&syntax_ok));
    for (title, names) in [
        ("ARK-specific functions", funcs_extra),
        ("ARK-specific variables", vars_extra),
        ("ARK-specific methods", as_str(&methods_extra)),
    ] {
        md.push_str(&format!("\n## {title} ({})\n\n", names.len()));
        md.push_str(&list(&names));
    }
    md
}

/// `ark --test`: runs every `Test_*` function of a script, or of each
/// `test_*.ark` in a folder. The top-level section runs first as setup. Exit
/// code 0 only when there were tests and all of them passed.
fn run_tests(target: &str) -> i32 {
    let target_path = Path::new(target);
    let files: Vec<std::path::PathBuf> = if target_path.is_dir() {
        let mut files: Vec<_> = fs::read_dir(target_path)
            .map(|dir| {
                dir.filter_map(|entry| entry.ok().map(|e| e.path()))
                    .filter(|p| {
                        let name = p
                            .file_name()
                            .map(|n| n.to_string_lossy().to_ascii_lowercase())
                            .unwrap_or_default();
                        name.starts_with("test_") && name.ends_with(".ark")
                    })
                    .collect()
            })
            .unwrap_or_default();
        files.sort();
        files
    } else {
        vec![target_path.to_path_buf()]
    };
    if files.is_empty() {
        report_error(&format!("{target}: no test_*.ark files"));
        return 1;
    }
    let (mut passed, mut failed) = (0usize, 0usize);
    for file in &files {
        let (p, f) = run_test_file(file);
        passed += p;
        failed += f;
    }
    println!("ark: {} test(s): {passed} passed, {failed} failed", passed + failed);
    if passed + failed == 0 {
        report_error(&format!("{target}: no Test_* functions found"));
        return 1;
    }
    i32::from(failed > 0)
}

/// Runs one test file; returns (passed, failed). A file that does not load
/// counts as one failure.
fn run_test_file(file: &Path) -> (usize, usize) {
    let shown = file.display().to_string();
    println!("{shown}");
    let abs = absolute_script_path(&shown);
    let loaded = fs::read_to_string(file)
        .map_err(|e| format!("cannot read: {e}"))
        .and_then(|src| ark_script::strip_block_comments(&src))
        .and_then(|src| {
            ark_script::preprocess(&src, &abs).map_err(|e| format!("preprocess error: {e}"))
        })
        .and_then(|pre| parse(&pre.source).map_err(|e| format!("parse error: {e}")));
    let items = match loaded {
        Ok(items) => items,
        Err(e) => {
            println!("  FAIL  (load) {e}");
            return (0, 1);
        }
    };
    let mut functions = Vec::new();
    let mut classes = Vec::new();
    let mut top_level = Vec::new();
    for item in items {
        match item {
            Item::Function(f) => functions.push(f),
            Item::Class(c) => classes.push(c),
            Item::Stmt(s) => top_level.push(s),
            _ => {}
        }
    }
    let tests: Vec<String> = functions
        .iter()
        .map(|f| f.name.clone())
        // `Test_X.Y` is a function written inside `Test_X`.
        .filter(|name| name.to_ascii_lowercase().starts_with("test_") && !name.contains('.'))
        .collect();
    // As in a script on its own: its messages and hotstrings work too.
    ark_win::script_thread::begin();
    let shared = Arc::new(Mutex::new(Interpreter::new()));
    ark_runtime::share(&shared);
    let mut interp = shared.lock().unwrap_or_else(|p| p.into_inner());
    interp.flags = Some(Arc::new(Flags::default()));
    interp.define_functions(functions);
    interp.script_name = abs
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default();
    interp.script_dir = abs
        .parent()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_default();
    interp.script_path = abs.to_string_lossy().to_string();
    // After the paths: a static field may read `A_ScriptFullPath`.
    interp.define_classes(classes);
    interp.starting(true);
    let ran = interp.exec(&top_level);
    interp.starting(false);
    if let Err(e) = ran {
        println!("  FAIL  (setup) {e}{}", interp.error_context());
        return (0, 1);
    }
    let (mut passed, mut failed) = (0, 0);
    for name in tests {
        let _ = interp.error_context();
        match interp.call(&name, Vec::new()) {
            Ok(_) => {
                println!("  ok    {name}");
                passed += 1;
            }
            Err(e) => {
                let context = interp.error_context().replace("
  in:", "
        in:");
                println!("  FAIL  {name}: {}{context}", e.message());
                failed += 1;
            }
        }
    }
    (passed, failed)
}

/// Ruta del script **absoluta**, aunque se haya pasado relativa.
///
/// AHK v2 garantiza que `A_ScriptDir` es un directorio absoluto; aquí se
/// resolvía `Path::new("12_panel.ark").parent()` → `""`, así que
/// `A_ScriptDir . "\inventario.db"` quedaba en `\inventario.db` (raíz de la
/// unidad) y SQLite devolvía `SQLITE_CANTOPEN (14)`. Se resuelve contra el
/// directorio de trabajo actual sin canonicalizar, para no introducir el
/// prefijo `\\?\` de Windows en las rutas que ven los scripts.
fn absolute_script_path(path: &str) -> std::path::PathBuf {
    std::path::absolute(path).unwrap_or_else(|_| path.into())
}

// ---------------------------------------------------------------------------
// Lote C: #Requires y #SingleInstance
// ---------------------------------------------------------------------------

/// The version of AutoHotkey v2 that ARK follows.
const AHK_VERSION: &str = "2.0.33";

/// `#Requires what`: the message of AHK if this is not what the script needs.
fn check_requires(what: &str) -> Result<(), String> {
    let what = what.split(" ;").next().unwrap_or("").trim();
    if what.is_empty() {
        return Err("Parameter #1 required".into());
    }
    let (program, needs) = what.split_once(char::is_whitespace).unwrap_or((what, ""));
    if program.eq_ignore_ascii_case("autohotkey") && version_satisfies(needs) {
        return Ok(());
    }
    let bits = std::mem::size_of::<usize>() * 8;
    let exe = std::env::current_exe().unwrap_or_default();
    Err(format!("This script requires {what}.\n\nCurrent interpreter: AutoHotkey v{AHK_VERSION} {bits}-bit\n{}", exe.display()))
}

/// Whether every word of `>=v2.0 <2.1 64-bit` holds here.
fn version_satisfies(needs: &str) -> bool {
    // `>= 2.0` is one word.
    let joined = needs.replace("= ", "=").replace("> ", ">").replace("< ", "<");
    joined.split_whitespace().all(|word| {
        if let Some(bits) = word.to_ascii_lowercase().strip_suffix("-bit") {
            return bits == (std::mem::size_of::<usize>() * 8).to_string();
        }
        let op = ["<=", ">=", "<", ">", "="].into_iter().find(|op| word.starts_with(op)).unwrap_or("");
        let version = word[op.len()..].trim_start_matches(['v', 'V']);
        let version = if op.is_empty() { version.trim_end_matches('+') } else { version };
        let numbers = version.split(['-', '+']).next().unwrap_or("");
        if numbers.is_empty() || !numbers.split('.').all(|n| n.parse::<u32>().is_ok()) {
            return false;
        }
        let order = ark_runtime::compare_versions(AHK_VERSION, version);
        match op {
            "<" => order < 0,
            "<=" => order <= 0,
            ">" => order > 0,
            "=" => order == 0,
            ">=" => order >= 0,
            // Without one: this one or a later one of the same branch.
            _ => order >= 0 && numbers.split('.').next() == AHK_VERSION.split('.').next(),
        }
    })
}

/// The number a text begins with, as `atoi` reads it.
fn leading_number(text: &str) -> i64 {
    let digits = text.strip_prefix(['-', '+']).unwrap_or(text);
    let len = text.len() - digits.len() + digits.bytes().take_while(u8::is_ascii_digit).count();
    text[..len].parse().unwrap_or(0)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum WarnMode {
    MsgBox,
    StdOut,
    OutputDebug,
    Off,
}

fn single_instance_label(mode: SingleInstanceMode) -> &'static str {
    match mode {
        SingleInstanceMode::Off => "Off",
        SingleInstanceMode::Ignore => "Ignore",
        SingleInstanceMode::Force => "Force",
        SingleInstanceMode::Prompt => "Prompt",
    }
}

/// The title of the main window: other scripts look for it.
fn main_title(script: &Path) -> String {
    format!("{} - AutoHotkey v{AHK_VERSION}", script.display())
}

/// `#SingleInstance`, once the script has loaded: `true` if it may go on. As
/// AHK, the other instance is the one with the same main window. `Reload` tells
/// its process in `ARK_RESTART`.
fn enforce_single_instance(mode: SingleInstanceMode, script: &Path, dialogs_off: bool) -> bool {
    let event_of = |pid: u32| ark_win::wide(&format!("Local\\ARK_QUIT_{pid}"));
    let ask = |text: &str| dialogs_off || ark_win::ask_yes_no(text, &script.file_name().unwrap_or_default().to_string_lossy());
    let restarted = std::env::var("ARK_RESTART").ok().and_then(|p| p.parse::<u32>().ok());
    std::env::remove_var("ARK_RESTART");
    // It says which way it has to end: the first event, or the second.
    let own: Vec<usize> = ["", "R"]
        .iter()
        .map(|kind| {
            let mut name = event_of(std::process::id());
            name.pop();
            name.extend(ark_win::wide(kind));
            unsafe { ark_win::CreateEventW(std::ptr::null_mut(), 0, 0, name.as_ptr()) as usize }
        })
        .collect();
    for (event, end) in own.into_iter().zip([ark_gui::tray::END_SINGLE, ark_gui::tray::END_RELOAD]) {
        std::thread::spawn(move || loop {
            if event == 0 || unsafe { ark_win::WaitForSingleObject(event as ark_win::HANDLE, ark_win::INFINITE) } != ark_win::WAIT_OBJECT_0 {
                return;
            }
            ark_gui::tray::TrayShared::start().push_event(end);
        });
    }
    let other = match (restarted, mode) {
        (Some(pid), _) => Some((pid, std::ptr::null_mut())),
        (_, SingleInstanceMode::Off) => None,
        _ => ark_win::find_main_window(&main_title(script)),
    };
    let Some((pid, hwnd)) = other else { return true };
    match mode {
        _ if restarted.is_some() => {}
        SingleInstanceMode::Ignore => return false,
        SingleInstanceMode::Prompt => {
            // Nobody to ask: both go on.
            if dialogs_off {
                return true;
            }
            if !ask("An older instance of this script is already running.  Replace it with this instance?\nNote: To avoid this message, see #SingleInstance in the help file.") {
                return false;
            }
        }
        _ => {}
    }
    let mut name = event_of(pid);
    name.pop();
    name.extend(ark_win::wide(if restarted.is_some() { "R" } else { "" }));
    unsafe {
        let event = ark_win::OpenEventW(2, 0, name.as_ptr()); // EVENT_MODIFY_STATE
        if !event.is_null() {
            ark_win::SetEvent(event);
            ark_win::CloseHandle(event);
        } else if !hwnd.is_null() {
            ark_win::PostMessageW(hwnd, ark_win::WM_CLOSE, 0, 0);
        }
    }
    let mut since = std::time::Instant::now();
    while ark_win::process_alive(pid) {
        std::thread::sleep(std::time::Duration::from_millis(20));
        if since.elapsed().as_secs() >= 2 {
            if dialogs_off || !ask("Could not close the previous instance of this script.  Keep waiting?") {
                return dialogs_off;
            }
            since = std::time::Instant::now();
        }
    }
    true
}

/// Print to the attached console when there is one; otherwise show a dialog
/// so a double-clicked script does not fail silently.
/// `--check` cannot run `LoadSkin(...)`, so it validates every quoted
/// `....arkskin` path in the script that exists next to it (paths built from
/// variables other than `A_ScriptDir` are not followed).
fn check_skin_literals(source: &str, script: &Path) {
    let dir = script.parent().unwrap_or(Path::new("."));
    let mut seen = std::collections::HashSet::new();
    for literal in source.split('"').skip(1).step_by(2) {
        if !literal.to_ascii_lowercase().ends_with(".arkskin") {
            continue;
        }
        let candidate = Path::new(literal);
        let path = if candidate.is_absolute() {
            candidate.to_path_buf()
        } else {
            dir.join(literal.trim_start_matches(['\\', '/']))
        };
        if !path.is_file() || !seen.insert(path.clone()) {
            continue;
        }
        match fs::read_to_string(&path) {
            Ok(text) => {
                let warnings = ark_gui::Skin::parse_with_warnings(&text).1;
                println!("ark: skin {} ({} warning(s))", path.display(), warnings.len());
                report_ui_warnings(&path.display().to_string(), &warnings);
            }
            Err(e) => eprintln!("ark: warning: cannot read skin {}: {e}", path.display()),
        }
    }
}

/// Unknown `.arkui` properties are skipped, not fatal: say so on stderr, which
/// `--check` and `--console` show.
fn report_ui_warnings(source: &str, warnings: &[String]) {
    for warning in warnings {
        eprintln!("ark: warning: {source}: {warning} (ignored)");
    }
}

/// `#ErrorStdOut` and `/ErrorStdOut`: why a script does not load goes to stderr.
static LOAD_TO_STDERR: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The script does not load: says why, as AHK, and ends.
fn load_error(file: &str, line: usize, message: &str) -> ! {
    let (why, about) = message.split_once("\n  Specifically: ").unwrap_or((message, ""));
    let about_line = if about.is_empty() { String::new() } else { format!("\n     Specifically: {about}") };
    eprintln!("{file} ({line}) : ==> {why}{about_line}");
    if dialog_allowed() && !LOAD_TO_STDERR.load(std::sync::atomic::Ordering::Relaxed) {
        let about = if about.is_empty() { String::new() } else { format!("Text:\t{about}\n") };
        let text = format!("Error: {why}\n\n{about}Line:\t{line}\nFile:\t{file}\n\nThe program will exit.");
        let what = ark_gui::error_box::ErrorBox { title: &file_name(file), text: &text, stack: "", abort: true, go_on: false };
        match ark_gui::error_box::show(std::ptr::null_mut(), &what) {
            ark_gui::error_box::EDIT => _ = std::process::Command::new("notepad.exe").arg(file).spawn(),
            ark_gui::error_box::RELOAD => {
                if let Ok(exe) = std::env::current_exe() {
                    let _ = std::process::Command::new(exe).args(std::env::args_os().skip(1)).spawn();
                }
            }
            _ => {}
        }
    }
    quit(2)
}

/// Whether it is a switch of AutoHotkey, taking note of `/ErrorStdOut`.
fn ahk_switch(switch: &str) -> bool {
    let low = switch.to_ascii_lowercase();
    if low == "/errorstdout" || low.starts_with("/errorstdout=") {
        LOAD_TO_STDERR.store(true, std::sync::atomic::Ordering::Relaxed);
        return true;
    }
    matches!(low.as_str(), "/force" | "/f" | "/restart" | "/r" | "/debug" | "/script" | "/validate" | "/include") || low.starts_with("/cp") || low.starts_with("/debug=")
}

fn file_name(path: &str) -> String {
    Path::new(path).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

/// The name of the script, for the title of the windows of its errors.
static SCRIPT_NAME: std::sync::OnceLock<String> = std::sync::OnceLock::new();

/// An error that nothing catches, or a warning: its window and the answer.
fn report_runtime(report: &ark_runtime::Report) -> ark_runtime::Answer {
    use ark_runtime::Answer;
    eprintln!("{}{}", if report.warning { "" } else { "ark: " }, report.plain);
    if !dialog_allowed() {
        return if report.warning { Answer::Continue } else { Answer::Abort };
    }
    let what = ark_gui::error_box::ErrorBox {
        title: SCRIPT_NAME.get().map_or("AutoRustKey", String::as_str),
        text: &report.text,
        stack: &report.stack,
        abort: !report.warning,
        go_on: report.resumable,
    };
    match ark_gui::error_box::show(std::ptr::null_mut(), &what) {
        ark_gui::error_box::EDIT => Answer::Edit,
        ark_gui::error_box::RELOAD => Answer::Reload,
        ark_gui::error_box::EXIT_APP => Answer::ExitApp,
        ark_gui::error_box::CONTINUE => Answer::Continue,
        _ => Answer::Abort,
    }
}

fn report_error(message: &str) {
    eprintln!("ark: {message}");
    if !dialog_allowed() {
        return;
    }
    let text = ark_win::wide(&format!("AutoRustKey\n\n{message}"));
    let caption = ark_win::wide("AutoRustKey");
    unsafe {
        ark_win::MessageBoxW(std::ptr::null_mut(), text.as_ptr(), caption.as_ptr(), 0x10);
    }
}

/// `--no-dialog` and `ARK_NO_DIALOG=1` turn the modal error box off.
static NO_DIALOG: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn set_no_dialog(on: bool) {
    NO_DIALOG.store(on, std::sync::atomic::Ordering::Relaxed);
    // El runtime abre sus propios diálogos (FileSelect/DirSelect): tiene que
    // enterarse tambien, o `--no-dialog` solo taparia los cuadros de error.
    ark_runtime::set_no_dialog(on);
}

/// A modal error box is only useful for a **human** who launched `ark.exe` by
/// double click: no console to read and nobody waiting on the exit code. As
/// soon as `stderr` is redirected (a pipe or a file — Python, CI, a `.ps1`
/// harness) the box is invisible to the caller and blocks the process forever,
/// which looks exactly like "the parser hangs". Print and exit instead.
fn dialog_allowed() -> bool {
    if NO_DIALOG.load(std::sync::atomic::Ordering::Relaxed) {
        return false;
    }
    if std::env::var_os("ARK_NO_DIALOG").is_some_and(|v| !v.is_empty() && v != "0") {
        return false;
    }
    // `GetFileType` says what the stream really is: `FILE_TYPE_CHAR` is a
    // console (a human can read it), `FILE_TYPE_PIPE`/`FILE_TYPE_DISK` mean
    // the output goes to somebody who will never click the box.
    let handle = unsafe { ark_win::GetStdHandle(ark_win::STD_ERROR_HANDLE) };
    if handle.is_null() || handle == ark_win::INVALID_HANDLE_VALUE {
        // No stream at all: this is the double-click case the box is for.
        return unsafe { ark_win::GetConsoleWindow() }.is_null();
    }
    let kind = unsafe { ark_win::GetFileType(handle) };
    kind == ark_win::FILE_TYPE_CHAR && unsafe { ark_win::GetConsoleWindow() }.is_null()
}

/// `a::b` (a single bare key name as the body) is a remap, not a command.
fn remap_target(body: &[Stmt]) -> Option<(Key, Vec<u16>, Vec<u16>)> {
    if body.len() != 1 {
        return None;
    }
    // AHK takes these two for what they do; the keys are `Enter` and `vk13`.
    let word = |name: &str| ["return", "pause"].iter().any(|w| name.eq_ignore_ascii_case(w));
    match &body[0] {
        Stmt::Call { name, .. } if word(name) => None,
        Stmt::Call { name, args } if args.is_empty() => key_from_name(name).map(|k| (k, Vec::new(), Vec::new())),
        Stmt::Expr(ark_script::Expr::Var(name)) => key_from_name(name).map(|k| (k, Vec::new(), Vec::new())),
        Stmt::Call { name, args } if name == "<remap>" => {
            let Some(Expr::Str(text)) = args.first() else { return None };
            let (mods, key) = ark_hotkey::send::split_modifiers(text);
            // `a::A` is `a` with Shift, and so are the others that need it.
            let shifted = key.chars().next().is_some_and(char::is_uppercase);
            if let Some(k) = key_from_name(key).filter(|_| key.chars().count() > 1 || !shifted) {
                return Some((k, mods, Vec::new()));
            }
            let (k, state) = ark_hotkey::keys::key_that_types(key)?;
            let typed = [(1, 0x10), (2, 0x11), (4, 0x12)].into_iter().filter(|(bit, _)| state & bit != 0).map(|(_, vk)| vk).collect();
            Some((k, mods, typed))
        }
        _ => None,
    }
}

/// Map a `#HotIf` / `#IfWin*` directive to the condition it installs.
/// An expression the hook thread cannot evaluate is added to `hotif`.
fn directive_condition(text: &str, hotif: &mut Vec<Expr>) -> Option<Result<Condition, String>> {
    let lower = text.to_ascii_lowercase();
    let (keyword, rest) = match lower.find(char::is_whitespace) {
        Some(i) => (&lower[..i], text[i..].trim()),
        None => (lower.as_str(), ""),
    };
    match keyword {
        "#hotif" | "#if" => Some(parse_condition(rest).or_else(|_| {
            hotif.push(ark_script::parse_expression(rest)?);
            Ok(Condition::Script {
                index: hotif.len() - 1,
                text: rest.to_string(),
            })
        })),
        "#ifwinactive" => Some(Ok(Condition::WinActive(
            parse_win_target(rest).unwrap_or_else(|_| WinTarget::title("")),
        ))),
        "#ifwinexist" => Some(Ok(Condition::WinExist(
            parse_win_target(rest).unwrap_or_else(|_| WinTarget::title("")),
        ))),
        "#ifwinnotactive" => Some(Ok(Condition::Not(Box::new(Condition::WinActive(
            parse_win_target(rest).unwrap_or_else(|_| WinTarget::title("")),
        ))))),
        "#ifwinnotexist" => Some(Ok(Condition::Not(Box::new(Condition::WinExist(
            parse_win_target(rest).unwrap_or_else(|_| WinTarget::title("")),
        ))))),
        _ => None,
    }
}

fn condition_note(condition: &Condition) -> String {
    match condition {
        Condition::Always => String::new(),
        other => format!("  [if {other}]"),
    }
}

fn register_ark(register: bool) {
    let exe = std::env::current_exe().unwrap_or_default();
    let exe_str = exe.to_string_lossy().to_string();
    if register {
        let _ = std::process::Command::new("reg")
            .args(["add", "HKCU\\Software\\Classes\\AutoRustKeyScript", "/ve", "/d", "AutoRustKey Script", "/f"])
            .status();
        let _ = std::process::Command::new("reg")
            .args(["add", "HKCU\\Software\\Classes\\AutoRustKeyScript\\DefaultIcon", "/ve", "/d", &format!("\"{exe_str}\",0"), "/f"])
            .status();
        let _ = std::process::Command::new("reg")
            .args(["add", "HKCU\\Software\\Classes\\AutoRustKeyScript\\shell\\open\\command", "/ve", "/d", &format!("\"{exe_str}\" \"%1\""), "/f"])
            .status();
        let _ = std::process::Command::new("reg")
            .args(["add", "HKCU\\Software\\Classes\\.ark", "/ve", "/d", "AutoRustKeyScript", "/f"])
            .status();
        println!("ark: asociacion .ark registrada para {exe_str}");
    } else {
        let _ = std::process::Command::new("reg")
            .args(["delete", "HKCU\\Software\\Classes\\.ark", "/f"])
            .status();
        let _ = std::process::Command::new("reg")
            .args(["delete", "HKCU\\Software\\Classes\\AutoRustKeyScript", "/f", "/va"])
            .status();
        println!("ark: asociacion .ark eliminada");
    }
}

/// The message of `do_compile` that is in every ark.exe and in no other program.
const ARK_EXE_MARK: &[u8] = b"cannot read interpreter ";

fn is_ark_exe(exe: &[u8]) -> bool {
    exe.windows(ARK_EXE_MARK.len()).any(|w| w == ARK_EXE_MARK)
}

/// Lote E: compila `src` (un `.ark`/`.ahk`) en un `.exe` autónomo.
///
/// Copia el binario del intérprete (por defecto el `ark.exe` que se está
/// ejecutando; `--bin` lo sobreescribe) y le concatena el script como pie
/// embebido (ver `ark_compile`). En Windows, si se pasa `--icon`, parchea el
/// recurso de icono del ejecutable (equivalente a Ahk2Exe). El resultado corre
/// sin necesidad de `ark.exe` instalado.
fn do_compile(
    src: &str,
    out: &Option<String>,
    icon: &Option<String>,
    bin: &Option<String>,
    arch: &Option<String>,
) {
    // 0) Arquitectura pedida (`--arch`). Sin ella se usa el intérprete actual.
    let wanted = match arch {
        Some(text) => match ark_compile::PeArch::parse(text) {
            Some(a) => Some(a),
            None => {
                report_error(&format!(
                    "unknown architecture '{text}' for --arch (use x86 or x64)"
                ));
                quit(2);
            }
        },
        None => None,
    };

    // 1) Binario del intérprete a copiar.
    //    - `--bin` manda siempre.
    //    - Con `--arch`, se busca el intérprete hermano de esa arquitectura
    //      (`ark-x86.exe` / `ark-x64.exe`) junto al ejecutable actual.
    //    - Sin nada, el propio `ark.exe` que se está ejecutando.
    let current = std::env::current_exe()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_else(|_| "ark.exe".into());
    let bin_path = match (bin, wanted) {
        (Some(b), _) => b.clone(),
        (None, None) => current.clone(),
        (None, Some(w)) => match find_interpreter_for(w, &current) {
            Some(p) => p.to_string_lossy().to_string(),
            None => {
                report_error(&format!(
                    "cannot find a {w} interpreter next to {current}.\n\
                     Build one and place it beside ark.exe as ark-{}.exe:\n\
                     \x20 cargo build --release --target {}\n\
                     \x20 (or pass --bin <path-to-ark.exe>)",
                    w.slug(),
                    if w == ark_compile::PeArch::X86 {
                        "i686-pc-windows-msvc"
                    } else {
                        "x86_64-pc-windows-msvc"
                    }
                ));
                quit(2);
            }
        },
    };
    let interpreter = match fs::read(&bin_path) {
        Ok(b) => b,
        Err(e) => {
            report_error(&format!("cannot read interpreter {bin_path}: {e}"));
            quit(2);
        }
    };
    // Any other `.exe` would take the script and never run it.
    if !is_ark_exe(&interpreter) {
        report_error(&format!("{bin_path} is not an ark.exe: it cannot run the script"));
        quit(2);
    }
    // El `.exe` producido hereda la arquitectura del intérprete: si se pidió una
    // concreta y no coincide, es mejor fallar que entregar el binario erróneo.
    let interp_arch = ark_compile::pe_arch(&interpreter);
    if let Some(w) = wanted {
        match interp_arch {
            Some(a) if a == w => {}
            Some(a) => {
                report_error(&format!(
                    "interpreter {bin_path} is {a}, but --arch asked for {w}"
                ));
                quit(2);
            }
            None => {
                report_error(&format!(
                    "{bin_path} is not a Windows executable: cannot verify its architecture"
                ));
                quit(2);
            }
        }
    }
    // 2) Script fuente (se empaqueta tal cual, codificación UTF-8).
    let script = match fs::read(src) {
        Ok(s) => s,
        Err(e) => {
            report_error(&format!("cannot read {src}: {e}"));
            quit(2);
        }
    };
    let ui = match String::from_utf8(script.clone()) {
        Ok(source) => match ark_ui::script_ui_reference(&source) {
            Ok(Some(reference)) => {
                let ui_path = ark_ui::resolve_script_ui_path(Path::new(src), &reference);
                let bytes = match fs::read(&ui_path) {
                    Ok(bytes) => bytes,
                    Err(e) => {
                        report_error(&format!(
                            "cannot read .arkui file {}: {e}",
                            ui_path.display()
                        ));
                        quit(2);
                    }
                };
                let text = match String::from_utf8(bytes.clone()) {
                    Ok(text) => text,
                    Err(e) => {
                        report_error(&format!(
                            ".arkui file {} is not UTF-8: {e}",
                            ui_path.display()
                        ));
                        quit(2);
                    }
                };
                match ark_ui::Document::parse_lenient(&text) {
                    Ok((_, warnings)) => {
                        report_ui_warnings(&ui_path.display().to_string(), &warnings)
                    }
                    Err(e) => {
                        report_error(&format!("invalid .arkui file {}: {e}", ui_path.display()));
                        quit(2);
                    }
                }
                Some(bytes)
            }
            Ok(None) => None,
            Err(e) => {
                report_error(&format!("{src}: {e}"));
                quit(2);
            }
        },
        Err(e) => {
            report_error(&format!("script {src} is not UTF-8: {e}"));
            quit(2);
        }
    };

    // 3) Ruta de salida: `--out`, o el nombre del script con extensión `.exe`.
    let out_path = out.clone().unwrap_or_else(|| {
        let stem = Path::new(src)
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| "script".into());
        format!("{stem}.exe")
    });
    // 4) Escribir intérprete + pie del script.
    if let Err(e) = fs::write(&out_path, &interpreter) {
        report_error(&format!("cannot write {out_path}: {e}"));
        quit(2);
    }
    #[cfg(windows)]
    if let Some(ico) = icon {
        match fs::read(ico) {
            Ok(ico_bytes) => match ark_win::set_exe_icon(&out_path, &ico_bytes) {
                Ok(()) => println!("ark: icon patched from {ico}"),
                Err(e) => eprintln!("ark: warning: could not set icon: {e}"),
            },
            Err(e) => eprintln!("ark: warning: could not read icon {ico}: {e}"),
        }
    }
    #[cfg(not(windows))]
    let _ = icon;
    let mut out_bytes = match fs::read(&out_path) {
        Ok(bytes) => bytes,
        Err(e) => {
            report_error(&format!("cannot re-read {out_path} after patching: {e}"));
            quit(2);
        }
    };
    let (script, files) = match whole_script(src, script) {
        Ok(found) => found,
        Err(e) => {
            let _ = fs::remove_file(&out_path);
            report_error(&e);
            quit(2);
        }
    };
    out_bytes.extend_from_slice(&ark_compile::pack_with_files(&script, ui.as_deref(), &files));
    if let Err(e) = fs::write(&out_path, &out_bytes) {
        report_error(&format!("cannot write {out_path}: {e}"));
        quit(2);
    }

    println!(
        "ark: compiled {src} -> {out_path} ({}, {} bytes)",
        match interp_arch {
            Some(a) => a.to_string(),
            None => "arquitectura desconocida".into(),
        },
        out_bytes.len()
    );
}

/// The script with what it includes inside, and the files of its `FileInstall`s.
fn whole_script(src: &str, script: Vec<u8>) -> Result<(Vec<u8>, Vec<(String, Vec<u8>)>), String> {
    let path = absolute_script_path(src);
    let text = String::from_utf8_lossy(&script).into_owned();
    let pre = ark_script::preprocess(&ark_script::strip_block_comments(&text)?, &path)
        .map_err(|e| format!("{} ({}): {}", e.file.display(), e.line, e.message))?;
    let folder = path.parent().unwrap_or(Path::new("")).to_path_buf();
    let mut files: Vec<(String, Vec<u8>)> = Vec::new();
    for line in pre.source.lines().filter(|l| l.to_ascii_lowercase().contains("fileinstall")) {
        let Ok(toks) = ark_script::tokenize(line) else { continue };
        for (at, _) in toks.iter().enumerate().filter(|(_, t)| matches!(t, ark_script::Token::Ident(w) if w.eq_ignore_ascii_case("fileinstall"))) {
            let first = toks[at + 1..].iter().find(|t| !matches!(t, ark_script::Token::LParen));
            // As Ahk2Exe: what to carry has to be known now.
            let Some(ark_script::Token::Str(name)) = first else {
                return Err(format!("Error: Invalid \"FileInstall\" syntax found.\n{}", line.trim()));
            };
            if !files.iter().any(|f| f.0.eq_ignore_ascii_case(name)) {
                let data = fs::read(folder.join(name)).map_err(|e| format!("Error opening file to install: {name}: {e}"))?;
                files.push((name.clone(), data));
            }
        }
    }
    if pre.files.len() < 2 {
        return Ok((script, files));
    }
    let mut whole = format!("#SingleInstance {}\n", match pre.single_instance {
        SingleInstanceMode::Off => "Off",
        SingleInstanceMode::Ignore => "Ignore",
        SingleInstanceMode::Force => "Force",
        SingleInstanceMode::Prompt => "Prompt",
    });
    for (requires, _) in &pre.requires {
        whole += &format!("#Requires {requires}\n");
    }
    Ok(((whole + &pre.source).into_bytes(), files))
}

/// Busca un intérprete de la arquitectura pedida junto al ejecutable actual.
///
/// Candidatos, en orden: `ark-<arch>.exe` y el propio `ark.exe`. Se comprueba
/// la cabecera PE de cada uno, así que un `ark.exe` de la arquitectura
/// equivocada se descarta en vez de producir un `.exe` silenciosamente erróneo.
fn find_interpreter_for(arch: ark_compile::PeArch, current_exe: &str) -> Option<std::path::PathBuf> {
    let dir = Path::new(current_exe).parent()?.to_path_buf();
    let candidates = [
        dir.join(format!("ark-{}.exe", arch.slug())),
        dir.join("ark.exe"),
    ];
    candidates
        .into_iter()
        .find(|p| ark_compile::arch_of_file(p) == Some(arch))
}

/// The commit and the build date answer "which source produced this .exe",
/// which is the first thing to check when a behaviour differs between two
/// machines. A trailing `+` means the working tree was dirty when built.
fn version_text() -> String {
    format!(
        "ark {} (AutoRustKey)\ncommit {}\nbuilt  {}\narch   {}",
        env!("CARGO_PKG_VERSION"),
        option_env!("ARK_COMMIT").unwrap_or("no-git"),
        option_env!("ARK_BUILD_DATE").unwrap_or("desconocida"),
        built_arch(),
    )
}

/// Arquitectura con la que se compiló **este** binario. Sirve para distinguir
/// de un vistazo el `ark.exe` de 64 bits del de 32 bits al reportar un fallo.
fn built_arch() -> &'static str {
    if cfg!(target_pointer_width = "64") {
        "x64"
    } else {
        "x86 (32 bits)"
    }
}

/// `A_*` variables implemented by `ark_runtime::Interpreter::builtin_var`.
/// Kept in sync by `tools/test_valores_semantica.ps1` (case `check_avar_conocida`).
const KNOWN_A_VARS: &[&str] = &[
    "a_titlematchmodespeed", "a_controldelay", "a_defaultmousespeed", "a_keydelay", "a_keydelayplay",
    "a_keyduration", "a_keydurationplay", "a_mousedelay", "a_mousedelayplay", "a_sendlevel", "a_windelay",
    "a_sendmode", "a_iscritical", "a_cursor", "a_listlines", "a_eventinfo", "a_iconnumber", "a_iconfile",
    "a_endchar", "a_regview", "a_menumaskkey", "a_maxhotkeysperinterval", "a_hotkeyinterval", "a_hotkeymodifiertimeout",
    "a_allowmainwindow", "a_storecapslockmode",
    "a_lasterror", "a_priorhotkey", "a_priorkey", "a_timesincepriorhotkey", "a_timesincethishotkey",
    "a_arkversion", "a_arkbuild", "a_arkpath", "a_iconhidden",
    "a_ispaused", "a_scripthwnd", "a_timeidle", "a_timeidlekeyboard", "a_timeidlemouse", "a_timeidlephysical",
    "a_tickcount", "a_traymenu", "a_now", "a_nowutc", "a_yyyy", "a_mm", "a_dd",
    "a_hour", "a_min", "a_sec", "a_msec", "a_wday", "a_yday", "a_yweek",
    "a_workingdir", "a_ahkpath", "a_linefile", "a_thishotkey", "a_scriptname",
    "a_scriptdir", "a_scriptfullpath", "a_args", "a_issuspended", "a_suspendexempt",
    "a_index", "a_loopfield", "a_loopfileattrib", "a_loopfiledir", "a_loopfileext",
    "a_loopfilefullpath", "a_loopfilename", "a_loopfilepath", "a_loopfileshortname",
    "a_loopfileshortpath", "a_loopfilesize", "a_loopfilesizekb", "a_loopfilesizemb",
    "a_loopfiletimeaccessed", "a_loopfiletimecreated", "a_loopfiletimemodified",
    "a_loopreadline", "a_loopregkey", "a_loopregname", "a_loopregtype",
    "a_loopregtimemodified",
    "a_thisfunc", "a_linenumber", "a_comspec", "a_appdata", "a_localappdata",
    "a_desktop", "a_mydocuments", "a_temp", "a_osversion", "a_is64bitos",
    "a_screendpi", "a_screenwidth", "a_screenheight", "a_iscompiled",
    "a_ptrsize", "a_computername", "a_username",
    "a_fileencoding", "a_isadmin", "a_iselevated", "a_year", "a_mon", "a_mday",
    "a_windir", "a_programfiles", "a_space", "a_tab", "a_clipboard",
    "a_ddd", "a_dddd", "a_mmm", "a_mmmm", "a_ahkversion", "a_language", "a_initialworkingdir", "a_icontip",
    "a_programs", "a_startup", "a_startmenu", "a_startmenucommon", "a_programscommon", "a_startupcommon",
    "a_desktopcommon", "a_appdatacommon", "a_titlematchmode", "a_detecthiddenwindows", "a_detecthiddentext",
    "a_coordmodemouse", "a_coordmodepixel", "a_coordmodetooltip", "a_coordmodecaret", "a_coordmodemenu",
];

/// Built-in globals that are never "undefined": they resolve to a value (often
/// empty) even without an explicit assignment, so they must not trigger the
/// "read before assignment" warning (E-09).
const USED_GLOBALS: &[&str] = &[
    "clipboardall", "this", "super",
    "true", "false", "a_", "uia",
    // Objeto del runtime que existe cuando el script declara `#ArkUI` (S80-02).
    "arkui",
];

/// Unknown `A_*` names for `--check --strict` (E-09): they silently resolve to
/// `""`. Strings and `;` comments are skipped.
fn unknown_a_vars(source: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for (line_no, line) in source.lines().enumerate() {
        let code = line.split(';').next().unwrap_or("");
        for text in code.split('"').step_by(2) {
            let mut before = None;
            for word in text.split_inclusive(|c: char| !c.is_ascii_alphanumeric() && c != '_') {
                let name = word.trim_end_matches(|c: char| !c.is_ascii_alphanumeric() && c != '_');
                let low = name.to_ascii_lowercase();
                if before != Some('.')
                    && low.starts_with("a_")
                    && !KNOWN_A_VARS.contains(&low.as_str())
                    && seen.insert(low)
                {
                    out.push(format!(
                        "line {}: unknown built-in variable `{name}` (resolves to an empty string at runtime)",
                        line_no + 1
                    ));
                }
                before = word.chars().last();
            }
        }
    }
    out
}

/// Variables that are read but never assigned or declared anywhere in the
/// script, for `--check --strict` (E-09). Functions, classes and built-ins used
/// as values (`SetTimer(F, 50)`) are not variables.
fn undefined_variables(script: &ScriptWalk) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    script
        .reads
        .iter()
        .filter(|(name, _)| {
            let low = name.to_ascii_lowercase();
            !script.known.contains(&low)
                && !script.vars.contains(&low)
                && !low.starts_with("a_")
                && !USED_GLOBALS.contains(&low.as_str())
                && !ark_runtime::is_builtin_function(&low)
                && seen.insert(low)
        })
        .map(|(name, line)| {
            format!("line {line}: variable `{name}` is read but never assigned or declared (undefined at runtime)")
        })
        .collect()
}

/// Calls and variables of the whole script, for the static checks.
#[derive(Default)]
struct ScriptWalk {
    calls: Vec<(String, String)>,
    vars: std::collections::HashSet<String>,
    /// Functions and classes of the script.
    known: std::collections::HashSet<String>,
    /// Variables read, with the line.
    reads: Vec<(String, usize)>,
    line: usize,
}

impl ScriptWalk {
    fn expr(&mut self, e: &Expr, ctx: &str) {
        match e {
            Expr::Number(_) | Expr::Int(_) | Expr::Str(_) | Expr::Omitted | Expr::Closure { .. } => {}
            Expr::Var(name) => self.reads.push((name.clone(), self.line)),
            // `&x` is an output parameter: the call assigns it.
            Expr::Ref(name) => {
                self.vars.insert(name.to_ascii_lowercase());
            }
            Expr::Call(name, _) if name.eq_ignore_ascii_case("isset") => {}
            Expr::Call(name, args) => {
                self.calls.push((name.clone(), ctx.to_string()));
                args.iter().for_each(|a| self.expr(a, ctx));
            }
            Expr::Binary(op, a, b) if op == "is" && matches!(**b, Expr::Var(_)) => self.expr(a, ctx),
            Expr::Binary(op, a, b) if op == ":=" && matches!(**a, Expr::Var(_)) => {
                if let Expr::Var(name) = &**a {
                    self.vars.insert(name.to_ascii_lowercase());
                }
                self.expr(b, ctx);
            }
            Expr::Index(a, b) | Expr::PropDyn(a, b) | Expr::Binary(_, a, b) => {
                self.expr(a, ctx);
                self.expr(b, ctx);
            }
            Expr::Prop(a, _) | Expr::DynVar(a) | Expr::Unary(_, a) | Expr::Spread(a) => {
                self.expr(a, ctx)
            }
            Expr::MethodCall(t, _, args) => {
                self.expr(t, ctx);
                args.iter().for_each(|a| self.expr(a, ctx));
            }
            Expr::Ternary(a, b, c) => {
                self.expr(a, ctx);
                self.expr(b, ctx);
                self.expr(c, ctx);
            }
            Expr::Object(pairs) => pairs.iter().for_each(|(_, v)| self.expr(v, ctx)),
            Expr::Lambda { params, body, .. } => {
                self.vars.extend(params.iter().map(|p| p.name.to_ascii_lowercase()));
                self.expr(body, ctx);
            }
        }
    }
    fn block(&mut self, b: &[Stmt], ctx: &str) {
        b.iter().for_each(|s| self.stmt(s, ctx));
    }
    fn stmt(&mut self, s: &Stmt, ctx: &str) {
        match s {
            Stmt::Call { name, args } => {
                self.calls.push((name.clone(), ctx.to_string()));
                args.iter().for_each(|a| self.expr(a, ctx));
            }
            Stmt::Assign { target, value } => {
                match target {
                    AssignTarget::Var(v) => {
                        self.vars.insert(v.to_ascii_lowercase());
                    }
                    AssignTarget::Index(a, b) | AssignTarget::PropDyn(a, b) => {
                        self.expr(a, ctx);
                        self.expr(b, ctx);
                    }
                    AssignTarget::Prop(a, _) | AssignTarget::DynVar(a) => self.expr(a, ctx),
                }
                self.expr(value, ctx);
            }
            Stmt::Expr(e) | Stmt::Return(Some(e)) | Stmt::Throw(Some(e)) | Stmt::Goto(e) => self.expr(e, ctx),
            Stmt::Return(None)
            | Stmt::Throw(None)
            | Stmt::Break(_)
            | Stmt::Continue(_) => {}
            Stmt::Function(f) => self.function(f),
            Stmt::Line(n) => self.line = *n,
            Stmt::Block(b) | Stmt::Label(_, b) => self.block(b, ctx),
            Stmt::LoopRan => {}
            Stmt::LoopElse(looped, b) => {
                self.block(std::slice::from_ref(&**looped), ctx);
                self.block(b, ctx);
            }
            Stmt::If { cond, then_body, else_body } => {
                self.expr(cond, ctx);
                self.block(then_body, ctx);
                self.block(else_body, ctx);
            }
            Stmt::While { cond, body } | Stmt::Until { cond, body } => {
                self.expr(cond, ctx);
                self.block(body, ctx);
            }
            Stmt::Loop { count, body } => {
                if let Some(c) = count {
                    self.expr(c, ctx);
                }
                self.block(body, ctx);
            }
            Stmt::LoopParse { input, delims, omit, body } => {
                self.expr(input, ctx);
                for e in [delims, omit].into_iter().flatten() {
                    self.expr(e, ctx);
                }
                self.block(body, ctx);
            }
            Stmt::LoopFiles { pattern, mode, body }
            | Stmt::LoopRead { input: pattern, output: mode, body }
            | Stmt::LoopReg { key: pattern, mode, body } => {
                self.expr(pattern, ctx);
                if let Some(m) = mode {
                    self.expr(m, ctx);
                }
                self.block(body, ctx);
            }
            Stmt::GlobalDecl(list) | Stmt::StaticDecl(list) | Stmt::LocalDecl(list) => {
                for (name, init) in list {
                    self.vars.insert(name.to_ascii_lowercase());
                    if let Some(e) = init {
                        self.expr(e, ctx);
                    }
                }
            }
            Stmt::ForEach { vars, iterable, body } => {
                self.vars.extend(vars.iter().map(|k| k.to_ascii_lowercase()));
                self.expr(iterable, ctx);
                self.block(body, ctx);
            }
            Stmt::Try { body, catches, else_body, finally_body } => {
                self.block(body, ctx);
                if let Some(e) = else_body {
                    self.block(e, ctx);
                }
                for c in catches {
                    self.vars.extend(c.var.iter().map(|v| v.to_ascii_lowercase()));
                    self.block(&c.body, ctx);
                }
                if let Some(f) = finally_body {
                    self.block(f, ctx);
                }
            }
        }
    }
    fn function(&mut self, f: &Function) {
        self.line = f.line;
        self.vars.extend(f.params.iter().map(|p| p.name.to_ascii_lowercase()));
        for p in &f.params {
            if let Some(d) = &p.default {
                self.expr(d, &f.name);
            }
        }
        self.block(&f.body, &f.name);
    }
}

fn walk_script(
    functions: &[Function],
    classes: &[ark_script::ClassDef],
    top_level: &[Stmt],
    hotkey_bodies: &[Vec<Stmt>],
) -> ScriptWalk {
    let mut w = ScriptWalk::default();
    for f in functions {
        w.known.insert(f.name.to_ascii_lowercase());
        w.function(f);
    }
    for c in classes {
        w.known.insert(c.name.to_ascii_lowercase());
        for m in &c.methods {
            w.function(&m.func);
        }
        for f in &c.fields {
            w.expr(&f.value, &c.name);
        }
    }
    w.block(top_level, "top level");
    for b in hotkey_bodies {
        w.block(b, "hotkey");
    }
    w
}

/// S80-02: llamadas `Nombre(...)` que no resuelven a una función del script,
/// una clase, un builtin ni una variable (que podría guardar una función).
/// Devuelve un mensaje por llamada distinta, con la función donde aparece.
fn unresolved_calls(w: &ScriptWalk) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for (name, ctx) in &w.calls {
        let low = name.to_ascii_lowercase();
        if w.known.contains(&low)
            || w.vars.contains(&low)
            || ark_runtime::is_builtin_function(&low)
            || !seen.insert(low)
        {
            continue;
        }
        out.push(format!("{ctx}: call to unknown function `{name}`"));
    }
    out
}

fn print_help() {
    println!("ark — AutoRustKey (AutoHotkey-compatible runtime, work in progress)\n");
    println!("usage: ark [options] <script.ahk|script.ark> [script args...]\n");
    println!("  script args    extra positional arguments, exposed as A_Args");
    println!("  --check        parse, list hotkeys/hotstrings, flag calls to unknown functions, exit");
    println!("  --test <path>  run the Test_* functions of a script, or of each test_*.ark");
    println!("                 in a folder; exit 1 if any fails (Assert, AssertEq)");
    println!("  --compat       print the AHK v2 compatibility table (Markdown)");
    println!("  --trace        log GUI events, timers and hotkeys to <script>.trace.log");
    println!("  --console      keep the console window visible (debug)");
    println!("  --no-dialog    never open a modal error box (stderr only)");
    println!("  --strict       warn about undefined variables and missing A_* names");
    println!("  --strict-error like --strict, but --check exits 1 on any warning");
    println!("  -v, --version  print the version and exit");
    println!("  --register     associate .ark files with ark.exe (current user)");
    println!("  --unregister   remove the .ark file association");
    println!("  --compile S    build a standalone .exe from script S (Ahk2Exe equivalent)");
    println!("  --out F        output path for --compile (default: <script>.exe)");
    println!("  --icon F.ico   set the .exe icon for --compile (Windows)");
    println!("  --bin EXE      interpreter to embed for --compile (default: ark.exe)");
    println!("  --arch A       target architecture for --compile: x86 (Win32) or x64");
    println!("                 (looks for ark-<arch>.exe next to ark.exe)");
}

#[cfg(test)]
mod tests {
    use super::{
        absolute_script_path, check_requires, do_compile, find_interpreter_for,
        undefined_variables, unknown_a_vars, unresolved_calls, version_text, walk_script,
    };
    use ark_compile::{Bundle, PeArch};

    /// S80-02: una llamada a una función inexistente se detecta sin ejecutar;
    /// funciones propias, builtins, clases y variables con `Func` no.
    #[test]
    fn known_directives_are_the_handled_ones() {
        // A directive is handled when its lowercase name appears as a string
        // literal in the code that consumes directives, besides its own entry
        // in `KNOWN_DIRECTIVES`.
        let src = concat!(
            include_str!("main.rs"),
            include_str!("../../ark-script/src/preprocess.rs")
        );
        let consumer = |d: &str| {
            let low = d.to_ascii_lowercase();
            let listed = usize::from(super::KNOWN_DIRECTIVES.contains(&low.as_str()));
            src.matches(&format!("\"{low}\"")).count() > listed
        };
        for d in super::ahk_v2::DIRECTIVES {
            assert_eq!(
                super::directive_is_known(d),
                consumer(d),
                "{d}: KNOWN_DIRECTIVES does not match the code that handles it"
            );
        }
        assert!(super::directive_is_known("#HotIf WinActive(\"x\")"));
        assert!(!super::directive_is_known("#NoEnv"));
        assert!(super::load_dll_directive("version.dll ; c").is_ok());
        assert!(super::load_dll_directive("*i no_existe_ark.dll").is_ok());
        assert!(super::load_dll_directive("no_existe_ark.dll").is_err());
    }

    #[test]
    fn compat_doc_is_up_to_date() {
        let doc = include_str!("../../../docs/AHK_V2_COMPATIBILITY.md").replace("\r\n", "\n");
        assert!(
            doc == super::compat_markdown(),
            "docs/AHK_V2_COMPATIBILITY.md is stale: ark --compat > docs\\AHK_V2_COMPATIBILITY.md"
        );
    }

    #[test]
    fn strict_knows_every_variable_the_runtime_resolves() {
        let interp = ark_runtime::Interpreter::new();
        let missing: Vec<&str> = super::ahk_v2::VARIABLES
            .iter()
            .map(|v| v.to_ascii_lowercase())
            .filter(|v| interp.has_builtin_var(v) && !super::KNOWN_A_VARS.contains(&v.as_str()))
            .map(|v| super::ahk_v2::VARIABLES.iter().find(|a| a.eq_ignore_ascii_case(&v)).copied().unwrap())
            .collect();
        assert!(missing.is_empty(), "add to KNOWN_A_VARS: {missing:?}");
    }

    #[test]
    fn test_runner_passes_the_shipped_language_tests() {
        let file = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/tests/test_lenguaje.ark");
        assert_eq!(super::run_test_file(&file), (12, 0));
        assert_eq!(super::run_test_file(&file.with_file_name("test_ahkv2.ark")), (21, 0));
    }

    fn walk(src: &str) -> super::ScriptWalk {
        let (mut functions, mut classes, mut top, mut bodies) = (vec![], vec![], vec![], vec![]);
        for item in ark_script::parse(src).unwrap() {
            match item {
                ark_script::Item::Function(f) => functions.push(f),
                ark_script::Item::Class(c) => classes.push(c),
                ark_script::Item::Stmt(s) => top.push(s),
                ark_script::Item::Hotkey { body, .. } => bodies.push(body),
                _ => {}
            }
        }
        walk_script(&functions, &classes, &top, &bodies)
    }

    #[test]
    fn strict_only_reports_variables_nobody_assigns() {
        let found = undefined_variables(&walk("SetTimer(Tic, 50)
Tic() {
    n := 1
    Loop Files \"*.txt\" {
        n += 1
    }
    try {
        WinGetPos(&x, &y)
    } catch as e {
        MsgBox(e.Message . x . y . n)
    }
    h := (a, b) => a + b + n
    MsgBox(sinvalor . Max(m := 4, 2) . m)
}
#HotIf WinActive(\"x\")
Esc::ExitApp
"));
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(found[0].starts_with("line 13: variable `sinvalor`"), "{found:?}");
    }

    #[test]
    fn check_reports_calls_to_unknown_functions() {
        let src = "Cargar40()
Llenar(c, e) {
    Cargar40()
    MsgBox(\"x\")
}
                   f := () => 1
f()
class K {
}
k := K()
Llenar(1, 2)
";
        let found = unresolved_calls(&walk(src));
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(found[0].contains("Cargar40"), "{found:?}");
    }

    #[test]
    fn strict_knows_arkui() {
        assert!(undefined_variables(&walk("ArkUI.LoadSkin(\"x\")
l := ArkUI[\"a\"]
")).is_empty());
    }

    /// PE mínimo con el campo `Machine` pedido, suficiente para `pe_arch`.
    fn fake_pe(machine: u16) -> Vec<u8> {
        let mut v = vec![0u8; 0x80];
        v[0] = b'M';
        v[1] = b'Z';
        let lfanew: u32 = 0x40;
        v[0x3C..0x40].copy_from_slice(&lfanew.to_le_bytes());
        v[0x40..0x44].copy_from_slice(b"PE\x00\x00");
        v[0x44..0x46].copy_from_slice(&machine.to_le_bytes());
        v
    }

    #[test]
    fn requires_accepts_v2_and_rejects_what_ark_cannot_emulate() {
        let ok = vec![
            "AutoHotkey v2.0".to_string(),
            "AutoHotkey >=v2.0.2".to_string(),
            "AutoHotkey v2.0.31".to_string(),
            format!(
                "AutoHotkey v2.0+ {}-bit",
                std::mem::size_of::<usize>() * 8
            ),
            "AutoHotkey v2.0-beta.1".to_string(),
        ];
        for good in &ok {
            assert!(check_requires(good).is_ok(), "{:?}", check_requires(good));
        }
        for bad in ["AutoHotkey v1.1", "AutoHotkey >v2.1", "AutoHotkey v3.0"] {
            assert!(check_requires(bad).is_err(), "{bad}");
        }
        assert!(check_requires("Windows 10").is_err());
    }

    /// `--version` must identify the exact source that produced the binary.
    /// Without the commit, an installed build and a repo can drift apart and
    /// nobody notices until a bug cannot be reproduced.
    #[test]
    fn version_names_the_commit_and_the_build_date() {
        let text = version_text();
        assert!(text.contains(env!("CARGO_PKG_VERSION")), "{text}");
        assert!(text.contains("commit "), "{text}");
        assert!(text.contains("built  "), "{text}");
        assert!(text.contains("arch   "), "{text}");
        let commit = text
            .lines()
            .find_map(|l| l.strip_prefix("commit "))
            .unwrap_or_default();
        assert!(!commit.is_empty(), "{text}");
    }

    /// `A_ARKVersion` is an ARK built-in: `--strict` must not report it as an
    /// unknown `A_*` variable, but a genuinely unknown one is still flagged.
    #[test]
    fn strict_accepts_a_arkversion_but_flags_unknown_a_vars() {
        let warnings = unknown_a_vars("v := A_ARKVersion\nw := A_ArkVersion\n");
        assert!(warnings.is_empty(), "{warnings:?}");
        let warnings = unknown_a_vars("v := A_VersionInventada\n");
        assert_eq!(warnings.len(), 1, "{warnings:?}");
        assert!(warnings[0].contains("A_VersionInventada"), "{warnings:?}");
    }

    /// `--compile` must embed the script so the produced `.exe` is self-contained:
    /// reading it back and unpacking the footer yields the original source.
    #[test]
    fn compile_embeds_the_script_into_a_standalone_exe() {
        let tmp = std::env::temp_dir();
        let bin = tmp.join("ark_fake_interp_for_test.exe");
        assert!(!super::is_ark_exe(b"MZ\x90\x00any other program"));
        std::fs::write(&bin, [b"MZ\x90\x00fake-interpreter-bytes", super::ARK_EXE_MARK].concat()).unwrap();
        let script = tmp.join("demo_compile_test.ark");
        let src = "#SingleInstance Force\nMsgBox 'compiled ok'\n";
        std::fs::write(&script, src).unwrap();
        let out = tmp.join("demo_compile_test_out.exe");
        let _ = std::fs::remove_file(&out);
        do_compile(
            &script.to_string_lossy().to_string(),
            &Some(out.to_string_lossy().to_string()),
            &None,
            &Some(bin.to_string_lossy().to_string()),
            &None,
        );
        let produced = std::fs::read(&out).expect("el .exe debe escribirse");
        // El intérprete ficticio va delante y el pie (con el script) al final.
        assert!(produced.starts_with(b"MZ\x90\x00fake-interpreter-bytes"));
        let bundle = Bundle::unpack(&produced).expect("debe contener el script embebido");
        assert_eq!(bundle.script, src.as_bytes());
        let _ = std::fs::remove_file(&bin);
        let _ = std::fs::remove_file(&script);
        let _ = std::fs::remove_file(&out);
    }

    /// `--arch` no adivina: comprueba la cabecera PE del intérprete hermano.
    #[test]
    fn find_interpreter_for_picks_only_a_matching_architecture() {
        let dir = std::env::temp_dir().join("ark_arch_lookup_test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let x64 = dir.join("ark.exe");
        let x86 = dir.join("ark-x86.exe");
        std::fs::write(&x64, fake_pe(0x8664)).unwrap();
        std::fs::write(&x86, fake_pe(0x014c)).unwrap();
        let current = x64.to_string_lossy().to_string();

        assert_eq!(find_interpreter_for(PeArch::X86, &current), Some(x86.clone()));
        assert_eq!(find_interpreter_for(PeArch::X64, &current), Some(x64.clone()));
        assert_eq!(find_interpreter_for(PeArch::Arm64, &current), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// El `.exe` compilado con `--arch x86` debe ser PE32 (machine 0x014c).
    #[test]
    fn compile_with_arch_produces_a_pe_of_that_architecture() {
        let tmp = std::env::temp_dir();
        let bin = tmp.join("ark_fake_x86_interp_for_test.exe");
        std::fs::write(&bin, [&fake_pe(0x014c), super::ARK_EXE_MARK].concat()).unwrap();
        let script = tmp.join("demo_arch_test.ark");
        std::fs::write(&script, "MsgBox 'x86'\n").unwrap();
        let out = tmp.join("demo_arch_test_out.exe");
        let _ = std::fs::remove_file(&out);
        do_compile(
            &script.to_string_lossy().to_string(),
            &Some(out.to_string_lossy().to_string()),
            &None,
            &Some(bin.to_string_lossy().to_string()),
            &Some("x86".into()),
        );
        let produced = std::fs::read(&out).expect("el .exe debe escribirse");
        assert_eq!(ark_compile::pe_arch(&produced), Some(PeArch::X86));
        assert!(Bundle::unpack(&produced).is_some(), "sigue llevando el script");
        let _ = std::fs::remove_file(&bin);
        let _ = std::fs::remove_file(&script);
        let _ = std::fs::remove_file(&out);
    }

    #[test]
    fn script_dir_is_absolute_even_for_relative_paths() {
        // Ruta absoluta: se respeta tal cual.
        let abs = absolute_script_path("C:\\temp\\demo\\12_panel.ark");
        assert_eq!(abs, std::path::PathBuf::from("C:\\temp\\demo\\12_panel.ark"));
        assert_eq!(
            abs.parent().unwrap(),
            std::path::Path::new("C:\\temp\\demo")
        );

        // Ruta relativa: el padre debe ser absoluto (antes era `""`, y
        // `A_ScriptDir . "\x.db"` acababa en la raíz de la unidad).
        let rel = absolute_script_path("12_panel.ark");
        assert!(rel.is_absolute(), "se esperaba ruta absoluta, fue {rel:?}");
        let dir = rel.parent().expect("debe tener padre");
        assert!(dir.is_absolute(), "el directorio debe ser absoluto: {dir:?}");
        assert_eq!(dir, std::env::current_dir().unwrap());
    }
}
