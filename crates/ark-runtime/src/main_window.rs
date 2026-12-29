//! The main window of the script: `ListLines`, `ListVars`, `ListHotkeys` and
//! `KeyHistory`, its menu and what the icon of the tray has as standard.

use ark_win::Utf16;
use super::*;
use ark_gui::tray;

const LINE: &str = "--------------------------------------------------\r\n";

/// A variable as the window shows it.
fn describe_var(name: &str, value: &Value, capacity: usize) -> String {
    let at = |p: usize| format!("{{address: 0x{p:X}}}");
    match value {
        Value::Num(_) | Value::Int(_) | Value::Bool(_) => format!("{name}: {}\r\n", value.as_text()),
        Value::Str(text) => {
            let len = text.utf16().count();
            let shown: String = text.chars().take(60).collect();
            let more = if len > 60 { "..." } else { "" };
            format!("{name}[{len} of {}]: {}{more}\r\n", capacity.max(len), if shown.is_empty() { " " } else { &shown })
        }
        Value::Null => String::new(),
        Value::Cell(cell) => match &*lock(cell) {
            Some(value) => describe_var(name, value, capacity),
            None => String::new(),
        },
        other => {
            let address = match other {
                Value::Object(o) => Arc::as_ptr(o) as *const u8 as usize,
                Value::Array(a) => Arc::as_ptr(a) as *const u8 as usize,
                Value::Map(m) => Arc::as_ptr(m) as *const u8 as usize,
                Value::Error(e) => Arc::as_ptr(e) as *const u8 as usize,
                _ => 0,
            };
            format!("{name}: {} object {}\r\n", describe(other), at(address))
        }
    }
}

impl Interpreter {
    /// `ListLines` keeps the last 400 lines.
    pub(super) fn log_line(&mut self, line: usize) {
        const MOST: usize = 400;
        if self.ran_lines.len() == MOST {
            self.ran_lines.pop_front();
        }
        self.ran_lines.push_back((line as u32, unsafe { ark_win::GetTickCount() }));
    }

    fn lines_text(&self) -> String {
        let mut out = String::from(
            "Script lines most recently executed (oldest first).  Press [F5] to refresh.  The seconds elapsed between a line and the one after it is in parentheses to the right (if not 0).  The bottommost line's elapsed time is the number of seconds since it executed.\r\n",
        );
        let mut file = String::new();
        let now = unsafe { ark_win::GetTickCount() };
        for (i, (line, at)) in self.ran_lines.iter().enumerate() {
            let code = (*line as usize).checked_sub(1).and_then(|i| self.source.get(i)).map_or("", |l| l.trim());
            let (from, number) = self.origin(*line as usize);
            if from != file {
                out += &format!("\r\n---- {from}\r\n");
                file = from;
            }
            let next = self.ran_lines.get(i + 1).map_or(now, |n| n.1);
            let elapsed = next.wrapping_sub(*at) as f64 / 1000.0;
            out += &format!("{number:03}: {code}");
            if elapsed >= 0.01 {
                out += &format!(" ({elapsed:.2})");
            }
            out += "\r\n";
        }
        out + "\r\nPress [F5] to refresh."
    }

    fn vars_text(&self) -> String {
        // The names as the script writes them.
        let mut written: HashMap<String, &str> = HashMap::new();
        for line in &self.source {
            for word in line.split(|c: char| !c.is_alphanumeric() && c != '_').filter(|w| !w.is_empty()) {
                written.entry(word.to_ascii_lowercase()).or_insert(word);
            }
        }
        let list = |vars: Vec<(&String, &Value)>| {
            let mut vars = vars;
            vars.sort_by(|a, b| a.0.cmp(b.0));
            let mut out = String::new();
            for (name, value) in vars {
                let shown = written.get(name).copied().unwrap_or(name);
                let room = match value {
                    Value::Cell(cell) => self.str_capacities.get(&(Arc::as_ptr(cell) as usize)).map_or(0, |c| c.1),
                    _ => 0,
                };
                out += &describe_var(shown, value, room);
            }
            out
        };
        let mut out = String::new();
        if let (Some(function), Some(scope)) = (self.func_stack.last(), self.scopes.last()) {
            out += &format!("Local Variables for {function}()\r\n{LINE}{}\r\n\r\n", list(scope.iter().filter(|(n, _)| !self.decls.last().is_some_and(|d| d.statics.contains_key(*n))).collect()));
            let statics: Vec<_> = self.decls.last().into_iter().flat_map(|d| &d.statics).filter_map(|(n, key)| Some((n, self.statics.get(key)?))).collect();
            if !statics.is_empty() {
                out += &format!("Static Variables for {function}()\r\n{LINE}{}\r\n\r\n", list(statics));
            }
        }
        let args = ("A_Args".to_string(), self.builtin_var("A_Args"));
        let globals: Vec<_> = self.globals.iter().filter(|(n, _)| !n.starts_with("__") && !n.starts_with("a_")).collect();
        out + &format!("Global Variables (alphabetical)\r\n{LINE}{}{}", describe_var(&args.0, &args.1, 0), list(globals))
    }

    fn hotkeys_text(&self) -> String {
        let mut out = String::from("Type\tOff?\tLevel\tRunning\tName\r\n-------------------------------------------------------------------\r\n");
        let Some(flags) = &self.flags else { return out };
        let suspended = flags.suspended.load(Ordering::Relaxed);
        for (kind, off, name) in flags.list_hotkeys() {
            let off = if off { "OFF" } else if suspended { "SUSP" } else { "" };
            out += &format!("{kind}\t{off}\t\t\t{name}\r\n");
        }
        out
    }

