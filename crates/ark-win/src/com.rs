//! COM objects through `IDispatch` (Excel, Word, ADO, …), typed values, arrays
//! and events: what `ComObject`, `ComValue`, `ComObjArray` and `ComObjConnect`
//! use. No external crates.
//!
//! Everything runs in the multithreaded apartment (MTA): a thread of its own
//! keeps it open and the others are inside without initializing anything, so an
//! object made in a hotkey works in a window, and the dialogs of Windows can
//! ask for their own apartment on the thread that opens them.

use crate::Utf16;
use std::any::Any;
use std::ffi::c_void;
use std::sync::atomic::{AtomicU16, AtomicU32, AtomicU64, Ordering::SeqCst};
use std::sync::{Mutex, OnceLock};

pub(crate) type Ptr = *mut c_void;

#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Guid(pub u32, pub u16, pub u16, pub [u8; 8]);

const fn ole(n: u32) -> Guid {
    Guid(n, 0, 0, [0xC0, 0, 0, 0, 0, 0, 0, 0x46])
}
const IID_NULL: Guid = Guid(0, 0, 0, [0; 8]);
const IID_UNKNOWN: Guid = ole(0);
pub const IID_DISPATCH: Guid = ole(0x00020400);
const IID_ENUMVARIANT: Guid = ole(0x00020404);
const IID_PROVIDE_CLASS_INFO: Guid = Guid(0xB196B283, 0xBAB4, 0x101A, [0xB6, 0x9C, 0, 0xAA, 0, 0x34, 0x1D, 7]);
const IID_CONNECTION_POINTS: Guid = Guid(0xB196B284, 0xBAB4, 0x101A, [0xB6, 0x9C, 0, 0xAA, 0, 0x34, 0x1D, 7]);
const IID_SERVICE_PROVIDER: Guid = Guid(0x6D5140C1, 0x7436, 0x11CE, [0x80, 0x34, 0, 0xAA, 0, 0x60, 9, 0xFA]);

const E_NOTIMPL: i32 = 0x8000_4001_u32 as i32;
const E_NOINTERFACE: i32 = 0x8000_4002_u32 as i32;
pub const DISP_E_MEMBERNOTFOUND: i32 = 0x8002_0003_u32 as i32;
const DISP_E_PARAMNOTFOUND: i32 = 0x8002_0004_u32 as i32;
pub const DISP_E_TYPEMISMATCH: i32 = 0x8002_0005_u32 as i32;
pub const DISP_E_UNKNOWNNAME: i32 = 0x8002_0006_u32 as i32;
const DISP_E_BADVARTYPE: i32 = 0x8002_0008_u32 as i32;
pub const DISP_E_EXCEPTION: i32 = 0x8002_0009_u32 as i32;
const DISP_E_BADPARAMCOUNT: i32 = 0x8002_000E_u32 as i32;
const RPC_E_CALL_REJECTED: i32 = 0x8001_0001_u32 as i32;

/// The default member: `books[1]` with `Books` a collection.
pub const DISPID_VALUE: i32 = 0;
const DISPID_PROPERTYPUT: i32 = -3;
pub const DISPID_NEWENUM: i32 = -4;

pub const CALL: u16 = 1;
pub const READ: u16 = 2;
const GET: u16 = CALL | READ;
pub const PUT: u16 = 4;
pub const PUTREF: u16 = 8;
const LCID: u32 = 0x0400; // the user's, as AutoHotkey

pub(crate) const VT_EMPTY: u16 = 0;
const VT_NULL: u16 = 1;
const VT_I4: u16 = 3;
const VT_R8: u16 = 5;
pub const VT_BSTR: u16 = 8;
pub const VT_DISPATCH: u16 = 9;
const VT_ERROR: u16 = 10;
const VT_BOOL: u16 = 11;
const VT_VARIANT: u16 = 12;
pub const VT_UNKNOWN: u16 = 13;
const VT_DECIMAL: u16 = 14;
const VT_I8: u16 = 20;
pub const VT_ARRAY: u16 = 0x2000;
pub const VT_BYREF: u16 = 0x4000;
/// `F_OWNVALUE`: the text or the array goes away with its wrapper.
const OWN: u16 = 1;

/// 16 bytes on x86 and 24 on x64, as the `VARIANT` of Windows.
#[repr(C)]
pub(crate) struct Variant {
    vt: u16,
    reserved: [u16; 3],
    data: u64,
    #[cfg(target_pointer_width = "64")]
    extra: u64,
}

#[repr(C)]
struct DispParams {
    args: *mut Variant,
    named: *mut i32,
    count: u32,
    named_count: u32,
}

#[repr(C)]
struct ExcepInfo {
    code: u16,
    reserved: u16,
    source: *mut u16,
    description: *mut u16,
    help_file: *mut u16,
    help_context: u32,
    reserved_ptr: Ptr,
    deferred: Option<unsafe extern "system" fn(*mut ExcepInfo) -> i32>,
    scode: i32,
}

#[repr(C)]
struct TypeAttr {
    guid: Guid,
    ids: [i32; 4],
    schema: Ptr,
    size: u32,
    kind: u32,
    functions: u16,
    variables: u16,
    interfaces: u16,
}

#[link(name = "ole32")]
extern "system" {
    fn CoInitializeEx(reserved: Ptr, coinit: u32) -> i32;
    fn CLSIDFromProgID(name: *const u16, clsid: *mut Guid) -> i32;
    fn CLSIDFromString(text: *const u16, clsid: *mut Guid) -> i32;
    fn StringFromGUID2(id: *const Guid, text: *mut u16, max: i32) -> i32;
    pub(crate) fn CoCreateInstance(clsid: *const Guid, outer: Ptr, context: u32, iid: *const Guid, out: *mut Ptr) -> i32;
    fn CoGetObject(name: *const u16, options: Ptr, iid: *const Guid, out: *mut Ptr) -> i32;
    fn OleInitialize(reserved: *mut c_void) -> i32;
    fn CoMarshalInterThreadInterfaceInStream(iid: *const Guid, object: Ptr, stream: *mut Ptr) -> i32;
    fn CoGetInterfaceAndReleaseStream(stream: Ptr, iid: *const Guid, out: *mut Ptr) -> i32;
}

#[repr(C)]
struct Bound {
    count: u32,
    first: i32,
}

