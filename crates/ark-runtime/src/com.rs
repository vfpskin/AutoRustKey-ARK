//! `ComObject`, `ComValue`, `ComObjArray` and `ComObjConnect`: between the
//! values of the script and those of `ark_win::com`.

use super::*;
use ark_win::com::{self, ComError, ComValue, Dispatch, Host};
use std::any::Any;

/// The COM value behind a `ComValue`, a `ComObjArray`…
pub(super) fn wrapped(v: &Value) -> Option<&Dispatch> {
    match v {
        Value::Object(o) => o.com.as_ref(),
        _ => None,
    }
}

/// The Windows object every access goes to.
pub(super) fn com_of(v: &Value) -> Option<&Dispatch> {
    wrapped(v).filter(|d| d.vt() == com::VT_DISPATCH && d.is_object())
}

/// Its class: `ComObject` for an `IDispatch`.
fn class_of(d: &Dispatch) -> &'static str {
    match d.vt() {
        com::VT_DISPATCH if d.is_object() => "ComObject",
        vt if vt & com::VT_BYREF != 0 => "ComValueRef",
        vt if vt & com::VT_ARRAY != 0 => "ComObjArray",
        _ => "ComValue",
    }
}

/// What `Type()` says: the class the object itself gives.
pub(super) fn type_of(d: &Dispatch) -> String {
    d.type_name(true).map(|(name, _)| name).filter(|n| !n.is_empty()).unwrap_or_else(|| class_of(d).into())
}

/// The class whose members a value has.
pub(super) fn kind_of(v: &Value) -> String {
    wrapped(v).map_or_else(|| describe(v), |d| class_of(d).into())
}

fn wrap(d: Dispatch) -> Value {
    // An object of the script that comes back is that object.
    if let Some(own) = d.host().and_then(|h| h.downcast_ref::<ScriptObject>()) {
        return own.0.clone();
    }
    let mut o = ObjectValue::new(class_of(&d));
    o.com = Some(d);
    Value::Object(Arc::new(o))
}

/// An object of the script as the `ComObject` of its pointer.
fn wrap_script(v: &Value) -> Value {
    match wrapped(v) {
        Some(_) => v.clone(),
        None => {
            let mut o = ObjectValue::new("ComObject");
            o.com = Some(com::export(Box::new(ScriptObject(v.clone()))));
            Value::Object(Arc::new(o))
        }
    }
}

pub(super) fn com_to_value(v: ComValue) -> Value {
    match v {
        ComValue::Empty | ComValue::Missing => Value::Str(String::new()),
        ComValue::Int(n) => Value::Int(n),
        ComValue::Num(n) => Value::Num(n),
        ComValue::Bool(b) => Value::Int(b as i64),
        ComValue::Str(s) => Value::Str(s),
        ComValue::Object(d) => wrap(d),
    }
}

pub(super) fn value_to_com(v: &Value) -> ComValue {
    if let Some(cell) = var_of(v) {
        return value_to_com(&unshared(&cell).unwrap_or(Value::Null));
    }
    match v {
        Value::Null => ComValue::Empty,
        Value::Int(n) => ComValue::Int(*n),
        Value::Num(n) => ComValue::Num(*n),
        Value::Bool(b) => ComValue::Int(*b as i64),
        Value::Str(s) => ComValue::Str(s.clone()),
        other => ComValue::Object(match wrapped(other) {
            Some(d) => d.clone(),
            None => com::export(Box::new(ScriptObject(other.clone()))),
        }),
    }
}

/// `(0x80020005) Type mismatch.`
fn text_of(e: &ComError) -> String {
    format!("(0x{:08X}) {}", e.code as u32, e.message)
}

/// An error of an object: `name` is the member that was asked for.
pub(super) fn com_error(object: &Value, name: &str, called: bool, e: ComError) -> Thrown {
    match e.code {
        com::DISP_E_UNKNOWNNAME if called => no_method(object, name),
        com::DISP_E_UNKNOWNNAME => no_property(object, name),
        _ => error_in("", "Error", &text_of(&e), name),
    }
}

