//! `UIA`: manejar los controles de otros programas por nombre y tipo. Mismos
//! nombres que la librería UIA-v2 de Descolada para AHK v2, en su parte común.

use super::*;
use ark_win::com::{ComError, ComValue};
use ark_win::uia::{self, Element, TYPES};
use std::time::{Duration, Instant};

const CLASS: &str = "UIAElement";

fn value(e: Element) -> Value {
    let mut o = ObjectValue::new(CLASS);
    o.uia = Some(e);
    Value::Object(Arc::new(o))
}

fn uia_error(what: &str, e: ComError) -> Thrown {
    if e.code == 0 {
        return Thrown::from(Value::error("TargetError", format!("{what}: {}", e.message)));
    }
    Thrown::from(Value::error("OSError", format!("{what}: {} (0x{:08X})", e.message, e.code as u32)))
}

fn not_found() -> Thrown {
    Thrown::from(Value::error("TargetError", "An element matching the condition was not found"))
}

fn text(v: Result<ComValue, ComError>) -> String {
    match v {
        Ok(ComValue::Str(s)) => s,
        Ok(ComValue::Num(n)) => Value::num(n).as_text(),
        _ => String::new(),
    }
}

fn type_name(e: &Element) -> &'static str {
    match e.prop(uia::PROP_TYPE) {
        Ok(ComValue::Num(n)) => TYPES.get((n as usize).wrapping_sub(50000)).copied().unwrap_or("Custom"),
        _ => "Custom",
    }
}

/// `Type: "Edit" Name: "TXTNOMBRE" Value: "Ana"`, como `Dump()` de UIA-v2.
fn dump(e: &Element) -> String {
    let mut out = format!("Type: \"{}\"", type_name(e));
    let value = e.value().unwrap_or_default();
    for (name, v) in [
        ("Name", text(e.prop(uia::PROP_NAME))),
        ("Value", value),
        ("AutomationId", text(e.prop(uia::PROP_AUTOMATION_ID))),
        ("ClassName", text(e.prop(uia::PROP_CLASS))),
    ] {
        if !v.is_empty() {
            out.push_str(&format!(" {name}: \"{v}\""));
        }
    }
    out
}