#[link(name = "oleaut32")]
extern "system" {
    fn GetActiveObject(clsid: *const Guid, reserved: Ptr, out: *mut Ptr) -> i32;
    pub(crate) fn SysAllocStringLen(text: *const u16, len: u32) -> *mut u16;
    fn SysStringLen(text: *const u16) -> u32;
    pub(crate) fn SysFreeString(text: *mut u16);
    fn VariantClear(v: *mut Variant) -> i32;
    fn VariantCopy(dst: *mut Variant, src: *const Variant) -> i32;
    fn VariantCopyInd(dst: *mut Variant, src: *const Variant) -> i32;
    fn VariantChangeTypeEx(dst: *mut Variant, src: *const Variant, lcid: u32, flags: u16, vt: u16) -> i32;
    fn SafeArrayCreate(vt: u16, dims: u32, bounds: *const Bound) -> Ptr;
    fn SafeArrayDestroy(array: Ptr) -> i32;
    fn SafeArrayCopy(array: Ptr, out: *mut Ptr) -> i32;
    fn SafeArrayGetDim(array: Ptr) -> u32;
    fn SafeArrayGetElemsize(array: Ptr) -> u32;
    fn SafeArrayGetLBound(array: Ptr, dim: u32, out: *mut i32) -> i32;
    fn SafeArrayGetUBound(array: Ptr, dim: u32, out: *mut i32) -> i32;
    fn SafeArrayGetElement(array: Ptr, at: *const i32, out: Ptr) -> i32;
    fn SafeArrayPutElement(array: Ptr, at: *const i32, value: *const c_void) -> i32;
}

/// A value that goes into a COM object or comes out of it.
#[derive(Debug)]
pub enum ComValue {
    Empty,
    /// An omitted argument: `books.Open(path, , true)`.
    Missing,
    Int(i64),
    Num(f64),
    Bool(bool),
    Str(String),
    /// An object, an array, a reference or a typed value.
    Object(Dispatch),
}

/// What failed in a COM call: the code and a text to show.
#[derive(Debug)]
pub struct ComError {
    pub code: i32,
    pub message: String,
}

impl ComError {
    pub fn new(code: i32) -> Self {
        // The text of the code, in the language of Windows, or none.
        let text = std::io::Error::from_raw_os_error(code).to_string();
        let message = text.split(" (os error").next().unwrap_or("").trim().to_string();
        let message = if text.contains("FormatMessageW()") { String::new() } else { message };
        ComError { code, message }
    }

    /// The property exists but does not take those arguments: try its item.
    fn is_arg_mismatch(&self) -> bool {
        matches!(self.code, DISP_E_BADPARAMCOUNT | DISP_E_MEMBERNOTFOUND)
    }
}

pub(crate) fn check(hr: i32) -> Result<(), ComError> {
    if hr < 0 { Err(ComError::new(hr)) } else { Ok(()) }
}

/// Method `index` of the virtual table of a COM pointer.
pub(crate) unsafe fn method(p: Ptr, index: usize) -> *const c_void {
    *(*(p as *const *const *const c_void)).add(index)
}

/// `vcall!(p, 7, a: T, b: U)`: that method with those arguments.
macro_rules! vcall {
    ($p:expr, $index:expr $(, $arg:expr => $t:ty)*) => {{
        let p: Ptr = $p;
        let f: unsafe extern "system" fn(Ptr $(, $t)*) -> i32 = std::mem::transmute(method(p, $index));
        f(p $(, $arg)*)
    }};
}

unsafe fn query(p: Ptr, iid: &Guid) -> Result<Ptr, ComError> {
    let mut out = std::ptr::null_mut();
    check(vcall!(p, 0, iid => *const Guid, &mut out => *mut Ptr))?;
    Ok(out)
}

unsafe fn add_ref(p: Ptr) {
    vcall!(p, 1);
}

pub(crate) unsafe fn release(p: Ptr) {
    vcall!(p, 2);
}

/// A pointer released when it goes.
struct Com(Ptr);

impl Com {
    unsafe fn query(p: Ptr, iid: &Guid) -> Result<Com, ComError> {
        query(p, iid).map(Com)
    }

    /// What a method leaves in its last argument.
    unsafe fn get(f: impl FnOnce(*mut Ptr) -> i32) -> Result<Com, ComError> {
        let mut out = std::ptr::null_mut();
        check(f(&mut out))?;
        if out.is_null() { Err(ComError::new(E_NOINTERFACE)) } else { Ok(Com(out)) }
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        unsafe { release(self.0) }
    }
}

unsafe fn read_bstr(b: *const u16) -> String {
    if b.is_null() {
        return String::new();
    }
    crate::from_utf16(std::slice::from_raw_parts(b, SysStringLen(b) as usize))
}

unsafe fn text_at(p: *const u16) -> String {
    let len = (0..).take_while(|i| *p.add(*i) != 0).count();
    crate::from_utf16(std::slice::from_raw_parts(p, len))
}

unsafe fn take_bstr(b: *mut u16) -> String {
    let text = read_bstr(b);
    SysFreeString(b);
    text
}

fn bstr(s: &str) -> *mut u16 {
    let w: Vec<u16> = s.utf16().collect();
    unsafe { SysAllocStringLen(w.as_ptr(), w.len() as u32) }
}

impl Variant {
    pub(crate) fn new(vt: u16, data: u64) -> Self {
        Variant {
            vt,
            reserved: [0; 3],
            data,
            #[cfg(target_pointer_width = "64")]
            extra: 0,
        }
    }

    fn pointer(&self) -> Ptr {
        self.data as usize as Ptr
    }

    /// It takes what the variant has, which is left empty.
    pub(crate) fn to_value(&mut self) -> Result<ComValue, ComError> {
        let data = self.data;
        Ok(match self.vt {
            VT_EMPTY | VT_NULL => ComValue::Empty,
            VT_BOOL => ComValue::Bool(data as u16 != 0),
            4 => ComValue::Num(f32::from_bits(data as u32) as f64),
            VT_R8 => ComValue::Num(f64::from_bits(data)),
            2 => ComValue::Int(data as i16 as i64),
            VT_I4 => ComValue::Int(data as i32 as i64),
            16 => ComValue::Int(data as i8 as i64),
            17 => ComValue::Int(data as u8 as i64),
            18 => ComValue::Int(data as u16 as i64),
            19 => ComValue::Int(data as u32 as i64),
            VT_I8 | 21 => ComValue::Int(data as i64),
            VT_BSTR => ComValue::Str(unsafe { read_bstr(self.pointer() as *const u16) }),
            VT_DISPATCH | VT_UNKNOWN if self.pointer().is_null() => ComValue::Empty,
            VT_ERROR if data as u32 as i32 == DISP_E_PARAMNOTFOUND => ComValue::Missing,
            vt if vt < VT_ARRAY && !matches!(vt, VT_DISPATCH | VT_UNKNOWN | VT_ERROR) => {
                let mut out = Variant::new(VT_EMPTY, 0);
                if unsafe { VariantChangeTypeEx(&mut out, self, LCID, 0, VT_BSTR) } >= 0 {
                    return out.to_value();
                }
                self.keep()
            }
            _ => self.keep(),
        })
    }