    fn keys_text(&self) -> String {
        let down = |vk: i32| unsafe { ark_win::GetAsyncKeyState(vk) } < 0;
        let mods: String = [(0xA2, "LCtrl "), (0xA3, "RCtrl "), (0xA0, "LShift "), (0xA1, "RShift "), (0xA4, "LAlt "), (0xA5, "RAlt "), (0x5B, "LWin "), (0x5C, "RWin ")]
            .iter()
            .filter(|(vk, _)| down(*vk))
            .map(|(_, name)| *name)
            .collect();
        let front = ark_win::window_text(unsafe { ark_win::GetForegroundWindow() });
        let on: Vec<_> = self.timers.iter().filter(|t| t.enabled).map(|t| t.name.as_str()).collect();
        let threads = self.thread_depth.max(1);
        let mut out = format!(
            "Window: {front}\r\nKeybd hook: yes\r\nMouse hook: yes\r\nEnabled Timers: {} of {} ({})\r\nInterrupted threads: {}\r\nPaused threads: {} of {threads} (0 layers)\r\nModifiers (GetKeyState() now) = {mods}\r\nModifiers (Hook's Logical) = {mods}\r\nModifiers (Hook's Physical) = {mods}\r\nPrefix key is down: no\r\n\r\nNOTE: To disable the key history shown below, call KeyHistory(0).  The same method can be used to change the size of the history buffer.  For example: KeyHistory 100  (Default is 40, Max is 500)\r\n\r\nThe oldest are listed first.  VK=Virtual Key, SC=Scan Code, Elapsed=Seconds since the previous event.  Types: h=Hook Hotkey, s=Suppressed (blocked), i=Ignored because it was generated by an AHK script, a=Artificial, #=Disabled via #HotIf, U=Unicode character (SendInput).\r\n\r\nVK  SC\tType\tUp/Dn\tElapsed\tKey\t\tWindow\r\n-------------------------------------------------------------------------------------------------------------",
            on.len(),
            self.timers.len(),
            on.join(" "),
            threads - 1,
            self.paused as u8,
        );
        for k in ark_hotkey::hook::key_history() {
            let name = ark_hotkey::keys::key_name(k.vk, k.sc);
            let way = if k.up { 'u' } else { 'd' };
            out += &format!("\r\n{:02X}  {:03X}\t{}\t{way}\t{:.2}\t{name:<15}\t{}", k.vk, k.sc, k.kind, k.seconds, k.window);
        }
        out + "\r\nPress [F5] to refresh."
    }

    /// The main window with one of its lists, as the menu `View` numbers them.
    pub(super) fn show_main_window(&mut self, view: u32) {
        let text = match view {
            65407 => self.vars_text(),
            65408 => self.hotkeys_text(),
            65409 => self.keys_text(),
            _ => self.lines_text(),
        };
        self.main_view = view;
        self.tray().show_text(&text, matches!(view, 65406 | 65409));
    }

    /// What the script uses to edit itself: the program of `edit`, or Notepad.
    pub(super) fn edit_script(&mut self) -> Result<Value, Thrown> {
        if shell_execute_verb(&self.script_path, "", "", Some("edit"), 1).is_err() {
            start_program(&format!("notepad.exe \"{}\"", self.script_path), "", 1)?;
        }
        Ok(Value::Str(String::new()))
    }

    /// An item of the standard menus, or that the script must end.
    pub(super) fn standard_command(&mut self, id: u32) -> Option<Result<Value, Thrown>> {
        let exe_dir = std::env::current_exe().ok().and_then(|e| Some(e.parent()?.to_path_buf())).unwrap_or_default();
        Some(match id {
            tray::TRAY_OPEN => {
                self.show_main_window(if self.main_view == 0 { tray::VIEW_LINES } else { self.main_view });
                Ok(Value::Null)
            }
            65406..=65409 => {
                self.show_main_window(id);
                Ok(Value::Null)
            }
            tray::VIEW_REFRESH => {
                self.show_main_window(if self.main_view == 0 { tray::VIEW_LINES } else { self.main_view });
                Ok(Value::Null)
            }
            tray::TRAY_HELP | 65411 => start_program("https://www.autohotkey.com/docs/v2/", "", 1).map(|_| Value::Null),
            65412 => start_program("https://www.autohotkey.com/", "", 1).map(|_| Value::Null),
            tray::TRAY_SPY | 65402 => {
                let spy = exe_dir.join("WindowSpy.ark");
                let exe = std::env::current_exe().unwrap_or_default();
                start_program(&format!("\"{}\" \"{}\"", exe.display(), spy.display()), "", 1).map(|_| Value::Null)
            }
            tray::TRAY_RELOAD | 65400 => self.call_builtin("reload", vec![]),
            tray::TRAY_EDIT | 65401 => self.edit_script(),
            tray::TRAY_SUSPEND | 65404 => self.call_builtin("suspend", vec![Value::Int(-1)]),
            tray::TRAY_PAUSE | 65403 => self.call_builtin("pause", vec![Value::Int(-1)]),
            tray::TRAY_EXIT | 65405 => self.end_script("Menu"),
            tray::END_CLOSE => self.end_script("Close"),
            tray::END_SINGLE => self.end_script("Single"),
            tray::END_RELOAD => self.end_script("Reload"),
            tray::END_LOGOFF => self.end_script("Logoff"),
            tray::END_SHUTDOWN => self.end_script("Shutdown"),
            _ => return None,
        })
    }

    /// Ends the script unless an `OnExit` function says no.
    fn end_script(&mut self, reason: &str) -> Result<Value, Thrown> {
        if !self.run_exit_callbacks(reason, 0) {
            tray::remove_on_exit();
            ark_win::com::release_all();
            std::process::exit(0);
        }
        Ok(Value::Null)
    }
}
