//! Internal SQLite3 engine for AutoRustKey.
//!
//! AutoRustKey forbids external Rust crates, so instead of a binding crate we
//! load the official `sqlite3.dll` at runtime through Win32 `LoadLibraryA` /
//! `GetProcAddress` and call its C API directly. This gives us the *real*
//! SQLite file format and the full SQL dialect (DDL, DML, `JOIN`, `ORDER`/
//! `LIMIT`, aggregates, transactions) while keeping the workspace dependency-free.
//!
//! All functions we use are `cdecl`, which is what the precompiled
//! `sqlite-dll-win-*` builds expose, so `extern "C"` is correct on MSVC.

use std::ffi::{CStr, CString};
use std::os::raw::{c_char, c_int, c_void};
use std::ptr;
use std::sync::OnceLock;

// ---- SQLite constants (subset we rely on) -----------------------------------
#[allow(dead_code)]
const SQLITE_OK: c_int = 0;
const SQLITE_ROW: c_int = 100;
const SQLITE_DONE: c_int = 101;
const SQLITE_INTEGER: c_int = 1;
const SQLITE_FLOAT: c_int = 2;
const SQLITE_TEXT: c_int = 3;
const SQLITE_BLOB: c_int = 4;
/// `SQLITE_TRANSIENT`: tell SQLite to copy the text/blob immediately.
const SQLITE_TRANSIENT: *mut c_void = -1isize as *mut c_void;

// ---- C function pointer types (cdecl) ----------------------------------------
type OpenFn = unsafe extern "C" fn(*const c_char, *mut *mut c_void) -> c_int;
type CloseFn = unsafe extern "C" fn(*mut c_void) -> c_int;
type PrepareFn =
    unsafe extern "C" fn(*mut c_void, *const c_char, c_int, *mut *mut c_void, *mut *const c_char)
        -> c_int;
type StepFn = unsafe extern "C" fn(*mut c_void) -> c_int;
type FinalizeFn = unsafe extern "C" fn(*mut c_void) -> c_int;
type ColumnCountFn = unsafe extern "C" fn(*mut c_void) -> c_int;
type ColumnNameFn = unsafe extern "C" fn(*mut c_void, c_int) -> *const u8;
type ColumnTypeFn = unsafe extern "C" fn(*mut c_void, c_int) -> c_int;
type ColumnInt64Fn = unsafe extern "C" fn(*mut c_void, c_int) -> i64;
type ColumnDoubleFn = unsafe extern "C" fn(*mut c_void, c_int) -> f64;
type ColumnTextFn = unsafe extern "C" fn(*mut c_void, c_int) -> *const u8;
type ColumnBlobFn = unsafe extern "C" fn(*mut c_void, c_int) -> *const c_void;
type ColumnBytesFn = unsafe extern "C" fn(*mut c_void, c_int) -> c_int;
type BindInt64Fn = unsafe extern "C" fn(*mut c_void, c_int, i64) -> c_int;
type BindDoubleFn = unsafe extern "C" fn(*mut c_void, c_int, f64) -> c_int;
type BindTextFn =
    unsafe extern "C" fn(*mut c_void, c_int, *const c_char, c_int, *mut c_void) -> c_int;
type BindBlobFn =
    unsafe extern "C" fn(*mut c_void, c_int, *const c_void, c_int, *mut c_void) -> c_int;
type BindNullFn = unsafe extern "C" fn(*mut c_void, c_int) -> c_int;
type ErrMsgFn = unsafe extern "C" fn(*mut c_void) -> *const u8;
type ChangesFn = unsafe extern "C" fn(*mut c_void) -> c_int;
type LastInsertRowidFn = unsafe extern "C" fn(*mut c_void) -> i64;
type ExecFn =
    unsafe extern "C" fn(*mut c_void, *const c_char, *mut c_void, *mut c_void, *mut *mut u8) -> c_int;
type ResetFn = unsafe extern "C" fn(*mut c_void) -> c_int;
type ClearBindingsFn = unsafe extern "C" fn(*mut c_void) -> c_int;
type BusyTimeoutFn = unsafe extern "C" fn(*mut c_void, c_int) -> c_int;

