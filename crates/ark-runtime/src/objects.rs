//! What a class or an object has: its own members, those that the script puts
//! on a prototype and the ones of the classes of AutoHotkey (`classes`).

use super::*;
use std::sync::atomic::AtomicBool;
use classes::{Class, Member, Signature};

/// In front of `Class.Property`: the functions that read it and write it.
const GETTER_REF: &str = "__ark_getter:";
const SETTER_REF: &str = "__ark_setter:";
/// A property of a prototype of AutoHotkey that the script deleted.
const GONE: &str = "__gone.";
/// The property was defined with `{Call: f}` and not with `{Value: f}`.
const CALL: &str = "__call.";

/// What `GetOwnPropDesc` tells about a member.
pub(super) enum Own {
    Value(Value),
    Call(Value),
    /// `m.Pos` and `m.Pos(1)`: also a method, `call`.
    Access { get: Option<Value>, set: Option<Value>, call: Option<Value> },
}

fn func(name: String) -> Value {
    let func = Value::object("Func");
    if let Value::Object(f) = &func {
        f.set("Name", Value::Str(name));
    }
    func
}

fn is_func(v: &Value) -> bool {
    matches!(v, Value::Object(o) if o.class == "Func")
}

/// Kept for ARK in the object of a script, which must not see it.
fn hidden(o: &ObjectValue, key: &str) -> bool {
    let own = o.class == "Object" || o.class == "Prototype";
    key.starts_with("__") && (!own || ["__get.", "__set.", GONE, CALL, "__native", BASE, CAPACITY].iter().any(|p| key.starts_with(p)))
}

/// The hidden property with the base that the script gave to an object.
pub(super) const BASE: &str = "__ark_base";
/// The room for properties that `ObjSetCapacity` or a `{}` with many gave.
pub(super) const CAPACITY: &str = "__ark_capacity";

/// `ObjGetCapacity`: grows by doubles from 4, as in AHK.
pub(super) fn capacity(o: &ObjectValue, count: usize) -> usize {
    let mut room = o.get(CAPACITY).and_then(|v| v.as_int().ok()).unwrap_or(0) as usize;
    while room < count {
        room = (room * 2).max(4);
    }
    room
}

fn bad_base() -> Thrown {
    error_of("ValueError", "Invalid base.".into())
}

impl Interpreter {
    /// `x.Base := base`, `ObjSetBase`, `{base: …}`.
    pub(super) fn set_base(&mut self, value: &Value, base: &Value) -> Result<(), Thrown> {
        for v in [value, base] {
            if !matches!(v, Value::Object(_) | Value::Array(_) | Value::Map(_) | Value::Error(_)) {
                return Err(error_about("TypeError", &format!("Expected an Object but got {}.", what_it_got(v)), &extra_of(v)));
            }
        }
        if self.base_of(value).is_some_and(|now| &now == base) {
            return Ok(());
        }
        let Value::Object(b) = base else { return Err(bad_base()) };
        let mut up = Some(base.clone());
        while let Some(v) = up {
            if &v == value {
                return Err(bad_base());
            }
            up = self.base_of(&v);
        }
        // A class, or the prototype of one of the script: what it extends.
        let class = match value {
            Value::Object(o) if o.class == "Prototype" => o.get("__Class").map(|c| c.as_text()),
            _ => self.class_named(value),
        };
        if let Some(class) = class.map(|c| c.to_ascii_lowercase()).filter(|c| self.classes.contains_key(c)) {
            let named = if b.class == "Prototype" { b.get("__Class").map(|c| c.as_text()) } else { self.class_named(base) };
            let Some(named) = named else { return Err(bad_base()) };
            if self.native_root(&named) != self.native_root(&class) {
                return Err(bad_base());
            }
            if let Some(def) = self.classes.get_mut(&class) {
                Arc::make_mut(def).base = Some(named);
            }
            return Ok(());
        }
        let root = |it: &Self, class: &str| match it.native_root(class) {
            root if root.eq_ignore_ascii_case("any") => String::new(),
            root => classes::find(&root).map_or("Object", |c| c.name).to_string(),
        };
        let above = match b.class.as_str() {
            "Prototype" => b.get("__Class").map(|c| c.as_text()).unwrap_or_default(),
            _ => class_name(b),
        };
        if root(self, &above) != root(self, &com::kind_of(value)) {
            return Err(bad_base());
        }
        match value {
            Value::Object(o) => o.set(BASE, base.clone()),
            // shortcut: an Array, a Map or an Error made without `new` keeps its own base; needs properties of their own there.
            _ => return Err(bad_base()),
        }
        Ok(())
    }