/// An error of a function: `ComObjGet`, `ComObject.Call`.
fn function_error(what: &str, e: ComError) -> Thrown {
    error_in(what, "Error", &text_of(&e), "")
}

fn array_error(what: &str, e: ComError) -> Thrown {
    let mut thrown = error_in(&format!("ComObjArray.Prototype.{what}"), "OSError", &text_of(&e), "");
    if let Value::Error(error) = &mut thrown.value {
        if let Some(error) = Arc::get_mut(error) {
            error.number = Some(e.code as u32);
        }
    }
    thrown
}

fn requires(n: usize, what: &str, wanted: &str, got: &Value) -> Thrown {
    let extra = if matches!(got, Value::Object(_) | Value::Array(_) | Value::Map(_)) { String::new() } else { got.as_text() };
    let kind = describe(got);
    error_in(what, "TypeError", &format!("Parameter #{n} of {what} requires a {wanted}, but received {} {kind}.", if kind.starts_with(['A', 'E', 'I', 'O']) { "an" } else { "a" }), &extra)
}

/// Do `f` with the interpreter reachable from what the call brings back: an
/// event, or a function of the script given to the object.
pub(super) fn outside<R>(interp: &mut Interpreter, f: impl FnOnce() -> R) -> R {
    let at = interp as *mut Interpreter;
    let previous = CURRENT.with(|c| c.replace(at));
    let result = lending(at, false, || ark_win::script_thread::run(f));
    CURRENT.with(|c| c.set(previous));
    result
}

/// Run `f` with the interpreter, on a thread that COM chose. `None`: the script
/// did not let it go for half a minute.
fn on_script<R>(f: impl FnOnce(&mut Interpreter) -> R) -> Option<R> {
    let run = |interp: &mut Interpreter| {
        let previous = CURRENT.with(|c| c.replace(interp as *mut Interpreter));
        let result = f(interp);
        CURRENT.with(|c| c.set(previous));
        result
    };
    let current = CURRENT.with(|c| c.get());
    let me = unsafe { ark_win::GetCurrentThreadId() };
    if !current.is_null() && !lent_by_now() {
        return Some(run(unsafe { &mut *current }));
    }
    let started = std::time::Instant::now();
    WAITING.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    let done = || WAITING.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
    loop {
        let lent = {
            let mut lent = lock(&LENT);
            let at = lent.len().wrapping_sub(1);
            lent.last_mut().filter(|l| l.taken == 0).map(|l| {
                l.taken = me;
                (l.interp, at)
            })
        };
        if let Some((lent, at)) = lent {
            let result = run(unsafe { &mut *(lent as *mut Interpreter) });
            lock(&LENT)[at].taken = 0;
            LENT_CHANGED.notify_all();
            done();
            return Some(result);
        }
        if let Some(Ok(mut interp)) = shared().map(|s| s.try_lock()) {
            done();
            GUEST.store(me, std::sync::atomic::Ordering::SeqCst);
            let result = run(&mut interp);
            GUEST.store(0, std::sync::atomic::Ordering::SeqCst);
            return Some(result);
        }
        if started.elapsed().as_secs() >= 30 {
            done();
            return None;
        }
        ark_win::wait_answering(1);
    }
}

fn busy() -> ComError {
    ComError::new(0x8001_0001_u32 as i32) // RPC_E_CALL_REJECTED
}

/// The items of a `ComObjArray` of one dimension and the number of the first.
pub(super) fn array_items(v: &Value) -> Result<(Vec<Value>, i64), Thrown> {
    let d = wrapped(v).expect("only for an array");
    let told = |e| array_error("__Enum", e);
    if d.dims() != 1 {
        return Err(told(ComError::new(0x8000_4001_u32 as i32))); // E_NOTIMPL
    }
    let (first, last) = d.bounds(1).map_err(told)?;
    let list = (first..=last).map(|i| d.array_get(&[i]).map(com_to_value).map_err(told)).collect::<Result<_, _>>()?;
    Ok((list, first as i64))
}