    fn keep(&mut self) -> ComValue {
        let (vt, data) = (std::mem::replace(&mut self.vt, VT_EMPTY), self.data);
        ComValue::Object(Dispatch::own(vt, data, if matches!(vt, VT_DISPATCH | VT_UNKNOWN) { 0 } else { OWN }))
    }
}

impl Drop for Variant {
    fn drop(&mut self) {
        unsafe { VariantClear(self) };
    }
}

/// The arguments of a call, on loan: only the texts made for it are freed.
struct Args(Vec<std::mem::ManuallyDrop<Variant>>, Vec<bool>);

impl Args {
    fn push(&mut self, v: &ComValue) {
        let (vt, data, made) = match v {
            ComValue::Empty => (VT_EMPTY, 0, false),
            ComValue::Missing => (VT_ERROR, DISP_E_PARAMNOTFOUND as u32 as u64, false),
            ComValue::Int(n) => match i32::try_from(*n) {
                Ok(n) => (VT_I4, n as u32 as u64, false),
                Err(_) => (VT_I8, *n as u64, false),
            },
            ComValue::Num(n) => (VT_R8, n.to_bits(), false),
            ComValue::Bool(b) => (VT_BOOL, if *b { 0xFFFF } else { 0 }, false),
            ComValue::Str(s) => (VT_BSTR, bstr(s) as usize as u64, true),
            ComValue::Object(d) => (d.vt, d.data(), false),
        };
        self.0.push(std::mem::ManuallyDrop::new(Variant::new(vt, data)));
        self.1.push(made);
    }

    fn one(v: &ComValue) -> Args {
        let mut a = Args(Vec::new(), Vec::new());
        a.push(v);
        a
    }
}

impl Drop for Args {
    fn drop(&mut self) {
        for (v, _) in self.0.iter_mut().zip(&self.1).filter(|(_, made)| **made) {
            unsafe { std::mem::ManuallyDrop::drop(v) };
        }
    }
}

/// `value` as the type `vt` asks for.
fn coerce(value: &ComValue, vt: u16) -> Result<Variant, ComError> {
    if vt == VT_BOOL {
        let on = match value {
            ComValue::Empty | ComValue::Missing => false,
            ComValue::Int(n) => *n != 0,
            ComValue::Num(n) => *n != 0.0,
            ComValue::Bool(b) => *b,
            ComValue::Str(s) => !s.is_empty() && s.parse::<f64>() != Ok(0.0),
            ComValue::Object(_) => true,
        };
        return Ok(Variant::new(VT_BOOL, if on { 0xFFFF } else { 0 }));
    }
    if let (VT_ERROR, ComValue::Int(n)) = (vt, value) {
        return Ok(Variant::new(vt, *n as u64));
    }
    let given = Args::one(value);
    let mut out = Variant::new(VT_EMPTY, 0);
    check(unsafe {
        match vt == VT_VARIANT || given.0[0].vt == vt {
            true => VariantCopy(&mut out, &*given.0[0]),
            false => VariantChangeTypeEx(&mut out, &*given.0[0], LCID, 0, vt),
        }
    })?;
    Ok(out)
}

/// A COM value the script keeps: an object with its reference, or the type and
/// the bits of `ComValue`.
pub struct Dispatch {
    vt: u16,
    data: AtomicU64,
    flags: AtomicU16,
    sink: Mutex<Option<Connection>>,
}

// Every thread that uses it is in the MTA (see above).
unsafe impl Send for Dispatch {}
unsafe impl Sync for Dispatch {}

impl std::fmt::Debug for Dispatch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "ComValue({}, {:#x})", self.vt, self.data())
    }
}

/// Live pointers, one for each reference: what `release_all` lets go.
static LIVE: Mutex<Vec<usize>> = Mutex::new(Vec::new());

fn live() -> std::sync::MutexGuard<'static, Vec<usize>> {
    LIVE.lock().unwrap_or_else(|e| e.into_inner())
}

impl Clone for Dispatch {
    /// An object has one more reference; anything else is on loan.
    fn clone(&self) -> Self {
        if self.is_object() {
            unsafe { add_ref(self.pointer()) };
        }
        Dispatch::own(self.vt, self.data(), 0)
    }
}

impl Drop for Dispatch {
    fn drop(&mut self) {
        let own = self.flags() & OWN != 0;
        if self.is_object() {
            self.disconnect();
            let mut list = live();
            if let Some(i) = list.iter().rposition(|p| *p == self.data() as usize) {
                list.swap_remove(i);
                drop(list); // letting an object go may let others go
                unsafe { release(self.pointer()) };
            }
        } else if own && self.vt & (VT_BYREF | VT_ARRAY) == VT_ARRAY {
            unsafe { SafeArrayDestroy(self.pointer()) };
        } else if own && self.vt == VT_BSTR {
            unsafe { SysFreeString(self.pointer() as *mut u16) };
        }
    }
}

/// Let everything go before the process ends. Without it, an Excel the script
/// already told to `Quit` stays in memory for minutes.
pub fn release_all() {
    let list = std::mem::take(&mut *live());
    for p in list {
        unsafe { release(p as Ptr) };
    }
}

pub fn start_com() {
    static STARTED: OnceLock<()> = OnceLock::new();
    STARTED.get_or_init(|| {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            unsafe { CoInitializeEx(std::ptr::null_mut(), 0) };
            let _ = tx.send(());
            loop {
                std::thread::park();
            }
        });
        let _ = rx.recv();
    });
}

/// `{...}` or the name of a program.
pub fn guid(name: &str) -> Result<Guid, ComError> {
    let w = crate::wide(name);
    let mut id = IID_NULL;
    check(unsafe {
        if name.starts_with('{') {
            CLSIDFromString(w.as_ptr(), &mut id)
        } else {
            CLSIDFromProgID(w.as_ptr(), &mut id)
        }
    })?;
    Ok(id)
}

fn guid_text(id: &Guid) -> String {
    let mut text = [0u16; 40];
    let n = unsafe { StringFromGUID2(id, text.as_mut_ptr(), 40) };
    crate::from_utf16(&text[..(n - 1).max(0) as usize])
}