    /// The objects that the script put as bases, the nearest first.
    pub(super) fn given_bases(&self, value: &Value) -> Vec<Arc<ObjectValue>> {
        let above = |v: &ObjectValue| match v.get(BASE) {
            Some(Value::Object(b)) => Some(b),
            _ => None,
        };
        let Value::Object(o) = value else { return Vec::new() };
        std::iter::successors(above(o), |b| above(b)).collect()
    }

    /// The name of the class when `value` is a class and not one of its objects.
    pub(super) fn class_named(&self, value: &Value) -> Option<String> {
        self.class_of_object(value).or_else(|| match value {
            Value::Object(o) if o.class == "Func" => {
                let name = o.get("Name")?.as_text();
                classes::find(&name).map(|_| name).filter(|n| !self.functions.contains_key(&n.to_ascii_lowercase()))
            }
            _ => None,
        })
    }

    /// The class of AutoHotkey that `class`, maybe of the script, comes from.
    fn native_root(&self, class: &str) -> String {
        let root = match self.class_chain(class).first() {
            Some(first) => first.base.clone().unwrap_or_else(|| "Object".into()),
            None => class.to_string(),
        };
        if classes::find(&root).is_some() { root } else { "Object".into() }
    }

    fn is_gone(&self, class: &str, name: &str) -> bool {
        let proto = self.prototypes.get(&class.to_ascii_lowercase());
        matches!(proto, Some(Value::Object(p)) if p.has(&format!("{GONE}{}", name.to_ascii_lowercase())))
    }

    /// The script deleted that member of AutoHotkey.
    pub(super) fn is_removed(&self, value: &Value, name: &str) -> bool {
        !self.prototypes.is_empty() && self.classes_of(value).iter().any(|c| self.is_gone(c, name))
    }

    /// The member of AutoHotkey that `value` has with that name.
    pub(super) fn native_member(&self, value: &Value, name: &str) -> Option<(&'static Class, &'static Member)> {
        let of = |class: &str, is_static: bool| {
            let chain = classes::chain(&self.native_root(class));
            chain.into_iter().find_map(|c| c.member(name, is_static).filter(|_| !self.is_gone(c.name, name)).map(|m| (c, m)))
        };
        if let Some(class) = self.class_named(value) {
            return of(&class, true).or_else(|| of("Class", false));
        }
        match value {
            Value::Object(o) if o.class == "Prototype" => of(&o.get("__Class")?.as_text(), false),
            // An extension of ARK: what it has is not in the table.
            other if com::com_of(other).is_some() => None,
            other => of(&com::kind_of(other), false),
        }
    }

    /// `HasProp`: whether it has it, whatever it is.
    pub(super) fn has_member(&self, value: &Value, name: &str) -> bool {
        let own = match value {
            Value::Object(o) => has_own(o, name) && !(hidden(o, name) && !name.eq_ignore_ascii_case("__class")),
            Value::Error(_) | Value::Array(_) | Value::Map(_) => value.get_prop(name).is_some(),
            _ => false,
        };
        let of_script = || {
            let Value::Object(o) = value else { return false };
            let table = match o.get("__Class") {
                Some(class) if o.class == "Prototype" => class.as_text(),
                _ => self.table(o),
            };
            ["", ".get", ".set"].iter().any(|kind| self.find_method(&table, &format!("{name}{kind}")).is_some())
        };
        let inherited = || {
            let Some(class) = self.class_of_object(value) else { return false };
            self.class_chain(&class).iter().any(|c| self.class_values.get(&c.name.to_ascii_lowercase()).is_some_and(|b| b.get_prop(name).is_some()))
        };
        let extended = || self.native(value).is_some_and(|n| self.has_member(&n, name));
        own || self.has_in_prototype(value, name) || of_script() || inherited() || self.native_member(value, name).is_some() || extended()
    }