/// What the script answers to a COM call that failed in it.
fn told(e: Thrown) -> ComError {
    ComError { code: com::DISP_E_EXCEPTION, message: e.message() }
}

/// The arguments of a call that comes from COM: those by reference are a
/// variable each, copied back by the second function.
fn taken(args: Vec<ComValue>) -> (Vec<Value>, Vec<(Dispatch, Value)>) {
    let mut by_ref = Vec::new();
    let values = args
        .into_iter()
        .map(|a| match a {
            ComValue::Object(d) if d.vt() & com::VT_BYREF != 0 => {
                let now = d.ref_get().map(com_to_value).unwrap_or(Value::Null);
                let cell = Value::Cell(Arc::new(Mutex::new(Some(now))));
                by_ref.push((d, cell.clone()));
                new_var_ref(cell)
            }
            a => com_to_value(a),
        })
        .collect();
    (values, by_ref)
}

fn give_back(by_ref: Vec<(Dispatch, Value)>) {
    for (d, cell) in by_ref {
        if let Some(value) = unshared(&cell) {
            let _ = d.ref_set(&value_to_com(&value));
        }
    }
}

/// An object of the script given to a COM one.
struct ScriptObject(Value);

/// An object of the script by its address (`ObjPtr`), which does not keep it.
struct PointedObject {
    object: WeakObject,
    /// While somebody else has the pointer.
    kept: Mutex<Option<Value>>,
}

pub(super) fn pointer_host(object: WeakObject) -> Dispatch {
    com::export(Box::new(PointedObject { object, kept: Mutex::new(None) }))
}

impl Host for PointedObject {
    fn as_any(&self) -> &dyn Any {
        self
    }

    fn id(&self, name: &str) -> Option<i32> {
        ScriptObject(Value::Null).id(name)
    }

    fn invoke(&self, id: i32, flags: u16, args: Vec<ComValue>) -> Result<ComValue, ComError> {
        match self.object.upgrade() {
            Some(object) => ScriptObject(object).invoke(id, flags, args),
            None => Err(ComError::new(com::DISP_E_MEMBERNOTFOUND)),
        }
    }

    fn counted(&self, count: u32) {
        let object = if count > 1 { self.object.upgrade() } else { None };
        let _before = std::mem::replace(&mut *lock(&self.kept), object);
    }
}

/// The names COM asked for; their number is the place, from 1.
static NAMES: Mutex<Vec<String>> = Mutex::new(Vec::new());

impl Host for ScriptObject {
    fn as_any(&self) -> &dyn Any {
        self
    }

    fn id(&self, name: &str) -> Option<i32> {
        let mut names = lock(&NAMES);
        let at = names.iter().position(|n| n == name).unwrap_or_else(|| {
            names.push(name.to_string());
            names.len() - 1
        });
        Some(at as i32 + 1)
    }

    fn invoke(&self, id: i32, flags: u16, args: Vec<ComValue>) -> Result<ComValue, ComError> {
        let name = match id {
            com::DISPID_VALUE => None,
            com::DISPID_NEWENUM => Some("__Enum".to_string()),
            _ => match lock(&NAMES).get((id - 1) as usize) {
                Some(name) => Some(name.clone()),
                None => return Err(ComError::new(com::DISP_E_MEMBERNOTFOUND)),
            },
        };
        let (values, by_ref) = taken(args);
        let object = self.0.clone();
        let result = on_script(|it| it.answer_com(object, name.as_deref(), flags, values)).unwrap_or_else(|| Err(busy()));
        give_back(by_ref);
        result.map(|v| value_to_com(&v))
    }
}