fn made(p: Ptr, iid: &Guid) -> Dispatch {
    let vt = if *iid == IID_DISPATCH { VT_DISPATCH } else { VT_UNKNOWN };
    Dispatch::own(vt, p as usize as u64, 0)
}

/// `ComObject("Excel.Application")`: a new object, asked for the interface
/// `iid` (`IDispatch` without it).
pub fn create(name: &str, iid: Option<&str>) -> Result<Dispatch, ComError> {
    start_com();
    let id = guid(name)?;
    let iid = iid.map_or(Ok(IID_DISPATCH), guid)?;
    let mut p = std::ptr::null_mut();
    // In this process (1) or in a program of its own (4).
    check(unsafe { CoCreateInstance(&id, std::ptr::null_mut(), 1 | 4, &iid, &mut p) })?;
    Ok(made(p, &iid))
}

/// `ComObjActive("Excel.Application")`: the one already open.
pub fn active(name: &str) -> Result<Dispatch, ComError> {
    start_com();
    let id = guid(name)?;
    unsafe {
        let p = Com::get(|out| GetActiveObject(&id, std::ptr::null_mut(), out))?;
        Ok(made(query(p.0, &IID_DISPATCH)?, &IID_DISPATCH))
    }
}

/// `ComObjGet("winmgmts:")` or `ComObjGet("C:\book.xlsx")`.
pub fn get_object(name: &str) -> Result<Dispatch, ComError> {
    start_com();
    let w = crate::wide(name);
    let mut p = std::ptr::null_mut();
    check(unsafe { CoGetObject(w.as_ptr(), std::ptr::null_mut(), &IID_DISPATCH, &mut p) })?;
    Ok(made(p, &IID_DISPATCH))
}

/// `ComObjFromPtr(p)`: it takes the reference `p` has.
///
/// # Safety
/// `p` must be an interface pointer.
pub unsafe fn from_pointer(p: usize) -> Dispatch {
    start_com();
    let p = p as Ptr;
    match query(p, &IID_DISPATCH) {
        Ok(d) => {
            release(p);
            made(d, &IID_DISPATCH)
        }
        Err(_) => made(p, &IID_UNKNOWN),
    }
}

/// `ComObjQuery(obj, service?, iid)`.
///
/// # Safety
/// `p` must be an interface pointer.
pub unsafe fn query_pointer(p: usize, service: Option<&str>, iid: &str) -> Result<Dispatch, ComError> {
    let service = service.map(guid).transpose()?;
    let iid = guid(iid)?;
    let found = match service {
        None => query(p as Ptr, &iid)?,
        Some(sid) => {
            let provider = Com::query(p as Ptr, &IID_SERVICE_PROVIDER)?;
            let mut out = std::ptr::null_mut();
            check(vcall!(provider.0, 3, &sid => *const Guid, &iid => *const Guid, &mut out => *mut Ptr))?;
            out
        }
    };
    Ok(made(found, &iid))
}

/// `ComValue(vt, value, flags)`.
pub fn typed(vt: u16, value: &ComValue, flags: Option<u16>) -> Result<Dispatch, ComError> {
    let converts = matches!(vt, 2..=7 | VT_BOOL | VT_VARIANT | VT_DECIMAL | 16..=23);
    let (data, own) = match value {
        ComValue::Int(n) if !converts => (*n as u64, 0),
        _ if vt < 2 => (0, 0),
        // AutoHotkey keeps the first bytes of the `VARIANT`: its type.
        _ if vt == VT_VARIANT => (Args::one(value).0[0].vt as u64, 0),
        ComValue::Object(d) if d.vt == vt && d.is_object() => {
            unsafe { add_ref(d.pointer()) };
            (d.data(), 0)
        }
        _ => {
            let v = std::mem::ManuallyDrop::new(coerce(value, vt)?);
            (v.data, if vt == VT_BSTR { OWN } else { 0 })
        }
    };
    if vt == VT_DISPATCH || vt == VT_UNKNOWN {
        start_com();
    }
    Ok(Dispatch::own(vt, data, flags.unwrap_or(own)))
}

/// `ComObjArray(vt, count1, count2, …)`. `None`: there are no arrays of that
/// type; an error is one of memory.
pub fn array(vt: u16, counts: &[u32]) -> Option<Dispatch> {
    let bounds: Vec<Bound> = counts.iter().map(|n| Bound { count: *n, first: 0 }).collect();
    let p = unsafe { SafeArrayCreate(vt, bounds.len() as u32, bounds.as_ptr()) };
    (!p.is_null()).then(|| Dispatch::own(vt | VT_ARRAY, p as usize as u64, OWN))
}

/// A type an array may have.
pub fn array_type(vt: i64) -> bool {
    matches!(vt, 2..=14 | 16..=23)
}

impl Dispatch {
    /// It keeps the reference that comes with it.
    fn own(vt: u16, data: u64, flags: u16) -> Self {
        let d = Dispatch { vt, data: AtomicU64::new(data), flags: AtomicU16::new(flags), sink: Mutex::new(None) };
        if d.is_object() {
            live().push(data as usize);
        }
        d
    }

    /// Where the object is.
    pub fn address(&self) -> usize {
        self.data() as usize
    }

    pub fn vt(&self) -> u16 {
        self.vt
    }

    fn data(&self) -> u64 {
        self.data.load(SeqCst)
    }

    pub fn bits(&self) -> i64 {
        self.data() as i64
    }

    fn pointer(&self) -> Ptr {
        self.data() as usize as Ptr
    }

    /// `ComValue(13, 0).Ptr := p`: it keeps the reference `p` has.
    pub fn fill(&self, p: usize) {
        self.data.store(p as u64, SeqCst);
        if self.is_object() {
            live().push(p);
        }
    }

    pub fn is_object(&self) -> bool {
        matches!(self.vt, VT_DISPATCH | VT_UNKNOWN) && self.data() != 0
    }

    pub fn flags(&self) -> u16 {
        self.flags.load(SeqCst)
    }

    pub fn set_flags(&self, flags: u16) {
        self.flags.store(flags, SeqCst);
    }

    /// The object of the script this one is, if it came back.
    pub fn host(&self) -> Option<&dyn Any> {
        if self.vt != VT_DISPATCH {
            return None;
        }
        unsafe { host_of(self.pointer()).map(|h| h.host.as_any()) }
    }

    fn id_of(&self, name: &str) -> Result<i32, ComError> {
        let w = crate::wide(name);
        let names = [w.as_ptr()];
        let mut id = 0;
        check(retry(|| unsafe {
            vcall!(self.pointer(), 5, &IID_NULL => *const Guid, names.as_ptr() => *const *const u16, 1 => u32, LCID => u32,
                &mut id => *mut i32)
        }))?;
        Ok(id)
    }