/// Resolved set of SQLite entry points. Constructed once per process. Only the
/// function pointers are stored (all `Sync`); the DLL handle is intentionally
/// leaked so the pointers stay valid for the whole process.
pub struct Lib {
    open: OpenFn,
    close: CloseFn,
    prepare: PrepareFn,
    step: StepFn,
    finalize: FinalizeFn,
    column_count: ColumnCountFn,
    column_name: ColumnNameFn,
    column_type: ColumnTypeFn,
    column_int64: ColumnInt64Fn,
    column_double: ColumnDoubleFn,
    column_text: ColumnTextFn,
    column_blob: ColumnBlobFn,
    column_bytes: ColumnBytesFn,
    bind_int64: BindInt64Fn,
    bind_double: BindDoubleFn,
    bind_text: BindTextFn,
    bind_blob: BindBlobFn,
    bind_null: BindNullFn,
    errmsg: ErrMsgFn,
    changes: ChangesFn,
    last_insert_rowid: LastInsertRowidFn,
    exec: ExecFn,
    reset: ResetFn,
    clear_bindings: ClearBindingsFn,
    busy_timeout: BusyTimeoutFn,
}

static LIB: OnceLock<Option<Lib>> = OnceLock::new();
/// Paths that [`try_load`] attempted, in order. Used to build a useful error
/// message when the DLL is missing (P-33: the old message did not say *where*
/// it looked, so the user had no way to fix it).
static TRIED: OnceLock<Vec<String>> = OnceLock::new();

/// Directory of the current executable (UTF-8 best-effort). Used to locate
/// `sqlite3.dll` next to `ark.exe` even when it is not on the `PATH`.
fn exe_dir() -> Option<String> {
    let mut buf = [0u16; 1024];
    let n = unsafe { ark_win::GetModuleFileNameW(ptr::null_mut(), buf.as_mut_ptr(), buf.len() as u32) };
    if n == 0 {
        return None;
    }
    let wide: Vec<u16> = buf[..n as usize].iter().map(|&c| c).collect();
    let path = String::from_utf16_lossy(&wide);
    match path.rfind('\\') {
        Some(i) => Some(path[..i].to_string()),
        None => Some(path),
    }
}

/// Try to load `sqlite3.dll` from a few candidate locations and resolve every
/// entry point we need. The handle is intentionally leaked (kept for the
/// process lifetime) so the function pointers stay valid.
fn try_load() -> Option<Lib> {
    let dir = exe_dir();
    let mut candidates: Vec<String> = Vec::new();
    // `ARK_SQLITE_DLL` gana a todo: permite apuntar a una copia concreta
    // (otra version de SQLite, una ruta de red, …) sin tocar la instalacion.
    if let Ok(env) = std::env::var("ARK_SQLITE_DLL") {
        if !env.trim().is_empty() {
            candidates.push(env.trim().to_string());
        }
    }
    candidates.push("sqlite3.dll".to_string());
    if let Some(d) = &dir {
        candidates.push(format!("{d}\\sqlite3.dll"));
        // Running as a unit-test binary lives in `target/<profile>/deps`,
        // while the DLL we ship for tests sits one level up.
        candidates.push(format!("{d}\\..\\sqlite3.dll"));
        candidates.push(format!("{d}\\..\\..\\sqlite3.dll"));
    }
    let _ = TRIED.set(candidates.clone());

    let mut handle: *mut c_void = ptr::null_mut();
    for c in &candidates {
        if c.is_empty() {
            continue;
        }
        if let Ok(cs) = CString::new(c.as_str()) {
            let h = unsafe { ark_win::LoadLibraryA(cs.as_ptr() as *const u8) };
            if !h.is_null() {
                handle = h;
                break;
            }
        }
    }
    if handle.is_null() {
        return None;
    }

    let get = |proc: &[u8]| -> *mut c_void {
        unsafe { ark_win::GetProcAddress(handle, proc.as_ptr() as *const u8) }
    };
    macro_rules! sym {
        ($name:expr) => {{
            let proc = CString::new($name).unwrap();
            let p = get(proc.as_bytes_with_nul());
            if p.is_null() {
                return None;
            }
            unsafe { std::mem::transmute::<*mut c_void, _>(p) }
        }};
    }

    Some(Lib {
        open: sym!("sqlite3_open"),
        close: sym!("sqlite3_close"),
        prepare: sym!("sqlite3_prepare_v2"),
        step: sym!("sqlite3_step"),
        finalize: sym!("sqlite3_finalize"),
        column_count: sym!("sqlite3_column_count"),
        column_name: sym!("sqlite3_column_name"),
        column_type: sym!("sqlite3_column_type"),
        column_int64: sym!("sqlite3_column_int64"),
        column_double: sym!("sqlite3_column_double"),
        column_text: sym!("sqlite3_column_text"),
        column_blob: sym!("sqlite3_column_blob"),
        column_bytes: sym!("sqlite3_column_bytes"),
        bind_int64: sym!("sqlite3_bind_int64"),
        bind_double: sym!("sqlite3_bind_double"),
        bind_text: sym!("sqlite3_bind_text"),
        bind_blob: sym!("sqlite3_bind_blob"),
        bind_null: sym!("sqlite3_bind_null"),
        errmsg: sym!("sqlite3_errmsg"),
        changes: sym!("sqlite3_changes"),
        last_insert_rowid: sym!("sqlite3_last_insert_rowid"),
        exec: sym!("sqlite3_exec"),
        reset: sym!("sqlite3_reset"),
        clear_bindings: sym!("sqlite3_clear_bindings"),
        busy_timeout: sym!("sqlite3_busy_timeout"),
    })
}

