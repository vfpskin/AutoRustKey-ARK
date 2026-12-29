//! `DllCall` and `ComCall`: the types of their arguments and what they give back.

use ark_win::Utf16;
use super::*;
use ark_win::foreign;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Base {
    Int,
    Short,
    Char,
    Int64,
    Ptr,
    Float,
    Double,
    Str,
    AStr,
    HResult,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Kind {
    base: Base,
    unsigned: bool,
    /// `Int*`: the function gets the address of the value.
    by_address: bool,
}

impl Kind {
    fn parse(text: &str) -> Option<Kind> {
        let text = text.to_ascii_lowercase();
        let (unsigned, name) = text.strip_prefix('u').map_or((false, text.as_str()), |t| (true, t));
        // The `p` of `Ptr` is not the one of `PtrP`.
        let end = name.char_indices().skip(1).find(|(_, c)| matches!(c, '*' | 'p')).map(|(i, _)| i);
        if end.is_some_and(|i| i + 1 != name.len()) {
            return None;
        }
        let name = end.map_or(name, |i| name[..i].trim_end_matches([' ', '\t']));
        let base = match name {
            "int" => Base::Int,
            "short" => Base::Short,
            "char" => Base::Char,
            "int64" => Base::Int64,
            "ptr" => Base::Ptr,
            "float" => Base::Float,
            "double" => Base::Double,
            "str" | "wstr" if !unsigned => Base::Str,
            "astr" if !unsigned => Base::AStr,
            _ => return None,
        };
        Some(Kind { base, unsigned, by_address: end.is_some() })
    }

    /// The type of what it gives back: maybe with `Cdecl` before.
    fn returned(text: &str) -> Option<Kind> {
        let lower = text.to_ascii_lowercase();
        let name = lower.strip_prefix("cdecl").map(|t| t.trim_start_matches([' ', '\t']));
        match name.unwrap_or(&lower) {
            "" if name.is_some() => Kind::parse("int"),
            "hresult" => Some(Kind { base: Base::HResult, unsigned: false, by_address: false }),
            other => Kind::parse(other),
        }
    }

    fn size(self) -> usize {
        match self.base {
            Base::Char => 1,
            Base::Short => 2,
            Base::Int | Base::Float | Base::HResult => 4,
            Base::Int64 | Base::Double => 8,
            Base::Ptr | Base::Str | Base::AStr => std::mem::size_of::<usize>(),
        }
    }

    /// The bits of a number of this type.
    fn encode(self, value: &Value) -> Result<u64, Thrown> {
        let number = value.number().map_err(|_| expected("Number", value))?;
        Ok(match (self.base, number) {
            (Base::Float, n) => (n.as_f64() as f32).to_bits() as u64,
            (Base::Double, n) => n.as_f64().to_bits(),
            (_, Number::Int(n)) => n as u64,
            (_, Number::Float(n)) => float_to_int(n) as u64,
        })
    }

    fn decode(self, bits: u64) -> Value {
        let ptr = |bits: u64| if usize::BITS == 32 && !self.unsigned { bits as u32 as i32 as i64 } else { bits as usize as i64 };
        Value::Int(match (self.base, self.unsigned) {
            (Base::Float, _) => return Value::Num(f32::from_bits(bits as u32) as f64),
            (Base::Double, _) => return Value::Num(f64::from_bits(bits)),
            (Base::Str, _) => return Value::Str(unsafe { wide_at(bits as usize) }),
            (Base::AStr, _) => return Value::Str(unsafe { ansi_at(bits as usize) }),
            (Base::Int | Base::HResult, false) => bits as i32 as i64,
            (Base::Int | Base::HResult, true) => bits as u32 as i64,
            (Base::Short, false) => bits as i16 as i64,
            (Base::Short, true) => bits as u16 as i64,
            (Base::Char, false) => bits as i8 as i64,
            (Base::Char, true) => bits as u8 as i64,
            (Base::Int64, _) => bits as i64,
            (Base::Ptr, _) => ptr(bits),
        })
    }
}

unsafe fn wide_at(at: usize) -> String {
    let at = at as *const u16;
    if at.is_null() {
        return String::new();
    }
    let len = (0..).take_while(|i| *at.add(*i) != 0).count();
    ark_win::from_utf16(std::slice::from_raw_parts(at, len))
}

unsafe fn ansi_at(at: usize) -> String {
    let at = at as *const u8;
    if at.is_null() {
        return String::new();
    }
    let len = (0..).take_while(|i| *at.add(*i) != 0).count();
    text::decode_as(std::slice::from_raw_parts(at, len), text::Encoding::Acp)
}

/// Where the result of an argument goes.
enum Target {
    Nowhere,
    /// `&x`.
    Ref(Value),
    /// `"Str", x`: the function has the text of the variable itself.
    Var(String),
    /// `"Ptr*", obj`: the `Ptr` of the object.
    Object(Value),
}

/// An argument in the memory that the function sees.
struct Slot {
    kind: Kind,
    target: Target,
    bits: Box<u64>,
    /// The text, with room for what the function writes.
    wide: Vec<u16>,
    ansi: Vec<u8>,
}

/// Room for the function in the text of a variable, whatever it has:
/// `VarSetStrCapacity` only has to be told of more.
const ROOM: usize = 32 * 1024;

impl Interpreter {
    /// The address of a function: `"dll\name"`, a number or an object with `Ptr`.
    fn dll_address(&mut self, function: &Value) -> Result<*const std::ffi::c_void, Thrown> {
        let missing = |extra: &str| error_about("Error", "Call to nonexistent function.", extra);
        let address = match function {
            Value::Str(name) => {
                let (dll, proc) = name.rsplit_once('\\').unwrap_or(("", name));
                return match ark_win::foreign_proc(dll, proc) {
                    Some(address) => Ok(address),
                    None if dll.is_empty() => Err(missing("")),
                    None if ark_win::load_library(dll) => Err(missing(proc)),
                    None => Err(error_about("Error", "Failed to load DLL.", dll)),
                };
            }
            Value::Int(address) => *address,
            object if is_object(object) => self.eval_prop(object.clone(), "Ptr")?.as_int()?,
            _ => return Err(error_of("TypeError", "Parameter #1 invalid.".into())),
        };
        if address == 0 { Err(missing("")) } else { Ok(address as usize as *const std::ffi::c_void) }
    }

    /// `DllCall(Function, Type1, Arg1, ..., ReturnType)`.
    pub(super) fn dll_call(&mut self, args: &[Value], names: &[Option<String>], omitted: &[usize]) -> Result<Value, Thrown> {
        let returned = self.return_type(&args[1..], "Int")?;
        let mut address = self.dll_address(&args[0]);
        // A name is looked for after the arguments.
        if !matches!(&args[0], Value::Str(_)) {
            address = Ok(address?);
        }
        let cdecl = args.last().filter(|_| args.len() % 2 == 0).is_some_and(|v| v.as_text().to_ascii_lowercase().starts_with("cdecl"));
        self.call_address(address, cdecl, None, &args[1..], names.get(1..).unwrap_or_default(), omitted, 1, returned)
    }

    /// `ComCall(Index, ComObj, Type1, Arg1, ..., ReturnType)`: a method of a COM
    /// interface by its place in the table.
    pub(super) fn com_call(&mut self, args: &[Value], names: &[Option<String>], omitted: &[usize]) -> Result<Value, Thrown> {
        let index = match args[0].number() {
            Ok(Number::Int(n)) => n,
            Ok(Number::Float(n)) => n as i64,
            Err(_) => return Err(wrong_type(1, "ComCall", "an Integer", &args[0])),
        };
        if index < 0 {
            return Err(bad_parameter("ComCall", 1, &index.to_string()));
        }
        let object = match &args[1] {
            v if wrapped(v).is_some() => wrapped(v).filter(|d| matches!(d.vt(), 9 | 13)).map_or(0, |d| d.bits() as i64),
            v if is_object(v) => self.eval_prop(v.clone(), "Ptr")?.as_int()?,
            v => v.as_int().unwrap_or(0),
        };
        if (0..65536).contains(&object) {
            let extra = if is_object(&args[1]) { describe(&args[1]) } else { args[1].as_text() };
            return Err(bad_parameter("ComCall", 2, &extra));
        }
        let returned = self.return_type(&args[2..], "HRESULT")?;
        let method = unsafe { *(*(object as usize as *const *const usize)).add(index as usize) };
        let names = names.get(2..).unwrap_or_default();
        self.call_address(Ok(method as *const std::ffi::c_void), false, Some(object as usize), &args[2..], names, omitted, 2, returned)
    }

    fn return_type(&self, args: &[Value], usual: &str) -> Result<Kind, Thrown> {
        let written = match args.last().filter(|_| args.len() % 2 == 1) {
            Some(Value::Str(text)) => text.as_str(),
            Some(_) => "?",
            None => usual,
        };
        Kind::returned(written).ok_or_else(|| error_of("ValueError", "Invalid return type.".into()))
    }

    /// `skipped`: what goes before the first type, for `omitted`.
    #[allow(clippy::too_many_arguments)]
    fn call_address(
        &mut self,
        address: Result<*const std::ffi::c_void, Thrown>,
        cdecl: bool,
        this: Option<usize>,
        args: &[Value],
        names: &[Option<String>],
        omitted: &[usize],
        skipped: usize,
        returned: Kind,
    ) -> Result<Value, Thrown> {
        let mut slots = Vec::with_capacity(args.len() / 2);
        for (i, pair) in args.chunks_exact(2).enumerate() {
            if omitted.iter().any(|o| *o == skipped + i * 2 || *o == skipped + i * 2 + 1) {
                return Err(error_of("Error", "Missing a required parameter.".into()));
            }
            let kind = match &pair[0] {
                Value::Str(text) => Kind::parse(text),
                _ => None,
            };
            let kind = kind.ok_or_else(|| error_of("ValueError", "Invalid arg type.".into()))?;
            slots.push(self.slot(kind, &pair[1], names.get(i * 2 + 1).cloned().flatten())?);
        }
        let address = address?;
        let mut words: Vec<usize> = this.into_iter().collect();
        for slot in &mut slots {
            let text = match slot.kind.base {
                Base::Str => Some(slot.wide.as_mut_ptr() as usize),
                Base::AStr => Some(slot.ansi.as_mut_ptr() as usize),
                _ => None,
            };
            if let Some(text) = text {
                *slot.bits = text as u64;
            }
            if slot.kind.by_address {
                words.push(&mut *slot.bits as *mut u64 as usize);
            } else {
                words.push(*slot.bits as usize);
                if usize::BITS == 32 && slot.kind.size() == 8 {
                    words.push((*slot.bits >> 32) as usize);
                }
            }
        }
        // A callback the function makes right away (`EnumWindows`,
        // `SendMessage` to a subclassed window) runs on this thread.
        let previous = CURRENT.with(|c| c.replace(self as *mut Interpreter));
        let float = !returned.by_address && matches!(returned.base, Base::Float | Base::Double);
        let last_error = self.last_error;
        let mut outcome = Err(0);
        let mut code = 0;
        let call = || unsafe {
            ark_win::SetLastError(last_error);
            outcome = foreign::call(address, &words, float);
            code = ark_win::GetLastError();
        };
        // On the thread of its window, as in AHK, that has only one: some
        // functions want it (`SetWindowSubclass`, `SetTimer`, `AnimateWindow`).
        let window = if this.is_none() { words.first().copied().unwrap_or(0) } else { 0 } as ark_win::HWND;
        lending(self as *mut Interpreter, false, || ark_gui::native::on_its_thread(window, call));
        CURRENT.with(|c| c.set(previous));
        self.last_error = code;
        let result = outcome.map_err(|code| error_about("Error", "An exception was thrown.", &format!("{code:#x}")))?;
        if result.left != 0 && !cdecl {
            let why = if result.left > 0 { "Parameter list too large, or call requires CDecl." } else { "Parameter list too small." };
            return Err(error_about("Error", why, &result.left.to_string()));
        }
        // In 32 bits both types come back as a `double`.
        let bits = match returned.base {
            Base::Float if float && usize::BITS == 32 => (f64::from_bits(result.float) as f32).to_bits() as u64,
            _ if float => result.float,
            _ => result.int,
        };
        let value = match bits as usize {
            0 if returned.by_address => Value::Int(0),
            at if returned.by_address => returned.decode(unsafe { read_bits(at, returned.size()) }),
            _ => returned.decode(bits),
        };
        // After: the text it gives may be the one of an argument.
        for slot in slots {
            self.take_back(slot)?;
        }
        match value {
            Value::Int(code) if returned.base == Base::HResult && code < 0 => {
                let e = ark_win::com::ComError::new(code as i32);
                let mut thrown = error_of("OSError", format!("(0x{:08X}) {}", code as u32, e.message));
                if let Value::Error(error) = &mut thrown.value {
                    Arc::make_mut(error).number = Some(code as u32);
                }
                Err(thrown)
            }
            value => Ok(value),
        }
    }

    fn slot(&mut self, kind: Kind, value: &Value, name: Option<String>) -> Result<Slot, Thrown> {
        let mut slot = Slot { kind, target: Target::Nowhere, bits: Box::new(0), wide: Vec::new(), ansi: Vec::new() };
        let mut value = value.clone();
        let is_text = matches!(kind.base, Base::Str | Base::AStr);
        match var_of(&value) {
            Some(cell) if kind.by_address || kind.base == Base::Str => {
                value = match unshared(&cell) {
                    None | Some(Value::Null) if is_text => Value::Str(String::new()),
                    None | Some(Value::Null) => return Err(self.not_assigned(&name.unwrap_or_default())),
                    // The text of a number is what the function gets.
                    Some(v @ (Value::Int(_) | Value::Num(_) | Value::Bool(_))) if is_text => Value::Str(v.as_text()),
                    Some(v) => v,
                };
                slot.target = Target::Ref(cell);
            }
            _ if kind.base == Base::Ptr && !(kind.by_address && kind.unsigned) && is_object(&value) => {
                let object = value;
                value = match wrapped(&object).filter(|d| matches!(d.vt(), 9 | 13)) {
                    Some(d) => Value::Int(d.bits() as i64),
                    None => match self.eval_prop(object.clone(), "Ptr")? {
                        v @ Value::Int(_) => v,
                        _ => return Err(error_about("TypeError", "Type mismatch.", "Ptr")),
                    },
                };
                if kind.by_address {
                    slot.target = Target::Object(object);
                }
            }
            _ => {}
        }
        if !is_text {
            *slot.bits = kind.encode(&value)?;
            return Ok(slot);
        }
        let Value::Str(text) = &value else { return Err(expected("String", &value)) };
        if kind.base == Base::AStr {
            slot.ansi = ark_win::to_ansi(text);
            slot.ansi.push(0);
            return Ok(slot);
        }
        if let (Target::Nowhere, false, Some(name)) = (&slot.target, kind.by_address, name) {
            slot.target = Target::Var(name);
        }
        slot.wide = text.utf16().chain(Some(0)).collect();
        if !matches!(slot.target, Target::Nowhere) {
            slot.wide.reserve(ROOM.max(self.str_capacity));
        }
        Ok(slot)
    }

    /// What the function left in the arguments goes to the variables.
    fn take_back(&mut self, slot: Slot) -> Result<(), Thrown> {
        let Slot { kind, target, bits, wide, ansi } = slot;
        if matches!(target, Target::Nowhere) {
            return Ok(());
        }
        let value = match kind.base {
            Base::Str if !kind.by_address => {
                let new = unsafe { wide_at(wide.as_ptr() as usize) };
                // As it was: up to a NUL of the text itself too.
                if ark_win::from_utf16(&wide[..wide.len() - 1]) == new {
                    return Ok(());
                }
                Value::Str(new)
            }
            // The function may have left another text.
            Base::Str | Base::AStr if [wide.as_ptr() as usize, ansi.as_ptr() as usize].contains(&(*bits as usize)) => return Ok(()),
            _ => kind.decode(*bits),
        };
        match target {
            Target::Ref(Value::Cell(cell)) => *lock(&cell) = Some(value),
            Target::Var(name) => self.set_var(&name, value),
            Target::Object(object) => self.set_prop(object, "Ptr", value)?,
            _ => {}
        }
        Ok(())
    }
}

unsafe fn read_bits(at: usize, size: usize) -> u64 {
    let mut bytes = [0u8; 8];
    std::ptr::copy_nonoverlapping(at as *const u8, bytes.as_mut_ptr(), size);
    u64::from_le_bytes(bytes)
}

/// `Parameter #1 of ComCall requires an Integer, but received a String.`
fn wrong_type(n: usize, what: &str, wanted: &str, got: &Value) -> Thrown {
    let message = format!("Parameter #{n} of {what} requires {wanted}, but received {}.", what_it_got(got));
    error_in(what, "TypeError", &message, &extra_of(got))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn types() {
        let of = |t: &str| Kind::parse(t).map(|k| (k.base, k.unsigned, k.by_address));
        assert_eq!(of("UInt"), Some((Base::Int, true, false)));
        assert_eq!(of("Ptr"), Some((Base::Ptr, false, false)));
        assert_eq!(of("PtrP"), Some((Base::Ptr, false, true)));
        assert_eq!(of("int *"), Some((Base::Int, false, true)));
        for wrong in ["", "Int ", " Int", "Int**", "Int*x", "UStr", "HWND", "P", "HRESULT", "Cdecl"] {
            assert_eq!(of(wrong), None, "{wrong}");
        }
        assert_eq!(Kind::returned("CDecl").map(|k| k.base), Some(Base::Int));
        assert_eq!(Kind::returned("Cdecl HRESULT").map(|k| k.base), Some(Base::HResult));
        assert_eq!(Kind::returned(""), None);
    }
}