    /// `HasMethod(value, name, count)` and `GetMethod`.
    pub(super) fn method_for(&self, value: &Value, name: Option<&str>, count: Option<usize>) -> Option<Value> {
        let (found, this) = match name {
            None => (is_func(value).then(|| value.clone()).or_else(|| self.method_of(value, "Call")), !is_func(value)),
            Some(name) => (self.method_of(value, name), true),
        };
        let found = found?;
        let (Some(count), Value::Object(f)) = (count, &found) else { return Some(found) };
        let number = |what: &str| self.func_info(f, what, None).and_then(|v| v.as_int().ok());
        let (Some(min), Some(max)) = (number("minparams"), number("maxparams")) else { return Some(found) };
        let given = (count + this as usize) as i64;
        let variadic = self.func_info(f, "isvariadic", None).is_some_and(|v| v.truthy());
        (given >= min && (variadic || given <= max)).then_some(found)
    }

    pub(super) fn method_of(&self, value: &Value, name: &str) -> Option<Value> {
        if let Value::Object(o) = value {
            if let Some(f) = o.get(name) {
                let callable = is_func(&f) || matches!(&f, Value::Object(o) if self.find_method(&self.table(o), "Call").is_some());
                return callable.then_some(f);
            }
        }
        if let Some(f) = self.prototype_method(value, name) {
            return Some(f);
        }
        let table = match value {
            Value::Object(o) if o.class == "Prototype" => o.get("__Class").map(|c| c.as_text()),
            Value::Object(o) => Some(self.table(o)),
            _ => None,
        };
        if let Some(table) = table {
            if self.find_method(&table, name).is_some() {
                return Some(func(format!("{METHOD_REF}{table}.{name}")));
            }
        }
        if let Some((class, member)) = self.native_member(value, name) {
            let prefix = if member.is_static { STATIC } else { "" };
            return member.call.as_ref().map(|_| func(format!("{METHOD_REF}{prefix}{}.{}", class.name, member.name)));
        }
        let class = com::kind_of(value);
        if self.is_removed(value, name) {
            return None;
        }
        has_builtin_method(&class, name).then(|| func(format!("{METHOD_REF}{class}.{name}")))
    }