/// Returns the shared `Lib`, loading `sqlite3.dll` on first use.
///
/// El mensaje de error incluye **todas** las rutas probadas y la variable de
/// entorno que permite forzar una copia concreta: sin eso, «no se pudo cargar
/// sqlite3.dll» no le dice al usuario qué hacer (P-33).
pub fn lib() -> Result<&'static Lib, String> {
    let opt = LIB.get_or_init(try_load);
    opt.as_ref().ok_or_else(|| {
        let tried = TRIED.get().cloned().unwrap_or_default();
        let mut msg = String::from("Could not load sqlite3.dll. Paths tried:\n");
        for t in &tried {
            msg.push_str(&format!("  - {t}\n"));
        }
        msg.push_str(
            "Place sqlite3.dll next to ark.exe (or set ARK_SQLITE_DLL to the full \
             path). Download it from https://www.sqlite.org/download.html \
             (precompiled DLL for Windows x64).",
        );
        msg
    })
}

unsafe fn read_errmsg(l: &Lib, db: *mut c_void) -> String {
    if db.is_null() {
        return String::new();
    }
    let p = (l.errmsg)(db);
    if p.is_null() {
        return String::new();
    }
    CStr::from_ptr(p as *const c_char)
        .to_string_lossy()
        .into_owned()
}

/// Read column `c` (0-based) of the current row as a [`DbValue`].
unsafe fn read_column(l: &Lib, stmt: *mut c_void, c: c_int) -> DbValue {
    match (l.column_type)(stmt, c) {
        SQLITE_INTEGER => DbValue::Int((l.column_int64)(stmt, c)),
        SQLITE_FLOAT => DbValue::Real((l.column_double)(stmt, c)),
        SQLITE_TEXT => {
            let p = (l.column_text)(stmt, c);
            if p.is_null() {
                DbValue::Null
            } else {
                DbValue::Text(CStr::from_ptr(p as *const c_char).to_string_lossy().into_owned())
            }
        }
        SQLITE_BLOB => {
            let p = (l.column_blob)(stmt, c);
            let n = (l.column_bytes)(stmt, c);
            let mut v = Vec::with_capacity(n.max(0) as usize);
            if !p.is_null() && n > 0 {
                v.extend_from_slice(std::slice::from_raw_parts(p as *const u8, n as usize));
            }
            DbValue::Blob(v)
        }
        _ => DbValue::Null,
    }
}

/// Bind `params` positionally (`?1`, `?2`, …) starting at `from` (0-based).
unsafe fn bind_params(
    l: &Lib,
    stmt: *mut c_void,
    db: *mut c_void,
    params: &[DbValue],
    from: usize,
) -> Result<(), String> {
    for (i, p) in params.iter().enumerate() {
        let idx = (from + i + 1) as c_int;
        let brc = match p {
            DbValue::Null => (l.bind_null)(stmt, idx),
            DbValue::Int(v) => (l.bind_int64)(stmt, idx, *v),
            DbValue::Real(v) => (l.bind_double)(stmt, idx, *v),
            DbValue::Text(s) => match CString::new(s.as_str()) {
                Ok(cs) => (l.bind_text)(stmt, idx, cs.as_ptr(), -1, SQLITE_TRANSIENT),
                Err(_) => return Err("text parameter contains a null character".into()),
            },
            DbValue::Blob(b) => (l.bind_blob)(
                stmt,
                idx,
                b.as_ptr() as *const c_void,
                b.len() as c_int,
                SQLITE_TRANSIENT,
            ),
        };
        if brc != SQLITE_OK {
            return Err(format!("sqlite3_bind failed ({brc}): {}", read_errmsg(l, db)));
        }
    }
    Ok(())
}