    /// A new property, in the objects that take them (`IDispatchEx`).
    fn new_id(&self, name: &str) -> Option<i32> {
        const IID_DISPATCH_EX: Guid = Guid(0xA6EF9860, 0xC720, 0x11D0, [0x93, 0x37, 0, 0xA0, 0xC9, 0x0D, 0xCA, 0xA9]);
        const ENSURE_ANY_CASE: u32 = 2 | 8;
        unsafe {
            let ex = Com::query(self.pointer(), &IID_DISPATCH_EX).ok()?;
            let bstr = bstr(name);
            let mut id = 0;
            let hr = vcall!(ex.0, 7, bstr => *mut u16, ENSURE_ANY_CASE => u32, &mut id => *mut i32);
            SysFreeString(bstr);
            (hr >= 0).then_some(id)
        }
    }

    fn invoke(&self, id: i32, flags: u16, args: &[ComValue]) -> Result<Variant, ComError> {
        // COM gets the arguments the other way round.
        let mut list = Args(Vec::new(), Vec::new());
        args.iter().rev().for_each(|a| list.push(a));
        let mut put = DISPID_PROPERTYPUT;
        let is_put = flags & (PUT | PUTREF) != 0;
        let mut params = DispParams {
            args: list.0.as_mut_ptr() as *mut Variant,
            named: if is_put { &mut put } else { std::ptr::null_mut() },
            count: args.len() as u32,
            named_count: is_put as u32,
        };
        let mut result = Variant::new(VT_EMPTY, 0);
        let mut info: ExcepInfo = unsafe { std::mem::zeroed() };
        let mut bad_arg = 0u32;
        let hr = retry(|| unsafe {
            let out = if is_put { std::ptr::null_mut() } else { &mut result as *mut Variant };
            vcall!(self.pointer(), 6, id => i32, &IID_NULL => *const Guid, LCID => u32, flags => u16, &mut params => *mut DispParams,
                out => *mut Variant, &mut info => *mut ExcepInfo, &mut bad_arg => *mut u32)
        });
        if hr == DISP_E_EXCEPTION {
            return Err(unsafe {
                if let Some(fill) = info.deferred {
                    fill(&mut info);
                }
                let source = take_bstr(info.source);
                take_bstr(info.help_file);
                let text = take_bstr(info.description);
                let mut e = ComError::new(if info.scode != 0 { info.scode } else { hr });
                if !text.is_empty() {
                    e.message += &format!("\n{text}");
                }
                if !source.is_empty() {
                    e.message += &format!("\nSource:\t{source}");
                }
                e
            });
        }
        check(hr)?;
        Ok(result)
    }

    /// Call a method or read a property. If the property does not take those
    /// arguments they go to what it gives: `book.Worksheets(1)`.
    pub fn call(&self, name: &str, args: &[ComValue]) -> Result<ComValue, ComError> {
        let id = self.id_of(name)?;
        // Without arguments a function of JScript would give itself.
        if args.is_empty() {
            if let Ok(mut v) = self.invoke(id, CALL, args) {
                return v.to_value();
            }
        }
        self.read_id(id, args)
    }

    /// `obj.Prop` and `obj.Prop[1]`.
    pub fn read(&self, name: &str, args: &[ComValue]) -> Result<ComValue, ComError> {
        self.read_id(self.id_of(name)?, args)
    }

    fn read_id(&self, id: i32, args: &[ComValue]) -> Result<ComValue, ComError> {
        match self.invoke(id, GET, args) {
            Err(e) if !args.is_empty() && e.is_arg_mismatch() => match self.invoke(id, GET, &[]).ok().map(|mut v| v.to_value()) {
                Some(Ok(ComValue::Object(inner))) if inner.vt == VT_DISPATCH => inner.item(args),
                Some(Ok(ComValue::Object(inner))) if inner.vt & VT_ARRAY != 0 => inner.element(args),
                _ => Err(e),
            },
            r => r?.to_value(),
        }
    }

    /// `obj[key]` or `obj(key)`: the default member.
    pub fn item(&self, args: &[ComValue]) -> Result<ComValue, ComError> {
        self.invoke(DISPID_VALUE, GET, args)?.to_value()
    }

    /// `obj.Name := value`; `args` are the indexes and, at the end, the value.
    pub fn set(&self, name: &str, args: &[ComValue]) -> Result<(), ComError> {
        let id = self.id_of(name).or_else(|e| self.new_id(name).ok_or(e))?;
        match self.put(id, args) {
            Err(e) if args.len() > 1 && e.is_arg_mismatch() => match self.invoke(id, GET, &[]).ok().map(|mut v| v.to_value()) {
                Some(Ok(ComValue::Object(inner))) if inner.vt == VT_DISPATCH => inner.put(DISPID_VALUE, args),
                _ => Err(e),
            },
            r => r,
        }
    }

    /// `obj[key] := value`.
    pub fn set_item(&self, args: &[ComValue]) -> Result<(), ComError> {
        self.put(DISPID_VALUE, args)
    }

    fn put(&self, id: i32, args: &[ComValue]) -> Result<(), ComError> {
        if args.last().is_some_and(|v| matches!(v, ComValue::Object(d) if d.vt == VT_DISPATCH))
            && self.invoke(id, PUTREF, args).is_ok()
        {
            return Ok(());
        }
        self.invoke(id, PUT, args).map(|_| ())
    }

    /// The items of a collection, for `for`.
    pub fn items(&self) -> Result<Items, ComError> {
        let source = self.invoke(DISPID_NEWENUM, GET, &[])?;
        if !matches!(source.vt, VT_UNKNOWN | VT_DISPATCH) || source.pointer().is_null() {
            return Err(ComError::new(DISP_E_MEMBERNOTFOUND));
        }
        unsafe { Com::query(source.pointer(), &IID_ENUMVARIANT).map(Items) }
    }

    // ---- type information ---------------------------------------------

    unsafe fn type_info(&self) -> Result<Com, ComError> {
        let d = Com::query(self.pointer(), &IID_DISPATCH)?;
        Com::get(|out| vcall!(d.0, 4, 0 => u32, LCID => u32, out => *mut Ptr))
    }

    /// The one of its class, or else that of its interface.
    unsafe fn class_info(&self) -> Result<Com, ComError> {
        let provider = Com::query(self.pointer(), &IID_PROVIDE_CLASS_INFO)?;
        Com::get(|out| vcall!(provider.0, 3, out => *mut Ptr))
    }