    /// The members of its own, sorted by name as AutoHotkey keeps them.
    pub(super) fn own_members(&self, value: &Value) -> Vec<(String, Own)> {
        let mut list: Vec<(String, Own)> = Vec::new();
        let has = |list: &[(String, Own)], name: &str| list.iter().any(|(n, _)| n.eq_ignore_ascii_case(name));
        let class = self.class_named(value);
        let prototype = match value {
            Value::Object(o) if o.class == "Prototype" => o.get("__Class").map(|c| c.as_text()),
            _ => None,
        };
        if let Value::Object(o) = value {
            let props = if class.is_some() && is_func(value) { Vec::new() } else { lock(&o.props).clone() };
            for (key, v) in &props {
                if let Some(name) = key.strip_prefix("__get.").or_else(|| key.strip_prefix("__set.")) {
                    if !has(&list, name) {
                        list.push((name.into(), Own::Access { get: o.get(&format!("__get.{name}")), set: o.get(&format!("__set.{name}")), call: None }));
                    }
                } else if !hidden(o, key) || key == "__Class" && prototype.is_some() {
                    let call = o.has(&format!("{CALL}{key}"));
                    list.push((key.clone(), if call { Own::Call(v.clone()) } else { Own::Value(v.clone()) }));
                }
            }
        }
        // Those written in the class.
        if let Some(name) = class.as_ref().or(prototype.as_ref()) {
            let table = format!("{}{}", if class.is_some() { STATIC } else { "" }, name.to_ascii_lowercase());
            let full = format!("{}{name}", if class.is_some() { STATIC } else { "" });
            for (key, f) in self.methods.get(&table).into_iter().flatten() {
                match f.name.rsplit_once('.').filter(|_| key.ends_with(".get") || key.ends_with(".set")) {
                    Some((prop, _)) => {
                        if !has(&list, prop) {
                            let one = |kind: &str, mark: &str| self.methods[&table].contains_key(&format!("{}.{kind}", prop.to_ascii_lowercase())).then(|| func(format!("{mark}{full}.{prop}")));
                            list.push((prop.to_string(), Own::Access { get: one("get", GETTER_REF), set: one("set", SETTER_REF), call: None }));
                        }
                    }
                    None if !has(&list, &f.name) => list.push((f.name.clone(), Own::Call(func(format!("{METHOD_REF}{full}.{}", f.name))))),
                    None => {}
                }
            }
            if let Some(native) = classes::find(name).filter(|_| !self.classes.contains_key(&name.to_ascii_lowercase())) {
                for m in native.members.iter().filter(|m| m.is_static == class.is_some()) {
                    if has(&list, m.name) || self.is_gone(name, m.name) {
                        continue;
                    }
                    let prefix = if m.is_static { STATIC } else { "" };
                    let one = |mark: &str| func(format!("{mark}{prefix}{}.{}", native.name, m.name));
                    list.push((m.name.into(), match (&m.call, &m.get) {
                        (Some(_), None) => Own::Call(one(METHOD_REF)),
                        _ => Own::Access { get: m.get.as_ref().map(|_| one(GETTER_REF)), set: m.set.as_ref().map(|_| one(SETTER_REF)), call: m.call.as_ref().map(|_| one(METHOD_REF)) },
                    }));
                }
            }
            if self.classes.get(&name.to_ascii_lowercase()).is_some_and(|c| class.is_some() || c.fields.iter().any(|f| !f.is_static)) && !has(&list, "__Init") {
                list.push(("__Init".into(), Own::Call(func(format!("{METHOD_REF}{full}.__Init")))));
            }
            if class.is_some() && !has(&list, "Prototype") {
                list.push(("Prototype".into(), Own::Value(Value::Null)));
            }
        }
        list.sort_by_key(|(name, _)| name.to_lowercase());
        list
    }

    /// `GetOwnPropDesc`.
    pub(super) fn own_description(&mut self, value: &Value, name: &str) -> Option<Value> {
        let (_, own) = self.own_members(value).into_iter().find(|(n, _)| n.eq_ignore_ascii_case(name))?;
        let desc = Value::object("Object");
        let Value::Object(d) = &desc else { unreachable!() };
        match own {
            Own::Value(Value::Null) if name.eq_ignore_ascii_case("prototype") => {
                let class = self.class_named(value)?;
                d.set("Value", self.builtin_prototype(&Expr::Var(class), "Prototype")?);
            }
            Own::Value(v) => d.set("Value", v),
            Own::Call(f) => d.set("Call", f),
            Own::Access { get, set, call } => {
                for (kind, f) in [("Get", get), ("Set", set), ("Call", call)] {
                    if let Some(f) = f {
                        d.set(kind, f);
                    }
                }
            }
        }
        Some(desc)
    }

    /// `DefineProp(name, {Value}|{Call}|{Get, Set})`.
    pub(super) fn define_prop(&mut self, obj: &Arc<ObjectValue>, name: &str, desc: &ObjectValue) {
        let forget = |prefixes: &[&str]| lock(&obj.props).retain(|(k, _)| !prefixes.iter().any(|p| k.eq_ignore_ascii_case(&format!("{p}{name}"))));
        if let Some(value) = desc.get("Value").or_else(|| desc.get("Call")) {
            forget(&["__get.", "__set.", CALL]);
            obj.set(name, value);
            if desc.get("Value").is_none() {
                obj.set(&format!("{CALL}{name}"), Value::Bool(true));
            }
        }
        for kind in ["Get", "Set"] {
            if let Some(f) = desc.get(kind) {
                forget(&["", CALL]);
                obj.set(&format!("__{}.{name}", kind.to_ascii_lowercase()), f);
            }
        }
    }