/// A single SQLite value, mapped to our own representation.
#[derive(Debug, Clone, PartialEq)]
pub enum DbValue {
    Null,
    Int(i64),
    Real(f64),
    Text(String),
    Blob(Vec<u8>),
}

impl DbValue {
    /// Best-effort textual form, handy for logging and for scripts that just
    /// want to print a cell.
    pub fn as_text(&self) -> String {
        match self {
            DbValue::Null => String::new(),
            DbValue::Int(i) => i.to_string(),
            DbValue::Real(r) => r.to_string(),
            DbValue::Text(s) => s.clone(),
            DbValue::Blob(b) => {
                let mut s = String::from("0x");
                for byte in b {
                    s.push_str(&format!("{byte:02X}"));
                }
                s
            }
        }
    }
}

/// Result of a `SELECT`: column names plus zero or more rows.
#[derive(Debug, Clone)]
pub struct QueryResult {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<DbValue>>,
}

/// An open SQLite database connection.
pub struct Database {
    handle: *mut c_void,
    closed: bool,
}

// The SQLite handle is only ever touched from the single interpreter thread
// (the `Interpreter` is behind a `Mutex`), so moving/sharing the `Database` at
// the type level is safe. SQLite itself is not used concurrently here.
unsafe impl Send for Database {}
unsafe impl Sync for Database {}

impl Database {
    /// Open (or create) a database file. Use `":memory:"` for an in-memory DB.
    pub fn open(path: &str) -> Result<Database, String> {
        let l = lib()?;
        let cpath = CString::new(path).map_err(|e| format!("invalid path: {e}"))?;
        let mut db: *mut c_void = ptr::null_mut();
        let rc = unsafe { (l.open)(cpath.as_ptr(), &mut db) };
        if rc != SQLITE_OK || db.is_null() {
            let msg = unsafe { read_errmsg(l, db) };
            if !db.is_null() {
                unsafe { (l.close)(db); }
            }
            return Err(format!("sqlite3_open failed ({rc}): {msg}"));
        }
        Ok(Database { handle: db, closed: false })
    }

    /// Execute one or more SQL statements (DDL/DML). Discards any result rows.
    /// Returns the number of rows affected by the last statement.
    pub fn exec(&self, sql: &str) -> Result<i64, String> {
        let l = lib()?;
        let csql = CString::new(sql).map_err(|e| format!("invalid SQL: {e}"))?;
        let rc = unsafe {
            (l.exec)(
                self.handle,
                csql.as_ptr(),
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
            )
        };
        if rc != SQLITE_OK {
            let msg = unsafe { read_errmsg(l, self.handle) };
            return Err(format!("sqlite3_exec failed ({rc}): {msg}"));
        }
        Ok(unsafe { (l.changes)(self.handle) as i64 })
    }

    /// Like [`Database::exec`], but binds positional parameters (`?1`, `?2`, …)
    /// before running the statement. Convenient for `INSERT`/`UPDATE`/`DELETE`
    /// whose values come from the script (avoids string concatenation / injection).
    /// For a `SELECT` prefer [`Database::query`].
    ///
    /// Sin parámetros delega en [`Database::exec`] (`sqlite3_exec`), que sí
    /// ejecuta **varias sentencias** separadas por `;`. Con parámetros hay que
    /// preparar y enlazar, y `sqlite3_prepare_v2` solo compila la **primera**
    /// sentencia del texto, así que en ese caso se ejecuta una sola.
    pub fn exec_params(&self, sql: &str, params: &[DbValue]) -> Result<i64, String> {
        if params.is_empty() {
            return self.exec(sql);
        }
        // Reuse the prepared + bound + stepped path of `query`, then report the
        // number of rows affected by the last statement.
        self.query(sql, params)?;
        Ok(self.changes())
    }

    /// `sqlite3_changes`: rows affected by the most recent statement.
    pub fn changes(&self) -> i64 {
        match lib() {
            Ok(l) => unsafe { (l.changes)(self.handle) as i64 },
            Err(_) => 0,
        }
    }

    /// `sqlite3_last_insert_rowid`.
    pub fn last_insert_rowid(&self) -> i64 {
        match lib() {
            Ok(l) => unsafe { (l.last_insert_rowid)(self.handle) },
            Err(_) => 0,
        }
    }