    /// The name and the identifier of its class or of its interface.
    pub fn type_name(&self, class: bool) -> Option<(String, String)> {
        if !self.is_object() {
            return None;
        }
        unsafe {
            let info = if class { self.class_info() } else { self.type_info() }.ok()?;
            let mut name = std::ptr::null_mut();
            let null = std::ptr::null_mut::<c_void>;
            vcall!(info.0, 12, -1 => i32, &mut name => *mut *mut u16, null() => Ptr, null() => Ptr, null() => Ptr);
            Some((take_bstr(name), guid_text(&attributes(info.0)?.0)))
        }
    }

    // ---- arrays -------------------------------------------------------

    /// First and last index of a dimension, from 1.
    pub fn bounds(&self, dim: u32) -> Result<(i32, i32), ComError> {
        let (mut first, mut last) = (0, 0);
        unsafe {
            check(SafeArrayGetLBound(self.pointer(), dim, &mut first))?;
            check(SafeArrayGetUBound(self.pointer(), dim, &mut last))?;
        }
        Ok((first, last))
    }

    pub fn dims(&self) -> u32 {
        unsafe { SafeArrayGetDim(self.pointer()) }
    }

    pub fn copy(&self) -> Result<Dispatch, ComError> {
        let mut out = std::ptr::null_mut();
        check(unsafe { SafeArrayCopy(self.pointer(), &mut out) })?;
        Ok(Dispatch::own(self.vt, out as usize as u64, OWN))
    }

    pub fn array_get(&self, at: &[i32]) -> Result<ComValue, ComError> {
        // The last dimension goes first in memory, not in the indexes.
        let mut out = Variant::new(VT_EMPTY, 0);
        let vt = self.vt & 0xFFF;
        if vt == VT_VARIANT {
            check(unsafe { SafeArrayGetElement(self.pointer(), at.as_ptr(), &mut out as *mut Variant as Ptr) })?;
        } else {
            if unsafe { SafeArrayGetElemsize(self.pointer()) } > 8 {
                return Err(ComError::new(DISP_E_BADVARTYPE));
            }
            check(unsafe { SafeArrayGetElement(self.pointer(), at.as_ptr(), &mut out.data as *mut u64 as Ptr) })?;
            out.vt = vt;
        }
        out.to_value()
    }

    pub fn array_set(&self, at: &[i32], value: &ComValue) -> Result<(), ComError> {
        let vt = self.vt & 0xFFF;
        if vt == VT_DECIMAL {
            return Err(ComError::new(DISP_E_BADVARTYPE));
        }
        let v = coerce(value, vt)?;
        let from = match vt {
            VT_VARIANT => &v as *const Variant as *const c_void,
            VT_BSTR | VT_DISPATCH | VT_UNKNOWN => v.pointer(),
            _ => &v.data as *const u64 as *const c_void,
        };
        check(unsafe { SafeArrayPutElement(self.pointer(), at.as_ptr(), from) })
    }

    /// `obj.Prop[1]` with `Prop` an array.
    fn element(&self, args: &[ComValue]) -> Result<ComValue, ComError> {
        let at: Vec<i32> = args.iter().map(|a| if let ComValue::Int(n) = a { *n as i32 } else { 0 }).collect();
        if at.len() != self.dims() as usize {
            return Err(ComError::new(DISP_E_BADPARAMCOUNT));
        }
        self.array_get(&at)
    }

    // ---- references ---------------------------------------------------

    /// `ref[]`.
    pub fn ref_get(&self) -> Result<ComValue, ComError> {
        let from = std::mem::ManuallyDrop::new(Variant::new(self.vt, self.data()));
        let mut out = Variant::new(VT_EMPTY, 0);
        check(unsafe { VariantCopyInd(&mut out, &*from) })?;
        out.to_value()
    }

    /// `ref[] := value`.
    pub fn ref_set(&self, value: &ComValue) -> Result<(), ComError> {
        let vt = self.vt & !VT_BYREF;
        let v = coerce(value, vt)?;
        unsafe {
            let to = self.pointer();
            match vt {
                VT_VARIANT => {
                    VariantClear(to as *mut Variant);
                    std::ptr::write(to as *mut Variant, v);
                    return Ok(());
                }
                VT_BSTR => {
                    SysFreeString(*(to as *mut *mut u16));
                    *(to as *mut usize) = v.data as usize;
                }
                VT_DISPATCH | VT_UNKNOWN => {
                    let old = *(to as *mut usize);
                    if old != 0 {
                        release(old as Ptr);
                    }
                    *(to as *mut usize) = v.data as usize;
                }
                16 | 17 => *(to as *mut u8) = v.data as u8,
                2 | VT_BOOL | 18 => *(to as *mut u16) = v.data as u16,
                VT_I4 | 4 | VT_ERROR | 19 | 22 | 23 => *(to as *mut u32) = v.data as u32,
                5..=7 | VT_I8 | 21 => *(to as *mut u64) = v.data,
                _ => return Err(ComError::new(DISP_E_BADVARTYPE)),
            }
            std::mem::forget(v);
        }
        Ok(())
    }

    // ---- events -------------------------------------------------------

    /// `ComObjConnect(obj, …)`: `host` gets the events by their number, and
    /// `EventNames` gives the name of each.
    pub fn connect(&self, make: impl FnOnce(EventNames) -> Box<dyn Host>) -> Result<(), ComError> {
        self.disconnect();
        unsafe {
            let (iid, info) = self.event_source()?;
            let container = Com::query(self.pointer(), &IID_CONNECTION_POINTS)?;
            let point = Com::get(|out| vcall!(container.0, 4, &iid => *const Guid, out => *mut Ptr))?;
            let sink = Com(new_host(make(EventNames(info)), iid));
            let mut cookie = 0u32;
            check(vcall!(point.0, 5, sink.0 => Ptr, &mut cookie => *mut u32))?;
            *self.sink.lock().unwrap_or_else(|e| e.into_inner()) = Some(Connection { point, cookie });
        }
        Ok(())
    }

    pub fn disconnect(&self) {
        let sink = self.sink.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some(c) = sink {
            unsafe { vcall!(c.point.0, 6, c.cookie => u32) };
        }
    }