/// Where `ComObjConnect` sends the events.
struct Events {
    names: com::EventNames,
    /// The start of the name of the functions, or an object with methods.
    to: Value,
    /// The object they come from, the last argument.
    from: std::sync::Weak<ObjectValue>,
}

impl Host for Events {
    fn as_any(&self) -> &dyn Any {
        self
    }

    fn id(&self, _: &str) -> Option<i32> {
        None
    }

    fn invoke(&self, id: i32, _: u16, args: Vec<ComValue>) -> Result<ComValue, ComError> {
        let Some(name) = self.names.name(id) else { return Err(ComError::new(com::DISP_E_MEMBERNOTFOUND)) };
        let (mut values, by_ref) = taken(args);
        values.push(self.from.upgrade().map_or(Value::Str(String::new()), Value::Object));
        let to = self.to.clone();
        let result = on_script(|it| {
            let result = it.as_thread(|it| match &to {
                Value::Str(prefix) => {
                    let func = format!("{prefix}{name}");
                    if it.functions.contains_key(&func.to_ascii_lowercase()) { it.call(&func, values) } else { Ok(Value::Null) }
                }
                object if it.method_for(object, Some(&name), None).is_some() || it.method_for(object, Some("__Call"), None).is_some() => {
                    it.method_call(object, &name, values)
                }
                _ => Ok(Value::Null),
            });
            result.unwrap_or_else(|e| {
                it.thread_error(&format!("event `{name}`"), &e);
                Value::Null
            })
        });
        give_back(by_ref);
        result.map(|v| value_to_com(&v)).ok_or_else(busy)
    }
}

impl Interpreter {
    /// A COM object uses one of the script.
    fn answer_com(&mut self, object: Value, name: Option<&str>, flags: u16, mut args: Vec<Value>) -> Result<Value, ComError> {
        if flags & (com::PUT | com::PUTREF) != 0 {
            let value = args.pop().unwrap_or(Value::Null);
            return match (name, args.is_empty()) {
                (Some(name), true) => self.set_prop(object, name, value),
                (Some(name), false) => self.eval_prop(object, name).and_then(|inner| {
                    args.insert(0, value);
                    self.method_call(&inner, "__Item.set", args).map(|_| ())
                }),
                (None, _) => self.set_item(object, args, value),
            }
            .map(|_| Value::Null)
            .map_err(told);
        }
        let Some(name) = name else {
            if matches!(&object, Value::Object(o) if o.class == "Func") {
                self.check_count(&callable_name(Some(&object)), args.len()).map_err(told)?;
            }
            return if flags & com::CALL != 0 { self.method_call(&object, "Call", args) } else { self.get_item(object, args) }.map_err(told);
        };
        if flags & com::CALL != 0 && self.method_for(&object, Some(name), None).is_some() {
            return self.method_call(&object, name, args).map_err(told);
        }
        if flags & com::READ == 0 || !self.has_member(&object, name) {
            return Err(ComError::new(com::DISP_E_MEMBERNOTFOUND));
        }
        let value = self.eval_prop(object, name).map_err(told)?;
        if args.is_empty() { Ok(value) } else { self.get_item(value, args).map_err(told) }
    }

    /// `object.name(args)` and `object.name[args]`; without a name, `object(args)`.
    pub(super) fn com_get(&mut self, object: &Value, name: &str, args: &[ComValue], called: bool) -> Result<Value, Thrown> {
        let d = com_of(object).expect("only for an IDispatch");
        let result = outside(self, || match (name, called) {
            ("", _) => d.item(args),
            (name, true) => d.call(name, args),
            (name, false) => d.read(name, args),
        });
        result.map(com_to_value).map_err(|e| com_error(object, name, called, e))
    }

    /// `object.name := value`, `object.name[i] := value`, `object[i] := value`.
    pub(super) fn com_set(&mut self, object: &Value, name: &str, args: &[ComValue]) -> Result<(), Thrown> {
        let d = com_of(object).expect("only for an IDispatch");
        let result = outside(self, || if name.is_empty() { d.set_item(args) } else { d.set(name, args) });
        result.map_err(|e| com_error(object, name, false, e))
    }