    /// Prepare, bind, and run a `SELECT`, returning all rows.
    pub fn query(&self, sql: &str, params: &[DbValue]) -> Result<QueryResult, String> {
        let l = lib()?;
        let csql = CString::new(sql).map_err(|e| format!("invalid SQL: {e}"))?;
        let mut stmt: *mut c_void = ptr::null_mut();
        let rc = unsafe { (l.prepare)(self.handle, csql.as_ptr(), -1, &mut stmt, ptr::null_mut()) };
        if rc != SQLITE_OK || stmt.is_null() {
            let msg = unsafe { read_errmsg(l, self.handle) };
            return Err(format!("sqlite3_prepare failed ({rc}): {msg}"));
        }

        // Bind positional parameters (?1, ?2, ...).
        if let Err(e) = unsafe { bind_params(l, stmt, self.handle, params, 0) } {
            unsafe { (l.finalize)(stmt) };
            return Err(e);
        }

        let ncol = unsafe { (l.column_count)(stmt) } as usize;
        let mut columns = Vec::with_capacity(ncol);
        for c in 0..ncol as c_int {
            let p = unsafe { (l.column_name)(stmt, c) };
            let name = if p.is_null() {
                format!("c{c}")
            } else {
                unsafe { CStr::from_ptr(p as *const c_char) }
                    .to_string_lossy()
                    .into_owned()
            };
            columns.push(name);
        }

        let mut rows = Vec::new();
        loop {
            let rc = unsafe { (l.step)(stmt) };
            if rc == SQLITE_DONE {
                break;
            }
            if rc == SQLITE_ROW {
                let mut row = Vec::with_capacity(ncol);
                for c in 0..ncol as c_int {
                    row.push(unsafe { read_column(l, stmt, c) });
                }
                rows.push(row);
            } else {
                let msg = unsafe { read_errmsg(l, self.handle) };
                unsafe { (l.finalize)(stmt); }
                return Err(format!("sqlite3_step failed ({rc}): {msg}"));
            }
        }
        unsafe { (l.finalize)(stmt); }
        Ok(QueryResult { columns, rows })
    }

    /// Convenience: first row of a `SELECT`, or `None`.
    pub fn query_row(&self, sql: &str, params: &[DbValue]) -> Result<Option<Vec<DbValue>>, String> {
        Ok(self.query(sql, params)?.rows.into_iter().next())
    }

    /// Compile a statement once and run it many times (P-32). The statement is
    /// independent of this connection object as long as the connection lives.
    pub fn prepare(&self, sql: &str) -> Result<Statement, String> {
        let l = lib()?;
        let csql = CString::new(sql).map_err(|e| format!("invalid SQL: {e}"))?;
        let mut stmt: *mut c_void = ptr::null_mut();
        let rc = unsafe { (l.prepare)(self.handle, csql.as_ptr(), -1, &mut stmt, ptr::null_mut()) };
        if rc != SQLITE_OK || stmt.is_null() {
            let msg = unsafe { read_errmsg(l, self.handle) };
            return Err(format!("sqlite3_prepare failed ({rc}): {msg}"));
        }
        let ncol = unsafe { (l.column_count)(stmt) } as usize;
        let mut columns = Vec::with_capacity(ncol);
        for c in 0..ncol as c_int {
            let p = unsafe { (l.column_name)(stmt, c) };
            columns.push(if p.is_null() {
                format!("c{c}")
            } else {
                unsafe { CStr::from_ptr(p as *const c_char) }
                    .to_string_lossy()
                    .into_owned()
            });
        }
        Ok(Statement {
            handle: stmt,
            db: self.handle,
            columns,
            done: false,
        })
    }

    /// `PRAGMA busy_timeout`: how long SQLite waits for a locked database
    /// before returning `SQLITE_BUSY` (milliseconds). Matters as soon as two
    /// instances open the same file.
    pub fn busy_timeout(&self, ms: i32) -> Result<(), String> {
        let l = lib()?;
        let rc = unsafe { (l.busy_timeout)(self.handle, ms) };
        if rc != SQLITE_OK {
            let msg = unsafe { read_errmsg(l, self.handle) };
            return Err(format!("sqlite3_busy_timeout failed ({rc}): {msg}"));
        }
        Ok(())
    }

    /// Close the connection explicitly. Safe to call more than once.
    pub fn close(&mut self) -> Result<(), String> {
        if self.closed || self.handle.is_null() {
            return Ok(());
        }
        let l = lib()?;
        let rc = unsafe { (l.close)(self.handle) };
        self.closed = true;
        self.handle = ptr::null_mut();
        if rc != SQLITE_OK {
            return Err(format!("sqlite3_close failed ({rc})"));
        }
        Ok(())
    }
}

impl Drop for Database {
    fn drop(&mut self) {
        if !self.closed && !self.handle.is_null() {
            if let Ok(l) = lib() {
                unsafe { (l.close)(self.handle); }
            }
        }
    }
}