    /// The interface of the events its class sends.
    unsafe fn event_source(&self) -> Result<(Guid, Com), ComError> {
        if let Ok(provider) = Com::query(self.pointer(), &IID_PROVIDE_CLASS_INFO) {
            if let Ok(class) = Com::get(|out| vcall!(provider.0, 3, out => *mut Ptr)) {
                if let Some(found) = implemented(class.0, 3) {
                    return Ok(found);
                }
            }
        }
        // Without it: the class of the library whose main interface is this one.
        let info = self.type_info()?;
        let mine = attributes(info.0).ok_or_else(|| ComError::new(E_NOINTERFACE))?.0;
        let mut at = 0u32;
        let library = Com::get(|out| vcall!(info.0, 18, out => *mut Ptr, &mut at => *mut u32))?;
        for i in 0..vcall!(library.0, 3) as u32 {
            let mut kind = 0u32;
            vcall!(library.0, 5, i => u32, &mut kind => *mut u32);
            if kind != 5 {
                continue; // TKIND_COCLASS
            }
            let Ok(class) = Com::get(|out| vcall!(library.0, 4, i => u32, out => *mut Ptr)) else { continue };
            if implemented(class.0, 1).is_some_and(|(iid, _)| iid == mine) {
                if let Some(found) = implemented(class.0, 3) {
                    return Ok(found);
                }
            }
        }
        Err(ComError::new(E_NOINTERFACE))
    }
}

/// Identifier and number of interfaces of a type.
unsafe fn attributes(info: Ptr) -> Option<(Guid, u16)> {
    let mut attr: *mut TypeAttr = std::ptr::null_mut();
    if vcall!(info, 3, &mut attr => *mut *mut TypeAttr) < 0 || attr.is_null() {
        return None;
    }
    let found = ((*attr).guid, (*attr).interfaces);
    let free: unsafe extern "system" fn(Ptr, *mut TypeAttr) = std::mem::transmute(method(info, 19));
    free(info, attr);
    Some(found)
}

/// The interface of a class with those flags (1 main, 2 of events).
unsafe fn implemented(class: Ptr, flags: i32) -> Option<(Guid, Com)> {
    for i in 0..attributes(class)?.1 as u32 {
        let mut has = 0;
        if vcall!(class, 9, i => u32, &mut has => *mut i32) < 0 || has & 3 != flags {
            continue;
        }
        let mut reference = 0u32;
        check(vcall!(class, 8, i => u32, &mut reference => *mut u32)).ok()?;
        let info = Com::get(|out| vcall!(class, 14, reference => u32, out => *mut Ptr)).ok()?;
        return Some((attributes(info.0)?.0, info));
    }
    None
}

struct Connection {
    point: Com,
    cookie: u32,
}

/// The names of the events of an object.
pub struct EventNames(Com);

unsafe impl Send for EventNames {}
unsafe impl Sync for EventNames {}

impl EventNames {
    pub fn name(&self, id: i32) -> Option<String> {
        let mut name = std::ptr::null_mut();
        let mut count = 0u32;
        unsafe {
            vcall!(self.0 .0, 7, id => i32, &mut name => *mut *mut u16, 1 => u32, &mut count => *mut u32);
            (count > 0).then(|| take_bstr(name))
        }
    }
}

/// A walk over a collection.
pub struct Items(Com);

unsafe impl Send for Items {}
unsafe impl Sync for Items {}

impl Items {
    pub fn next(&self) -> Result<Option<ComValue>, ComError> {
        let mut v = Variant::new(VT_EMPTY, 0);
        let mut got = 0u32;
        let hr = unsafe { vcall!(self.0 .0, 3, 1 => u32, &mut v => *mut Variant, &mut got => *mut u32) };
        check(hr)?;
        if hr != 0 || got == 0 { Ok(None) } else { v.to_value().map(Some) }
    }
}

// ---- objects of the script, for COM -----------------------------------------

/// What an object of the script answers when a program uses it.
pub trait Host: Send + Sync {
    fn as_any(&self) -> &dyn Any;
    fn id(&self, name: &str) -> Option<i32>;
    /// How many references it has now.
    fn counted(&self, _count: u32) {}
    /// `flags`: `CALL`, `READ`, `PUT`, `PUTREF`. The arguments go in order;
    /// those by reference are an `Object` of a `VT_BYREF` type.
    fn invoke(&self, id: i32, flags: u16, args: Vec<ComValue>) -> Result<ComValue, ComError>;
}

#[repr(C)]
struct HostObject {
    table: *const [usize; 7],
    count: AtomicU32,
    iid: Guid,
    host: Box<dyn Host>,
}

static HOST_TABLE: OnceLock<[usize; 7]> = OnceLock::new();

unsafe extern "system" fn host_query(this: *mut HostObject, iid: *const Guid, out: *mut Ptr) -> i32 {
    if [IID_UNKNOWN, IID_DISPATCH, (*this).iid].contains(&*iid) {
        host_add_ref(this);
        *out = this as Ptr;
        return 0;
    }
    *out = std::ptr::null_mut();
    E_NOINTERFACE
}

unsafe extern "system" fn host_add_ref(this: *mut HostObject) -> u32 {
    let count = (*this).count.fetch_add(1, SeqCst) + 1;
    (*this).host.counted(count);
    count
}

unsafe extern "system" fn host_release(this: *mut HostObject) -> u32 {
    let left = (*this).count.fetch_sub(1, SeqCst) - 1;
    if left > 0 {
        (*this).host.counted(left);
    } else {
        drop(Box::from_raw(this));
    }
    left
}

unsafe extern "system" fn host_info_count(_: *mut HostObject, out: *mut u32) -> i32 {
    *out = 0;
    0
}

unsafe extern "system" fn host_info(_: *mut HostObject, _: u32, _: u32, out: *mut Ptr) -> i32 {
    *out = std::ptr::null_mut();
    E_NOTIMPL
}

unsafe extern "system" fn host_ids(
    this: *mut HostObject, _: *const Guid, names: *const *const u16, count: u32, _: u32, out: *mut i32,
) -> i32 {
    let mut result = 0;
    for i in 0..count as usize {
        let name = text_at(*names.add(i));
        // Only the first is a member; the rest are names of arguments.
        *out.add(i) = match (*this).host.id(&name).filter(|_| i == 0) {
            Some(id) => id,
            None => {
                result = DISP_E_UNKNOWNNAME;
                -1
            }
        };
    }
    result
}