    /// The walk of `for` over a COM object. `Err(None)`: it has none.
    pub(super) fn com_items(&mut self, object: &Value) -> Result<com::Items, Thrown> {
        let d = com_of(object).expect("only for an IDispatch");
        outside(self, || d.items()).map_err(|e| match e.code {
            com::DISP_E_MEMBERNOTFOUND | com::DISP_E_UNKNOWNNAME => error_of("TypeError", "Value not enumerable.".into()),
            _ => com_error(object, "_NewEnum", false, e),
        })
    }

    /// The members of `ComObjArray`, `ComValueRef` and `ComValue`.
    pub(super) fn com_member(&mut self, this: &Value, member: &str, args: &[Value]) -> Option<Result<Value, Thrown>> {
        let d = wrapped(this).filter(|_| com_of(this).is_none())?;
        let is_array = d.vt() & (com::VT_ARRAY | com::VT_BYREF) == com::VT_ARRAY;
        let is_ref = d.vt() & com::VT_BYREF != 0;
        let lower = member.to_ascii_lowercase();
        let no_more = |n: usize| {
            let more = args.len() > n;
            more.then(|| Err(error_of("Error", "Too many parameters passed to function.".into())))
        };
        Some(match lower.as_str() {
            "ptr" | "ptr.get" if matches!(d.vt(), com::VT_DISPATCH | com::VT_UNKNOWN) || is_array || is_ref => Ok(Value::Int(d.bits())),
            "ptr" | "ptr.get" => Err(error_in("ComValue.Prototype.Ptr.Get", "Error", "Invalid usage.", "")),
            "ptr.set" if matches!(d.vt(), com::VT_DISPATCH | com::VT_UNKNOWN) && d.bits() == 0 => match args.first().map(|v| v.as_int()) {
                Some(Ok(p)) => {
                    d.fill(p as usize);
                    Ok(Value::Null)
                }
                _ => Err(requires(1, "ComValue.Prototype.Ptr.Set", "Number", args.first().unwrap_or(&Value::Null))),
            },
            "ptr.set" => Err(error_in("ComValue.Prototype.Ptr.Set", "Error", "Invalid usage.", "")),
            "maxindex" | "minindex" if is_array => {
                let what = if lower == "maxindex" { "MaxIndex" } else { "MinIndex" };
                let dim = args.first().map_or(Ok(1), |v| v.as_int()).unwrap_or(0);
                no_more(1).unwrap_or_else(|| {
                    let found = d.bounds(dim as u32).map_err(|e| array_error(what, e));
                    found.map(|(first, last)| Value::Int(if what == "MaxIndex" { last } else { first } as i64))
                })
            }
            "clone" if is_array => no_more(0).unwrap_or_else(|| d.copy().map(wrap).map_err(|e| array_error("Clone", e))),
            "__enum" if is_array => {
                let count = args.first().and_then(|v| v.as_int().ok()).unwrap_or(1) as usize;
                match self.enumerate(this, count) {
                    Ok(Some(e)) => Ok(e),
                    Ok(None) => Err(error_of("TypeError", "Value not enumerable.".into())),
                    Err(e) => Err(e),
                }
            }
            "__item.get" if is_ref => match d.ref_get().map(com_to_value) {
                Ok(value) if args.is_empty() => Ok(value),
                Ok(value) => self.get_item(value, args.to_vec()),
                Err(e) => Err(error_in("ComValueRef.Prototype.__Item.Get", "Error", &text_of(&e), "")),
            },
            "__item.set" if is_ref => no_more(1).unwrap_or_else(|| {
                let done = d.ref_set(&value_to_com(args.first().unwrap_or(&Value::Null)));
                done.map(|_| Value::Null).map_err(|e| error_in("ComValueRef.Prototype.__Item.Set", "Error", &text_of(&e), ""))
            }),
            // The value goes first, as AutoHotkey gives it.
            "__item.get" | "__item.set" if is_array => {
                let sets = lower.ends_with("set");
                let what = if sets { "__Item.Set" } else { "__Item.Get" };
                let full = format!("ComObjArray.Prototype.{what}");
                let mut at = Vec::new();
                for (i, v) in args[sets as usize..].iter().enumerate() {
                    match v.as_int() {
                        Ok(n) if !matches!(v, Value::Object(_)) => at.push(n as i32),
                        _ => return Some(Err(requires(i + 1 + sets as usize, &full, "Number", v))),
                    }
                }
                if at.len() != d.dims() as usize {
                    return Some(Err(error_in(&full, "Error", "Invalid parameter(s).", "")));
                }
                match sets {
                    true => d.array_set(&at, &value_to_com(&args[0])).map(|_| Value::Null),
                    false => d.array_get(&at).map(com_to_value),
                }
                .map_err(|e| array_error(what, e))
            }
            _ => return None,
        })
    }