/// A compiled statement, reused across executions (`db.Prepare(sql)`).
///
/// The `Database` must outlive the `Statement`; the runtime keeps both in the
/// same interpreter and closes statements before the connection.
pub struct Statement {
    handle: *mut c_void,
    /// Connection the statement was compiled on (needed for `sqlite3_errmsg`).
    db: *mut c_void,
    columns: Vec<String>,
    done: bool,
}

// Same reasoning as `Database`: only ever used from the interpreter thread.
unsafe impl Send for Statement {}
unsafe impl Sync for Statement {}

impl Statement {
    /// Column names of the result set (empty for non-`SELECT` statements).
    pub fn columns(&self) -> &[String] {
        &self.columns
    }

    /// Bind one value at position `i` (1-based). Existing bindings are kept.
    pub fn bind(&mut self, i: usize, v: &DbValue) -> Result<(), String> {
        let l = lib()?;
        let idx = i.max(1) as c_int;
        let rc = match v {
            DbValue::Null => unsafe { (l.bind_null)(self.handle, idx) },
            DbValue::Int(n) => unsafe { (l.bind_int64)(self.handle, idx, *n) },
            DbValue::Real(n) => unsafe { (l.bind_double)(self.handle, idx, *n) },
            DbValue::Text(s) => match CString::new(s.as_str()) {
                Ok(cs) => unsafe {
                    (l.bind_text)(self.handle, idx, cs.as_ptr(), -1, SQLITE_TRANSIENT)
                },
                Err(_) => return Err("text parameter contains a null character".into()),
            },
            DbValue::Blob(b) => unsafe {
                (l.bind_blob)(
                    self.handle,
                    idx,
                    b.as_ptr() as *const c_void,
                    b.len() as c_int,
                    SQLITE_TRANSIENT,
                )
            },
        };
        if rc != SQLITE_OK {
            let msg = unsafe { read_errmsg(l, self.db) };
            return Err(format!("sqlite3_bind failed ({rc}): {msg}"));
        }
        Ok(())
    }

    /// Advance one row. `true` = a row is available (`Get`), `false` = done.
    pub fn step(&mut self) -> Result<bool, String> {
        let l = lib()?;
        match unsafe { (l.step)(self.handle) } {
            SQLITE_ROW => {
                self.done = false;
                Ok(true)
            }
            SQLITE_DONE => {
                self.done = true;
                Ok(false)
            }
            rc => {
                let msg = unsafe { read_errmsg(l, self.db) };
                Err(format!("sqlite3_step failed ({rc}): {msg}"))
            }
        }
    }

    /// Value of column `i` (1-based) of the current row.
    pub fn get(&self, i: usize) -> DbValue {
        if i < 1 || i > self.columns.len() {
            return DbValue::Null;
        }
        match lib() {
            Ok(l) => unsafe { read_column(l, self.handle, (i - 1) as c_int) },
            Err(_) => DbValue::Null,
        }
    }

    /// Value of the column called `name` (case-insensitive), if it exists.
    pub fn get_by_name(&self, name: &str) -> Option<DbValue> {
        let idx = self
            .columns
            .iter()
            .position(|c| c.eq_ignore_ascii_case(name))?;
        Some(self.get(idx + 1))
    }

    /// Back to the start, keeping the bindings (`Reset()` in AHK terms).
    pub fn reset(&mut self) -> Result<(), String> {
        let l = lib()?;
        let rc = unsafe { (l.reset)(self.handle) };
        self.done = false;
        if rc != SQLITE_OK {
            let msg = unsafe { read_errmsg(l, self.db) };
            return Err(format!("sqlite3_reset failed ({rc}): {msg}"));
        }
        Ok(())
    }

    /// Drop the bindings as well as the cursor.
    pub fn clear_bindings(&mut self) -> Result<(), String> {
        let l = lib()?;
        unsafe { (l.clear_bindings)(self.handle) };
        self.reset()
    }

    /// Release the compiled statement. Safe to call twice.
    pub fn finalize(&mut self) {
        if self.handle.is_null() {
            return;
        }
        if let Ok(l) = lib() {
            unsafe { (l.finalize)(self.handle) };
        }
        self.handle = ptr::null_mut();
    }
}