fn dump_all(e: &Element, depth: usize, out: &mut String) {
    out.push_str(&format!("{}{}\n", "  ".repeat(depth), dump(e)));
    for child in e.find_all(uia::SCOPE_CHILDREN).unwrap_or_default() {
        dump_all(&child, depth + 1, out);
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Match {
    Starts,
    Contains,
    Exact,
    RegEx,
}

/// Qué elemento se busca: `{Type:"Edit", Name:"TXTNOMBRE"}` son todas a la vez,
/// `[{…}, {…}]` cualquiera y `not:{…}` ninguna.
#[derive(Debug)]
enum Cond {
    All(Vec<Cond>),
    Any(Vec<Cond>),
    Not(Box<Cond>),
    Type(i32),
    Text { prop: i32, want: String, mode: Match, case: bool },
}

/// Lo que acompaña a la condición: `index` y `scope`.
#[derive(Debug)]
struct Search {
    cond: Cond,
    index: i64,
    scope: i32,
}

fn parse_type(v: &Value) -> Result<i32, Thrown> {
    if let Value::Int(n) = v {
        return Ok(if *n < 50000 { *n as i32 + 50000 } else { *n as i32 });
    }
    let name = v.as_text();
    TYPES
        .iter()
        .position(|t| t.eq_ignore_ascii_case(&name))
        .map(|i| i as i32 + 50000)
        .ok_or_else(|| format!("UIA: unknown Type `{name}` (Edit, Button, ComboBox, CheckBox, ...)").into())
}

impl Search {
    fn parse(v: &Value) -> Result<Search, Thrown> {
        let mut search = Search { cond: Cond::All(Vec::new()), index: 1, scope: uia::SCOPE_DESCENDANTS };
        search.cond = search.condition(v)?;
        Ok(search)
    }

    fn condition(&mut self, v: &Value) -> Result<Cond, Thrown> {
        let o = match v {
            Value::Array(items) => {
                let items = lock(items).clone();
                return Ok(Cond::Any(items.iter().map(|i| self.condition(i)).collect::<Result<_, _>>()?));
            }
            Value::Object(o) if o.class == "Object" => o,
            _ => return Err("UIA: the condition must be an object, like {Type:\"Edit\", Name:\"TXTNOMBRE\"}".into()),
        };
        let option = |names: [&str; 2]| names.iter().find_map(|n| o.get(n));
        let mode = match option(["matchmode", "mm"]).map(|m| m.as_text().to_ascii_lowercase()).as_deref() {
            None | Some("3" | "exact") => Match::Exact,
            Some("1" | "startswith") => Match::Starts,
            Some("2" | "substring") => Match::Contains,
            Some("regex") => Match::RegEx,
            Some(m) => return Err(format!("UIA: unknown matchmode `{m}` (1, 2, 3 or RegEx)").into()),
        };
        let case = option(["casesense", "cs"]).map_or(true, |c| c.truthy());
        let mut all = Vec::new();
        for (key, v) in lock(&o.props).clone() {
            let prop = match key.to_ascii_lowercase().as_str() {
                "matchmode" | "mm" | "casesense" | "cs" => continue,
                "index" | "i" => {
                    self.index = v.as_number()? as i64;
                    continue;
                }
                "scope" => {
                    self.scope = match v.as_text().to_ascii_lowercase().as_str() {
                        "2" | "children" => uia::SCOPE_CHILDREN,
                        "4" | "descendants" => uia::SCOPE_DESCENDANTS,
                        s => return Err(format!("UIA: unknown scope `{s}` (2 = children, 4 = descendants)").into()),
                    };
                    continue;
                }
                "type" | "t" | "controltype" => {
                    all.push(Cond::Type(parse_type(&v)?));
                    continue;
                }
                "not" => {
                    all.push(Cond::Not(Box::new(self.condition(&v)?)));
                    continue;
                }
                "or" | "and" => {
                    let Value::Array(items) = &v else { return Err(format!("UIA: `{key}` needs an array").into()) };
                    let items = lock(items).clone();
                    let list = items.iter().map(|i| self.condition(i)).collect::<Result<_, _>>()?;
                    all.push(if key.eq_ignore_ascii_case("or") { Cond::Any(list) } else { Cond::All(list) });
                    continue;
                }
                "name" | "n" => uia::PROP_NAME,
                "automationid" | "a" => uia::PROP_AUTOMATION_ID,
                "classname" | "cn" => uia::PROP_CLASS,
                _ => {
                    return Err(format!(
                        "UIA: `{key}` is not supported in a condition (Type, Name, AutomationId, ClassName, not, or, and, matchmode, casesense, index, scope)"
                    )
                    .into())
                }
            };
            if mode == Match::RegEx {
                regex::Regex::with_ahk_options(&v.as_text())?;
            }
            all.push(Cond::Text { prop, want: v.as_text(), mode, case });
        }
        Ok(Cond::All(all))
    }

    /// Los que cumplen, hasta el `index` pedido (todos si es `None`).
    fn run(&self, from: &Element, index: Option<i64>) -> Result<Vec<Element>, ComError> {
        let mut all = from.find_all(self.scope)?;
        if index.is_some_and(|i| i < 0) {
            all.reverse();
        }
        let limit = index.map_or(usize::MAX, |i| i.unsigned_abs().max(1) as usize);
        Ok(all.into_iter().filter(|e| self.cond.holds(&|id| e.cached(id).ok())).take(limit).collect())
    }

    fn first(&self, from: &Element) -> Result<Option<Element>, ComError> {
        let mut found = self.run(from, Some(self.index))?;
        Ok(if found.len() as u64 == self.index.unsigned_abs().max(1) { found.pop() } else { None })
    }
}

impl Cond {
    fn holds(&self, prop: &dyn Fn(i32) -> Option<ComValue>) -> bool {
        match self {
            Cond::All(list) => list.iter().all(|c| c.holds(prop)),
            Cond::Any(list) => list.iter().any(|c| c.holds(prop)),
            Cond::Not(c) => !c.holds(prop),
            Cond::Type(id) => matches!(prop(uia::PROP_TYPE), Some(ComValue::Num(n)) if n as i32 == *id),
            Cond::Text { prop: id, want, mode, case } => {
                let Some(ComValue::Str(have)) = prop(*id) else { return false };
                if *mode == Match::RegEx {
                    return regex::Regex::with_ahk_options(want).is_ok_and(|r| matches!(r.find_at(&have, 0), Ok(Some(_))));
                }
                let fold = |s: &str| if *case { s.to_string() } else { s.to_lowercase() };
                let (have, want) = (fold(&have), fold(want));
                match mode {
                    Match::Starts => have.starts_with(&want),
                    Match::Contains => have.contains(&want),
                    _ => have == want,
                }
            }
        }
    }
}

impl Interpreter {
    /// `UIA.ElementFromHandle(...)` y las otras formas de empezar.
    pub(crate) fn uia_method(&mut self, name: &str, args: Vec<Value>) -> Result<Value, Thrown> {
        let made = match name.to_ascii_lowercase().as_str() {
            "elementfromhandle" => {
                let title = args.first().map(|v| v.as_text()).unwrap_or_default();
                let hwnd = find_window(&title);
                if hwnd.is_null() {
                    return Err(Thrown::from(Value::error("TargetError", format!("window `{title}` not found"))));
                }
                uia::from_handle(hwnd)
            }
            "getrootelement" => uia::root(),
            "getfocusedelement" => uia::focused(),
            "elementfrompoint" => {
                let (mut x, mut y) = ark_win::cursor_pos();
                if args.len() >= 2 {
                    (x, y) = (args[0].as_number()? as i32, args[1].as_number()? as i32);
                }
                uia::from_point(x, y)
            }
            _ => return Err(format!("UIA has no method `{name}`").into()),
        };
        made.map(value).map_err(|e| uia_error(name, e))
    }

    pub(crate) fn uia_element_method(&mut self, e: &Element, name: &str, args: Vec<Value>) -> Result<Value, Thrown> {
        let err = |x| uia_error(name, x);
        let number = |i: usize, default: f64| match args.get(i) {
            None | Some(Value::Null) => Ok(default),
            Some(v) => v.as_number(),
        };
        let cond = || Search::parse(args.first().unwrap_or(&Value::Null));
        match name.to_ascii_lowercase().as_str() {
            "findelement" => cond()?.first(e).map_err(err)?.map(value).ok_or_else(not_found),
            "elementexist" => Ok(cond()?.first(e).map_err(err)?.map_or(Value::num(0.0), value)),
            "findelements" => {
                let list = cond()?.run(e, None).map_err(err)?;
                Ok(Value::array(list.into_iter().map(value).collect()))
            }
            // Vencido el tiempo devuelven 0, sin error, como en UIA-v2.
            "waitelement" | "waitelementnotexist" => {
                let cond = cond()?;
                let timeout = number(1, -1.0)?;
                let gone = name.eq_ignore_ascii_case("waitelementnotexist");
                let started = Instant::now();
                loop {
                    // Una ventana a medio armar da errores pasajeros.
                    let found = cond.first(e);
                    match found {
                        Ok(Some(x)) if !gone => return Ok(value(x)),
                        Ok(None) if gone => return Ok(Value::num(1.0)),
                        Err(_) if gone => return Ok(Value::num(1.0)),
                        _ => {}
                    }
                    if timeout >= 0.0 && started.elapsed() >= Duration::from_millis(timeout as u64) {
                        return Ok(Value::num(0.0));
                    }
                    self.pump_hotkeys();
                    self.tick_timers();
                    unsafe { Sleep(20) };
                }
            }
            "click" => {
                let button = args.first().map(|v| v.as_text()).unwrap_or_default();
                if button.is_empty() {
                    return match e.click().map_err(err)? {
                        "" => Err(Thrown::from(Value::error("TargetError", "the control has no click action; use Click(\"left\")"))),
                        way => Ok(Value::Str(way.into())),
                    };
                }
                let r = e.rect().map_err(err)?;
                // Un menú desplegado (`#32768`) se cierra si se activa su ventana.
                let top = ark_win::top_level(e.hwnd());
                if top != ark_win::foreground_hwnd() && ark_win::class_name_of(top) != "#32768" {
                    unsafe { ark_win::force_foreground(top) };
                }
                let mut spec = ark_hotkey::send::parse_click(&format!("{button} {}", number(1, 1.0)?));
                spec.x = Some((r.left + r.right) / 2);
                spec.y = Some((r.top + r.bottom) / 2);
                let old = self.coord_mode.insert("mouse".into(), "screen".into());
                let _ = self.click(&spec, Some(&Value::Int(0)));
                match old {
                    Some(m) => self.coord_mode.insert("mouse".into(), m),
                    None => self.coord_mode.remove("mouse"),
                };
                Ok(Value::Null)
            }
            "setfocus" => e.focus().map(|_| Value::Null).map_err(err),
            "highlight" => {
                let ms = number(0, 2000.0)?.max(0.0) as u64;
                uia::highlight(e, ms).map(|_| Value::Null).map_err(err)
            }
            "dump" => Ok(Value::Str(dump(e))),
            "dumpall" => {
                let mut out = String::new();
                dump_all(e, 0, &mut out);
                Ok(Value::Str(out))
            }
            _ => Err(format!("{CLASS} has no method `{name}`").into()),
        }
    }

    pub(crate) fn uia_element_prop(&mut self, e: &Element, name: &str) -> Result<Value, Thrown> {
        let err = |x| uia_error(name, x);
        let get = |id| e.prop(id).map(com::com_to_value).map_err(err);
        let rect = |keys: [&str; 4], f: fn(ark_win::RECT) -> [i32; 4]| {
            let o = ObjectValue::new("Object");
            for (k, v) in keys.iter().zip(f(e.rect().map_err(err)?)) {
                o.set(k, Value::num(v as f64));
            }
            Ok(Value::Object(Arc::new(o)))
        };
        match name.to_ascii_lowercase().as_str() {
            "name" => get(uia::PROP_NAME),
            "value" => e.value().map(Value::Str).map_err(err),
            "type" | "controltype" => get(uia::PROP_TYPE),
            "typename" => Ok(Value::Str(type_name(e).into())),
            "automationid" => get(uia::PROP_AUTOMATION_ID),
            "classname" => get(uia::PROP_CLASS),
            "isenabled" => get(uia::PROP_ENABLED),
            "ispassword" => get(uia::PROP_PASSWORD),
            "isoffscreen" => get(uia::PROP_OFFSCREEN),
            "haskeyboardfocus" => get(uia::PROP_FOCUSED),
            "togglestate" => e.toggle_state().map(|s| Value::num(s as f64)).map_err(err),
            "exists" => Ok(Value::Bool(e.prop(uia::PROP_TYPE).is_ok())),
            "winid" => Ok(Value::num(ark_win::top_level(e.hwnd()) as isize as f64)),
            "location" => rect(["x", "y", "w", "h"], |r| [r.left, r.top, r.right - r.left, r.bottom - r.top]),
            "boundingrectangle" => rect(["l", "t", "r", "b"], |r| [r.left, r.top, r.right, r.bottom]),
            "parent" => e.parent().map(value).map_err(err),
            "children" => {
                let list = e.find_all(uia::SCOPE_CHILDREN).map_err(err)?;
                Ok(Value::array(list.into_iter().map(value).collect()))
            }
            _ => Err(Thrown::from(Value::error("PropertyError", format!("{CLASS} has no property `{name}`")))),
        }
    }

    pub(crate) fn uia_element_set(&mut self, e: &Element, name: &str, v: Value) -> Result<(), Thrown> {
        if !name.eq_ignore_ascii_case("value") {
            return Err(Thrown::from(Value::error("PropertyError", format!("{CLASS}: only `Value` can be set, not `{name}`"))));
        }
        e.set_value(&v.as_text()).map_err(|x| uia_error(name, x))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn search(src: &str) -> Result<Search, Thrown> {
        Search::parse(&crate::tests::run(&format!("c := {src}")).get_var("c"))
    }

    fn holds(src: &str, kind: i32, name: &str) -> bool {
        search(src).unwrap().cond.holds(&|id| {
            Some(match id {
                uia::PROP_TYPE => ComValue::Num(kind as f64),
                uia::PROP_NAME => ComValue::Str(name.into()),
                _ => ComValue::Str(String::new()),
            })
        })
    }

    #[test]
    fn conditions_match_like_uia_v2() {
        assert!(holds(r#"{Type:"Edit", Name:"TXTNOMBRE"}"#, 50004, "TXTNOMBRE"));
        assert!(!holds(r#"{Type:"Edit", Name:"TXTNOMBRE"}"#, 50000, "TXTNOMBRE"));
        assert!(!holds(r#"{Name:"txtnombre"}"#, 50004, "TXTNOMBRE"));
        assert!(holds(r#"{Name:"txtnombre", cs:0}"#, 50004, "TXTNOMBRE"));
        assert!(holds(r#"{Name:"NOMB", mm:2}"#, 50004, "TXTNOMBRE"));
        assert!(holds(r#"{Name:"TXT", matchmode:"StartsWith"}"#, 50004, "TXTNOMBRE"));
        assert!(holds(r#"{Name:"^TXT\w+$", mm:"RegEx"}"#, 50004, "TXTNOMBRE"));
        assert!(holds(r#"[{Type:"Button"}, {Type:"Edit"}]"#, 50004, "x"));
        assert!(holds(r#"{Type:"Edit", not:{Name:"y"}}"#, 50004, "x"));
        assert!(!holds(r#"{Type:"Edit", not:{Name:"x"}}"#, 50004, "x"));
    }

    #[test]
    fn index_scope_and_mistakes() {
        let s = search(r#"{Type:50004, index:-2, scope:2}"#).unwrap();
        assert_eq!((s.index, s.scope), (-2, uia::SCOPE_CHILDREN));
        for bad in [r#"{Tipo:"Edit"}"#, r#"{Type:"Botón"}"#, r#"{Name:"a", mm:9}"#, "3"] {
            assert!(search(bad).is_err(), "{bad}");
        }
    }
}