    /// `DeleteProp`: what it had.
    pub(super) fn delete_prop(&mut self, obj: &Arc<ObjectValue>, name: &str) -> Value {
        let mut props = lock(&obj.props);
        props.retain(|(k, _)| !["__get.", "__set.", CALL].iter().any(|kind| k.eq_ignore_ascii_case(&format!("{kind}{name}"))));
        let at = props.iter().position(|(k, _)| k.eq_ignore_ascii_case(name));
        let removed = at.map(|i| props.remove(i).1);
        drop(props);
        if removed.is_none() && obj.class == "Prototype" {
            let this = Value::Object(obj.clone());
            if let Some(Own::Call(f)) = self.own_members(&this).into_iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|m| m.1) {
                obj.set(&format!("{GONE}{}", name.to_ascii_lowercase()), Value::Bool(true));
                return f;
            }
        }
        removed.unwrap_or(Value::Str(String::new()))
    }

    /// `x.Base`: the class that a class extends, or the prototype that an
    /// object takes its members from.
    pub(super) fn base_of(&mut self, value: &Value) -> Option<Value> {
        if let Value::Object(o) = value {
            if let Some(base) = o.get(BASE) {
                return Some(base);
            }
        }
        let above = |it: &Self, class: &str| -> Option<String> {
            match it.classes.get(&class.to_ascii_lowercase()) {
                Some(def) => Some(def.base.clone().unwrap_or_else(|| "Object".into())),
                None => classes::find(class).map(|c| c.base.to_string()).filter(|b| !b.is_empty()),
            }
        };
        if let Some(class) = self.class_named(value) {
            return match above(self, &class) {
                Some(base) => match self.class_values.get(&base.to_ascii_lowercase()) {
                    Some(class) => Some(class.clone()),
                    None => Some(func(classes::find(&base).map_or(base.as_str(), |c| c.name).to_string())),
                },
                None => self.builtin_prototype(&Expr::Var("Class".into()), "Prototype"),
            };
        }
        let class = match value {
            Value::Object(o) if o.class == "Prototype" => above(self, &o.get("__Class")?.as_text())?,
            other => com::kind_of(other),
        };
        self.builtin_prototype(&Expr::Var(class), "Prototype")
    }

    /// The parameters of a function taken from an object: optional and by
    /// reference, whether it takes any number, and its name.
    pub(super) fn member_signature(&self, name: &str) -> Option<(Vec<(bool, bool)>, bool, bool, String)> {
        let native = |s: &Signature| ((0..s.max).map(|i| (i >= s.min, false)).collect(), s.variadic, true, s.name.clone());
        let kind = [METHOD_REF, GETTER_REF, SETTER_REF].into_iter().find(|p| name.starts_with(p))?;
        let (class, member) = name[kind.len()..].rsplit_once('.')?;
        let (is_static, bare) = class.strip_prefix(STATIC).map_or((false, class), |c| (true, c));
        let ending = [(METHOD_REF, ""), (GETTER_REF, ".get"), (SETTER_REF, ".set")].iter().find(|k| k.0 == kind)?.1;
        if let Some(f) = self.find_method(class, &format!("{member}{ending}")) {
            let mut params = vec![(false, false)];
            params.extend(f.params.iter().filter(|p| !p.variadic).map(|p| (p.default.is_some(), p.byref)));
            let shown = match ending {
                "" => self.shown_name(&f, Some(bare)),
                _ => format!("{bare}{}.{member}{ending}", if is_static { "" } else { ".Prototype" }),
            };
            return Some((params, f.params.last().is_some_and(|p| p.variadic), false, shown));
        }
        let member = classes::chain(bare).into_iter().find_map(|c| c.member(member, is_static))?;
        match kind {
            METHOD_REF => &member.call,
            GETTER_REF => &member.get,
            _ => &member.set,
        }
        .as_ref()
        .map(native)
    }

    /// Calls a method, getter or setter taken from an object or a prototype:
    /// the first argument is `this`. `None`: `name` is not one.
    pub(super) fn call_member(&mut self, name: &str, args: &[Value]) -> Option<Result<Value, Thrown>> {
        let kind = [METHOD_REF, GETTER_REF, SETTER_REF].into_iter().find(|p| name.starts_with(p))?;
        let (class, member) = name[kind.len()..].rsplit_once('.')?;
        let Some((this, rest)) = args.split_first() else {
            if self.find_method(class, member).is_some() {
                return Some(Err(error_about("Error", "Missing a required parameter.", "this")));
            }
            return Some(Err(error_of("Error", "Too few parameters passed to function.".into())));
        };
        let (this, rest) = (this.clone(), rest.to_vec());
        let ending = if kind == METHOD_REF { "" } else if kind == GETTER_REF { ".get" } else { ".set" };
        if let Some(f) = self.find_method(class, &format!("{member}{ending}")) {
            return Some(self.call_user_with_this(&f, Some(this), rest));
        }
        if let Some(class) = class.strip_prefix(STATIC) {
            let target = self.class_named(&this).unwrap_or_else(|| class.to_string());
            return Some(self.call(&target, rest));
        }
        let known = classes::find(class).filter(|c| !matches!(c.name, "Any" | "Object"));
        if let Some(c) = known.filter(|c| !self.is_instance(&this, c.name)) {
            let mut error = expected(c.name, &this);
            if let (Value::Error(e), Some((_, _, _, shown))) = (&mut error.value, self.member_signature(name)) {
                let e = Arc::make_mut(e);
                (e.what, e.extra) = (shown, String::new());
            }
            return Some(Err(error));
        }
        if let Some((params, variadic, _, shown)) = self.member_signature(name) {
            let least = params.iter().filter(|p| !p.0).count();
            if args.len() < least {
                return Some(Err(error_about("Error", "Too few parameters passed to function.", &shown)));
            }
            if args.len() > params.len() && !variadic {
                return Some(Err(error_about("Error", "Too many parameters passed to function.", &shown)));
            }
        }
        let mut rest = rest;
        self.skip_script = true;
        let result = match kind {
            METHOD_REF => self.method_call(&this, member, rest),
            GETTER_REF if member.eq_ignore_ascii_case("__item") => self.get_item(this, rest),
            GETTER_REF => self.eval_prop(this, member),
            _ if rest.is_empty() => Err(error_of("Error", "Too few parameters passed to function.".into())),
            _ if member.eq_ignore_ascii_case("__item") => {
                let value = rest.remove(0);
                self.set_item(this, rest, value).map(|_| Value::Str(String::new()))
            }
            _ => self.set_prop(this, member, rest.remove(0)).map(|_| Value::Str(String::new())),
        };
        self.skip_script = false;
        Some(result)
    }
}