    /// `ComObject`, `ComValue`, `ComObj…`.
    pub(super) fn com_function(&mut self, name: &str, args: &[Value]) -> Result<Value, Thrown> {
        let text = |i: usize| args.get(i).filter(|v| !matches!(v, Value::Null)).map(|v| v.as_text());
        let first = text(0).unwrap_or_default();
        let given = |i: usize| args.get(i).unwrap_or(&Value::Null);
        // A `ComValue`: `ComObjFlags(x)`.
        let value = |what: &str| wrapped(given(0)).ok_or_else(|| requires(1, what, "ComValue", given(0)));
        let int = |i: usize, what: &str| match given(i) {
            Value::Object(_) | Value::Array(_) | Value::Map(_) => Err(requires(i + 1, what, "Number", given(i))),
            v => v.as_int().map_err(|_| requires(i + 1, what, "Number", v)),
        };
        let few = |what: &str| error_in("", "Error", "Too few parameters passed to function.", what);
        // An interface pointer: a number or an object with `Ptr`.
        let pointer = |it: &mut Interpreter, v: &Value| match wrapped(v) {
            Some(d) if d.is_object() => Some(d.bits()),
            Some(_) => None,
            None if matches!(v, Value::Object(_)) => it.eval_prop(v.clone(), "Ptr").ok()?.as_int().ok(),
            None => v.as_int().ok(),
        }
        .filter(|p| *p >= 65536);
        match name {
            "comobject" if args.is_empty() => Err(few("ComObject.Call")),
            "comobject" => {
                let iid = text(1);
                outside(self, || com::create(&first, iid.as_deref())).map(wrap).map_err(|e| function_error("ComObject.Call", e))
            }
            "comobjactive" => outside(self, || com::active(&first)).map(wrap).map_err(|e| function_error("ComObjActive", e)),
            "comobjget" => outside(self, || com::get_object(&first)).map(wrap).map_err(|e| function_error("ComObjGet", e)),
            "comvalue" | "comvalueref" if args.len() < 2 => Err(few("ComValue.Call")),
            "comvalue" | "comvalueref" => {
                let vt = int(0, "ComValue.Call")?;
                // `ObjPtr(obj)` of an object of the script.
                if let (com::VT_DISPATCH, Value::Int(p)) = (vt as u16, given(1)) {
                    if let Some(Value::Object(o)) = self.pointers.get(&(*p as usize)).and_then(|p| p.object.upgrade()).map(|v| wrap_script(&v)) {
                        return Ok(Value::Object(o));
                    }
                }
                let flags = text(2).map(|_| int(2, "ComValue.Call")).transpose()?;
                com::typed(vt as u16, &value_to_com(given(1)), flags.map(|f| f as u16)).map(wrap).map_err(|e| function_error("ComValue.Call", e))
            }
            "comobjarray" => {
                let what = "ComObjArray.Call";
                if args.len() < 2 {
                    return Err(few(what));
                }
                if args.len() > 9 {
                    return Err(error_in("", "Error", "Too many parameters passed to function.", what));
                }
                let vt = int(0, what)?;
                if !com::array_type(vt) {
                    return Err(bad_parameter(what, 1, &first));
                }
                let counts = (1..args.len()).map(|i| int(i, what).map(|n| n as u32)).collect::<Result<Vec<_>, _>>()?;
                com::array(vt as u16, &counts).map(wrap).ok_or_else(|| error_in(what, "MemoryError", "Out of memory.", ""))
            }
            "comobjtype" => {
                let Some(d) = wrapped(given(0)) else { return Ok(Value::Str(String::new())) };
                let Some(what) = text(1) else { return Ok(Value::Int(d.vt() as i64)) };
                let (class, id) = match what.to_ascii_lowercase().as_str() {
                    "name" => (false, false),
                    "iid" => (false, true),
                    "class" => (true, false),
                    "clsid" => (true, true),
                    _ => return Err(bad_parameter("ComObjType", 2, &what)),
                };
                Ok(Value::Str(outside(self, || d.type_name(class)).map(|(name, guid)| if id { guid } else { name }).unwrap_or_default()))
            }
            "comobjvalue" => value("ComObjValue").map(|d| Value::Int(d.bits())),
            "comobjflags" => {
                let d = value("ComObjFlags")?;
                if text(1).is_some() || text(2).is_some() {
                    let new = text(1).map_or(Ok(0), |_| int(1, "ComObjFlags"))?;
                    // Without a mask: a positive number adds and a negative one takes.
                    let (new, mask) = match text(2) {
                        Some(_) => (new, int(2, "ComObjFlags")?),
                        None if new < 0 => (0, -new),
                        None => (new, new),
                    };
                    d.set_flags((d.flags() & !(mask as u16)) | (new & mask) as u16);
                }
                Ok(Value::Int(d.flags() as i64))
            }
            "comobjfromptr" => match int(0, "ComObjFromPtr")? {
                p if p < 65536 => Err(bad_parameter("ComObjFromPtr", 1, &first)),
                p if self.pointers.get(&(p as usize)).is_some_and(|p| p.object.alive()) => {
                    let found = self.pointers.get(&(p as usize)).and_then(|p| p.object.upgrade());
                    Ok(found.map_or(Value::Null, |v| wrap_script(&v)))
                }
                p => Ok(wrap(outside(self, || unsafe { com::from_pointer(p as usize) }))),
            },
            "comobjquery" => {
                let Some(p) = pointer(self, given(0)) else { return Err(bad_parameter("ComObjQuery", 1, &first)) };
                let (service, iid) = match text(2) {
                    Some(iid) => (text(1), iid),
                    None => (None, text(1).unwrap_or_default()),
                };
                let found = outside(self, || unsafe { com::query_pointer(p as usize, service.as_deref(), &iid) });
                found.map(wrap).map_err(|e| function_error("ComObjQuery", e))
            }
            _ => {
                let what = "ComObjConnect";
                let d = value(what)?;
                let Value::Object(object) = given(0) else { return Ok(Value::Null) };
                let result = match args.get(1).filter(|v| !matches!(v, Value::Null)) {
                    None => {
                        outside(self, || d.disconnect());
                        Ok(())
                    }
                    Some(Value::Int(_) | Value::Num(_) | Value::Bool(_)) => return Err(bad_parameter(what, 2, &text(1).unwrap_or_default())),
                    Some(to) => {
                        let (to, from) = (to.clone(), Arc::downgrade(object));
                        outside(self, || d.connect(|names| Box::new(Events { names, to, from })))
                    }
                };
                result.map(|_| Value::Str(String::new())).map_err(|e| function_error(what, e))
            }
        }
    }
}