impl Drop for Statement {
    fn drop(&mut self) {
        self.finalize();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with_db() -> Option<Database> {
        match Database::open(":memory:") {
            Ok(d) => Some(d),
            Err(_) => None,
        }
    }

    #[test]
    fn ddl_dml_and_select() {
        let Some(db) = with_db() else {
            println!("skip: sqlite3.dll no disponible");
            return;
        };
        db.exec(
            "CREATE TABLE t(id INTEGER PRIMARY KEY, nombre TEXT, score REAL);",
        )
        .unwrap();
        db.exec("INSERT INTO t(nombre, score) VALUES('ana', 9.5);")
            .unwrap();
        db.exec("INSERT INTO t(nombre, score) VALUES('bob', 7.0);")
            .unwrap();
        let r = db
            .query("SELECT nombre, score FROM t ORDER BY score DESC", &[])
            .unwrap();
        assert_eq!(r.columns, vec!["nombre".to_string(), "score".to_string()]);
        assert_eq!(r.rows.len(), 2);
        assert_eq!(r.rows[0][0], DbValue::Text("ana".into()));
        assert_eq!(r.rows[0][1], DbValue::Real(9.5));
    }

    #[test]
    fn parameterized_and_aggregate() {
        let Some(db) = with_db() else {
            println!("skip: sqlite3.dll no disponible");
            return;
        };
        db.exec("CREATE TABLE p(x INTEGER);").unwrap();
        for v in [1i64, 2, 3, 4] {
            db.exec(&format!("INSERT INTO p(x) VALUES({v});")).unwrap();
        }
        let r = db
            .query("SELECT COUNT(*), SUM(x), AVG(x) FROM p WHERE x > ?", &[DbValue::Int(2)])
            .unwrap();
        assert_eq!(r.rows[0][0], DbValue::Int(2)); // count of 3,4
        assert_eq!(r.rows[0][1], DbValue::Int(7)); // 3+4
        assert_eq!(r.rows[0][2], DbValue::Real(3.5));
    }

    #[test]
    fn last_insert_rowid_and_changes() {
        let Some(db) = with_db() else {
            println!("skip: sqlite3.dll no disponible");
            return;
        };
        db.exec("CREATE TABLE q(id INTEGER PRIMARY KEY, v TEXT);")
            .unwrap();
        db.exec("INSERT INTO q(v) VALUES('x');").unwrap();
        assert!(db.last_insert_rowid() >= 1);
        db.exec("UPDATE q SET v='y' WHERE v='x';").unwrap();
        assert_eq!(db.changes(), 1);
    }

    #[test]
    fn exec_params_binds_values() {
        let Some(db) = with_db() else {
            println!("skip: sqlite3.dll no disponible");
            return;
        };
        db.exec("CREATE TABLE e(id INTEGER PRIMARY KEY, nombre TEXT, activo INTEGER);")
            .unwrap();
        // Parámetros posicionales (?1, ?2, …) vía exec_params.
        let n = db
            .exec_params(
                "INSERT INTO e(nombre, activo) VALUES(?1, ?2)",
                &[DbValue::Text("luis".into()), DbValue::Int(1)],
            )
            .unwrap();
        assert_eq!(n, 1);
        // El valor ligado se refleja al consultar.
        let r = db
            .query("SELECT nombre, activo FROM e WHERE id=?1", &[DbValue::Int(db.last_insert_rowid())])
            .unwrap();
        assert_eq!(r.rows.len(), 1);
        assert_eq!(r.rows[0][0], DbValue::Text("luis".into()));
        assert_eq!(r.rows[0][1], DbValue::Int(1));
        // Sin parámetros sigue siendo compatible.
        let upd = db
            .exec_params("UPDATE e SET activo=0 WHERE nombre='luis'", &[])
            .unwrap();
        assert_eq!(upd, 1);
    }

    /// Sin parámetros, `exec_params` debe ejecutar **todas** las sentencias del    /// texto (como `sqlite3_exec`). Regresión: al preparar solo se compilaba la
    /// primera, así que `"DROP a; DROP b"` dejaba `b` sin borrar y el `CREATE`
    /// posterior fallaba con "table b already exists" (lo destapó el ejemplo 10).
    #[test]
    fn exec_params_runs_every_statement() {
        let Some(db) = with_db() else {
            println!("skip: sqlite3.dll no disponible");
            return;
        };
        db.exec("CREATE TABLE a(x INTEGER); CREATE TABLE b(y INTEGER);")
            .unwrap();
        db.exec_params("DROP TABLE IF EXISTS a; DROP TABLE IF EXISTS b", &[])
            .unwrap();
        // Ambas tablas deben haber desaparecido: se pueden volver a crear.
        db.exec("CREATE TABLE a(x INTEGER); CREATE TABLE b(y INTEGER);")
            .unwrap();
        let r = db
            .query("SELECT COUNT(*) FROM sqlite_master WHERE type='table'", &[])
            .unwrap();
        assert_eq!(r.rows[0][0], DbValue::Int(2));
    }

    /// `BEGIN` / `ROLLBACK` / `COMMIT` como SQL: lo que expone `db.Begin()`.
    #[test]
    fn transactions_roll_back_and_commit() {
        let Some(db) = with_db() else {
            println!("skip: sqlite3.dll no disponible");
            return;
        };
        db.exec("CREATE TABLE t(id INTEGER PRIMARY KEY, v TEXT);").unwrap();
        db.exec("BEGIN;").unwrap();
        db.exec("INSERT INTO t(v) VALUES('a');").unwrap();
        db.exec("ROLLBACK;").unwrap();
        let n = db.query("SELECT COUNT(*) FROM t", &[]).unwrap();
        assert_eq!(n.rows[0][0], DbValue::Int(0));

        db.exec("BEGIN;").unwrap();
        db.exec("INSERT INTO t(v) VALUES('b');").unwrap();
        db.exec("COMMIT;").unwrap();
        let n = db.query("SELECT COUNT(*) FROM t", &[]).unwrap();
        assert_eq!(n.rows[0][0], DbValue::Int(1));
    }

    /// `Prepare` una vez, `Step` muchas: es lo que evita recompilar el SQL en
    /// un bucle de miles de `INSERT`.
    #[test]
    fn prepared_statement_is_reusable() {
        let Some(db) = with_db() else {
            println!("skip: sqlite3.dll no disponible");
            return;
        };
        db.exec("CREATE TABLE p(id INTEGER PRIMARY KEY, v TEXT);").unwrap();
        let mut st = db.prepare("INSERT INTO p(v) VALUES(?1)").unwrap();
        assert!(st.columns().is_empty());
        for v in ["uno", "dos", "tres"] {
            st.bind(1, &DbValue::Text(v.into())).unwrap();
            assert!(!st.step().unwrap(), "un INSERT no devuelve filas");
            st.reset().unwrap();
        }
        drop(st);
        let r = db.query("SELECT COUNT(*) FROM p", &[]).unwrap();
        assert_eq!(r.rows[0][0], DbValue::Int(3));
    }

    /// Un `SELECT` preparado: `Step` devuelve `true` por fila y los valores se
    /// leen por posición (1-based) y por nombre.
    #[test]
    fn prepared_select_reads_by_position_and_name() {
        let Some(db) = with_db() else {
            println!("skip: sqlite3.dll no disponible");
            return;
        };
        db.exec("CREATE TABLE s(nombre TEXT, edad INTEGER);").unwrap();
        db.exec("INSERT INTO s VALUES('ana', 30), ('bob', 41);").unwrap();
        let mut st = db.prepare("SELECT nombre, edad FROM s ORDER BY edad").unwrap();
        assert_eq!(st.columns(), &["nombre".to_string(), "edad".to_string()]);
        assert!(st.step().unwrap());
        assert_eq!(st.get(1), DbValue::Text("ana".into()));
        assert_eq!(st.get(2), DbValue::Int(30));
        assert_eq!(st.get_by_name("EDAD"), Some(DbValue::Int(30)));
        assert_eq!(st.get(0), DbValue::Null, "fuera de rango = NULL");
        assert!(st.step().unwrap());
        assert_eq!(st.get_by_name("nombre"), Some(DbValue::Text("bob".into())));
        assert!(!st.step().unwrap(), "se acabo el result set");
    }

    /// `busy_timeout` no falla con un valor normal (no se puede comprobar el
    /// bloqueo real con una sola conexión).
    #[test]
    fn busy_timeout_is_accepted() {
        let Some(db) = with_db() else {
            println!("skip: sqlite3.dll no disponible");
            return;
        };
        db.busy_timeout(2500).unwrap();
        db.busy_timeout(0).unwrap();
    }

    /// El mensaje de DLL ausente debe nombrar las rutas probadas (P-33).
    #[test]
    fn missing_dll_message_lists_the_paths() {
        // No se puede descargar la DLL en mitad del test, así que se comprueba
        // el *formato* del mensaje sobre la lista que el cargador guardó.
        if lib().is_err() {
            let msg = match lib() {
                Err(e) => e,
                Ok(_) => return,
            };
            assert!(msg.contains("ARK_SQLITE_DLL"), "{msg}");
            assert!(msg.contains("sqlite3.dll"), "{msg}");
        }
    }
}