/// In front of the number of an enumerator, in the name of its `Func`.
pub(super) const ENUM_REF: &str = "__ark_enum#";

/// Where an enumerator is. An Array is walked as it is at each step; the rest,
/// as it was at the start.
enum Source {
    Com(ark_win::com::Items),
    /// A `ComObjArray`: the numbers start where its first dimension does.
    Numbered { list: Vec<Value>, first: i64 },
    Array(Arc<Mutex<Items<Value>>>),
    /// `None`: a method, which `OwnProps` leaves out when asked for its value.
    Pairs { list: Vec<(Value, Option<Value>)>, first: bool },
}

pub(super) struct Enumerator {
    source: Source,
    at: usize,
    count: usize,
    /// Its `Func`: when nobody has it, this is forgotten.
    owner: std::sync::Weak<ObjectValue>,
}

impl Interpreter {
    /// `x.__Enum(count)` of what AutoHotkey can walk. `None`: it cannot.
    pub(super) fn enumerate(&mut self, value: &Value, count: usize) -> Result<Option<Value>, Thrown> {
        if let Value::Object(o) = value {
            self.check_window(o, "__Enum", "")?;
        }
        let source = match value {
            Value::Array(items) => Source::Array(items.clone()),
            Value::Map(pairs) => Source::Pairs { list: lock(pairs).in_order().into_iter().map(|(k, v)| (k, Some(v))).collect(), first: true },
            Value::Object(o) if o.class == "Gui" => {
                let Some(Value::Array(list)) = o.get("__ctrls") else { return Ok(None) };
                let ctrls = lock(&list).to_vec();
                let list = ctrls.into_iter().map(|c| Ok((self.eval_prop(c.clone(), "Hwnd")?, Some(c)))).collect::<Result<_, Thrown>>()?;
                Source::Pairs { list, first: false }
            }
            _ if com::com_of(value).is_some() => {
                if count > 2 {
                    return Err(com::com_error(value, "", false, ark_win::com::ComError::new(0x8002000E_u32 as i32)));
                }
                Source::Com(self.com_items(value)?)
            }
            Value::Object(o) if o.class == "ComObjArray" => {
                let (list, first) = com::array_items(value)?;
                Source::Numbered { list, first }
            }
            Value::Object(o) if o.class == "RegExMatchInfo" => {
                Source::Pairs { list: self.iterate(value)?.into_iter().map(|(k, v)| (k, Some(v))).collect(), first: false }
            }
            _ => match self.native(value) {
                Some(inner) => return self.enumerate(&inner, count),
                None => return Ok(None),
            },
        };
        Ok(Some(self.new_enumerator(source, count)))
    }