unsafe extern "system" fn host_invoke(
    this: *mut HostObject, id: i32, _: *const Guid, _: u32, flags: u16, params: *mut DispParams, result: *mut Variant,
    info: *mut ExcepInfo, _: *mut u32,
) -> i32 {
    let p = &*params;
    let mut args = Vec::with_capacity(p.count as usize);
    for i in (0..p.count as usize).rev() {
        let v = &*p.args.add(i);
        let mut copy = Variant::new(VT_EMPTY, 0);
        if v.vt & VT_BYREF != 0 {
            args.push(ComValue::Object(Dispatch::own(v.vt, v.data, 0)));
        } else {
            VariantCopy(&mut copy, v);
            match copy.to_value() {
                Ok(v) => args.push(v),
                Err(e) => return e.code,
            }
        }
    }
    match (*this).host.invoke(id, flags, args) {
        Ok(value) => {
            if !result.is_null() {
                let given = Args::one(&value);
                std::ptr::write(result, Variant::new(VT_EMPTY, 0));
                VariantCopy(result, &*given.0[0]);
            }
            0
        }
        Err(e) => {
            if e.code == DISP_E_EXCEPTION && !info.is_null() {
                *info = std::mem::zeroed();
                (*info).description = bstr(&e.message);
                (*info).scode = DISP_E_EXCEPTION;
            }
            e.code
        }
    }
}

fn host_table() -> *const [usize; 7] {
    HOST_TABLE.get_or_init(|| {
        [
            host_query as *const () as usize,
            host_add_ref as *const () as usize,
            host_release as *const () as usize,
            host_info_count as *const () as usize,
            host_info as *const () as usize,
            host_ids as *const () as usize,
            host_invoke as *const () as usize,
        ]
    })
}

fn new_host(host: Box<dyn Host>, iid: Guid) -> Ptr {
    Box::into_raw(Box::new(HostObject { table: host_table(), count: AtomicU32::new(1), iid, host })) as Ptr
}

unsafe fn host_of<'a>(p: Ptr) -> Option<&'a HostObject> {
    let p = p as *const HostObject;
    (!p.is_null() && (*p).table == host_table()).then(|| &*p)
}

/// An object of the script as an `IDispatch`.
pub fn export(host: Box<dyn Host>) -> Dispatch {
    Dispatch::own(VT_DISPATCH, new_host(host, IID_DISPATCH) as usize as u64, 0)
}

/// Lend an object of this thread to another one: what it gives goes to
/// [`receive`] there. It takes the reference.
///
/// # Safety
/// `p` must be an interface pointer.
pub unsafe fn hand_over(p: usize) -> Option<usize> {
    let object = Com(p as Ptr);
    let mut stream = std::ptr::null_mut();
    check(CoMarshalInterThreadInterfaceInStream(&IID_DISPATCH, object.0, &mut stream)).ok()?;
    Some(stream as usize)
}

/// # Safety
/// `stream` must come from [`hand_over`].
pub unsafe fn receive(stream: usize) -> Result<Dispatch, ComError> {
    start_com();
    let mut p = std::ptr::null_mut();
    check(CoGetInterfaceAndReleaseStream(stream as Ptr, &IID_DISPATCH, &mut p))?;
    Ok(made(p, &IID_DISPATCH))
}

type AtlGet = unsafe extern "system" fn(*mut c_void, *mut Ptr) -> i32;

/// Before a window of the class `AtlAxWin`, in its thread.
pub fn start_active_x() {
    static CLASS: std::sync::Once = std::sync::Once::new();
    unsafe { OleInitialize(std::ptr::null_mut()) };
    CLASS.call_once(|| {
        if let Some(init) = crate::foreign_proc("atl", "AtlAxWinInit") {
            let _ = unsafe { crate::foreign::call(init, &[], false) };
        }
    });
}

/// The object inside a window `AtlAxWin`: an `IDispatch` of this thread, which
/// lasts as long as the program.
pub fn active_x_object(hwnd: usize) -> Option<usize> {
    let get = crate::foreign_proc("atl", "AtlAxGetControl")?;
    unsafe {
        let get: AtlGet = std::mem::transmute(get);
        let object = Com::get(|out| get(hwnd as *mut c_void, out)).ok()?;
        Some(query(object.0, &IID_DISPATCH).ok()? as usize)
    }
}

/// Let the object of [`active_x_object`] have the key of a message.
///
/// # Safety
/// `object` must come from there, in this thread, and `msg` be a `MSG`.
pub unsafe fn translate_key(object: usize, msg: *mut c_void) -> bool {
    const IID_ACTIVE: Guid = ole(0x117);
    match Com::query(object as Ptr, &IID_ACTIVE) {
        Ok(active) => vcall!(active.0, 5, msg => *mut c_void) == 0,
        Err(_) => false,
    }
}

/// Excel rejects calls while it is busy (a cell being edited, a message open).
/// The call was not made: it is tried again for up to 10 seconds.
pub(crate) fn retry(mut f: impl FnMut() -> i32) -> i32 {
    let mut tries = 0;
    loop {
        let hr = f();
        if hr != RPC_E_CALL_REJECTED || tries == 100 {
            return hr;
        }
        tries += 1;
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn variant_has_the_windows_size() {
        let expected = if cfg!(target_pointer_width = "64") { 24 } else { 16 };
        assert_eq!(std::mem::size_of::<Variant>(), expected);
    }

    #[test]
    fn unknown_class_is_an_error() {
        assert!(create("No.Existe.Clase", None).is_err());
    }

    #[test]
    fn an_array_keeps_its_type() {
        let a = array(VT_I4, &[2, 3]).unwrap();
        assert_eq!((a.dims(), a.bounds(2).unwrap()), (2, (0, 2)));
        a.array_set(&[1, 2], &ComValue::Str("7".into())).unwrap();
        assert!(matches!(a.array_get(&[1, 2]), Ok(ComValue::Int(7))));
        assert_eq!(a.array_set(&[0, 0], &ComValue::Str("x".into())).unwrap_err().code, DISP_E_TYPEMISMATCH);
        assert!(a.array_get(&[5, 0]).is_err());
    }

    #[test]
    fn an_object_of_the_script_comes_back() {
        struct Double;
        impl Host for Double {
            fn as_any(&self) -> &dyn Any {
                self
            }
            fn id(&self, name: &str) -> Option<i32> {
                name.eq_ignore_ascii_case("twice").then_some(1)
            }
            fn invoke(&self, _: i32, _: u16, args: Vec<ComValue>) -> Result<ComValue, ComError> {
                match args[..] {
                    [ComValue::Int(n)] => Ok(ComValue::Int(n * 2)),
                    _ => Err(ComError { code: DISP_E_EXCEPTION, message: "no".into() }),
                }
            }
        }
        let d = export(Box::new(Double));
        assert!(d.host().is_some());
        assert!(matches!(d.call("Twice", &[ComValue::Int(4)]), Ok(ComValue::Int(8))));
        assert!(d.call("twice", &[]).unwrap_err().message.ends_with("\nno"));
        assert_eq!(d.call("other", &[]).unwrap_err().code, DISP_E_UNKNOWNNAME);
    }
}