    /// `x.OwnProps()`.
    pub(super) fn own_props(&mut self, this: &Value) -> Value {
        let prototype = matches!(this, Value::Object(o) if o.class == "Prototype");
        let mut list = Vec::new();
        for (name, member) in self.own_members(this) {
            let value = match member {
                Own::Value(v) => Some(v),
                Own::Access { get: Some(get), .. } if !prototype => self.call(&callable_name(Some(&get)), vec![this.clone()]).ok(),
                _ => None,
            };
            list.push((Value::Str(name), value));
        }
        self.new_enumerator(Source::Pairs { list, first: true }, 0)
    }

    fn new_enumerator(&mut self, source: Source, count: usize) -> Value {
        self.closure_seq += 1;
        let name = format!("{ENUM_REF}{}", self.closure_seq);
        let func = func(name.clone());
        let Value::Object(o) = &func else { unreachable!() };
        if self.closure_seq % 64 == 0 {
            self.enumerators.retain(|_, e| e.owner.strong_count() > 0);
        }
        self.enumerators.insert(name, Enumerator { source, at: 0, count, owner: Arc::downgrade(o) });
        func
    }

    /// The next one: what goes in each variable (`None`: left without a value).
    /// `asked`: how many variables there are.
    pub(super) fn next_of(&mut self, name: &str, asked: usize) -> Option<Vec<Option<Value>>> {
        let e = self.enumerators.get_mut(name)?;
        let two = e.count.max(asked) > 1;
        loop {
            e.at += 1;
            let found = match &e.source {
                Source::Array(items) => {
                    let items = lock(items);
                    let item = items.get(e.at - 1)?.clone();
                    let item = (!matches!(item, Value::Null)).then_some(item);
                    if two { vec![Some(Value::Int(e.at as i64)), item] } else { vec![item] }
                }
                Source::Pairs { list, first } => match list.get(e.at - 1)? {
                    (_, None) if two => continue,
                    (k, v) if two => vec![Some(k.clone()), v.clone()],
                    (k, _) if *first => vec![Some(k.clone())],
                    (_, v) => vec![v.clone()],
                },
                Source::Com(items) => {
                    let item = Some(com::com_to_value(items.next().ok()??));
                    if two { vec![item, Some(Value::Int(0))] } else { vec![item] }
                }
                Source::Numbered { list, first } => {
                    let item = Some(list.get(e.at - 1)?.clone());
                    if two { vec![Some(Value::Int(first + e.at as i64 - 1)), item, None] } else { vec![item] }
                }
            };
            return Some(found);
        }
    }
}

/// Classes of the script with `__Delete`, in lowercase, and the objects of
/// them that nobody has any more.
static DELETERS: Mutex<Vec<String>> = Mutex::new(Vec::new());
static HAS_DELETERS: AtomicBool = AtomicBool::new(false);
static DELETED: Mutex<Vec<ObjectValue>> = Mutex::new(Vec::new());
static ANY_DELETED: AtomicBool = AtomicBool::new(false);
/// `__Delete` was already called: it is not called twice.
pub(super) const DELETED_MARK: &str = "__native.deleted";

/// Functions with variables of their own that nobody has any more.
static DEAD_FUNCTIONS: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// The variables of a function that ends, in the order AutoHotkey keeps them.
pub(super) fn drop_variables(vars: HashMap<String, Value>) {
    if HAS_DELETERS.load(Ordering::Relaxed) && vars.len() > 1 {
        let mut all: Vec<_> = vars.into_iter().collect();
        all.sort_by(|a, b| a.0.cmp(&b.0));
        for (_, value) in all {
            drop(value);
        }
    }
}

impl Drop for ObjectValue {
    fn drop(&mut self) {
        if HAS_DELETERS.load(Ordering::Relaxed) && self.class == "Func" {
            if let Some(name) = self.get("Name").map(|n| n.as_text()).filter(|n| n.contains('#')) {
                lock(&DEAD_FUNCTIONS).push(name);
                ANY_DELETED.store(true, Ordering::Relaxed);
            }
            return;
        }
        if !HAS_DELETERS.load(Ordering::Relaxed) || !lock(&DELETERS).contains(&self.class.to_ascii_lowercase()) || self.has(DELETED_MARK) {
            return;
        }
        // Back to life for its `__Delete`.
        let mut last = ObjectValue::new(std::mem::take(&mut self.class));
        last.props = Mutex::new(std::mem::take(&mut lock(&self.props)));
        last.data = Mutex::new(lock(&self.data).take());
        last.set(DELETED_MARK, Value::Bool(true));
        lock(&DELETED).push(last);
        ANY_DELETED.store(true, Ordering::Relaxed);
    }
}

impl Interpreter {
    /// After the classes are defined.
    pub(super) fn find_deleters(&mut self) {
        let names: Vec<String> = self.classes.keys().filter(|c| self.find_method(c, "__Delete").is_some()).cloned().collect();
        if !names.is_empty() {
            lock(&DELETERS).extend(names);
            HAS_DELETERS.store(true, Ordering::Relaxed);
        }
    }

    /// Calls the pending `__Delete`.
    pub(super) fn delete_objects(&mut self) {
        if !ANY_DELETED.swap(false, Ordering::Relaxed) {
            return;
        }
        self.forget_functions();
        // Taken first: a `for` over the lock would keep it while it runs.
        let objects = std::mem::take(&mut *lock(&DELETED));
        for object in objects {
            let Some(method) = self.find_method(&object.class, "__Delete") else { continue };
            let held = std::mem::take(&mut self.held);
            let result = self.call_user_with_this(&method, Some(Value::Object(Arc::new(object))), Vec::new());
            self.held = held;
            if let Err(e) = result {
                self.thread_error("__Delete", &e);
            }
        }
    }

    /// With them go the objects that they kept.
    pub(super) fn forget_functions(&mut self) {
        let names = std::mem::take(&mut *lock(&DEAD_FUNCTIONS));
        for name in names {
            if !self.kept_functions.contains(&name) {
                self.enumerators.remove(&name);
                self.bound.remove(&name.to_ascii_lowercase());
                self.closures.remove(&name.to_ascii_lowercase());
            }
        }
    }

    /// Something of ARK (a timer, an event) may keep only the name of these.
    pub(super) fn keep_functions(&mut self, args: &[Value]) {
        if HAS_DELETERS.load(Ordering::Relaxed) {
            let names = args.iter().filter(|a| is_func(a)).map(|a| callable_name(Some(a))).filter(|n| n.contains('#'));
            self.kept_functions.extend(names);
        }
    }

    /// The script ends: the objects of its variables go away.
    pub(super) fn delete_globals(&mut self) {
        if HAS_DELETERS.load(Ordering::Relaxed) {
            // In the order AutoHotkey keeps them; what a class holds stays.
            let sorted = |vars: &mut HashMap<String, Value>| {
                let mut all: Vec<_> = std::mem::take(vars).into_iter().collect();
                all.sort_by(|a, b| a.0.cmp(&b.0));
                all
            };
            for (_, value) in sorted(&mut self.globals).into_iter().chain(sorted(&mut self.statics)) {
                drop(value);
                self.delete_objects();
            }
        }
    }
}
