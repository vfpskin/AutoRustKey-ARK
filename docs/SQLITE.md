# Embedded SQLite database in AutoRustKey

AutoRustKey includes **SQLite by default and without external Rust libraries**.
Instead of a binding crate, it loads the official `sqlite3.dll` at run time
through `LoadLibrary`/`GetProcAddress` and calls its C API directly. This gives
access to the **real `.db` file format** and to the **whole SQLite SQL
dialect** (DDL, DML, `JOIN`, `ORDER BY`/`LIMIT`, aggregates, transactions,
etc.) without adding dependencies to the workspace.

## File extension: always `.db`

Project convention: SQLite database files **always** use the **`.db`**
extension, which is the engine's standard one. SQLite itself does not impose
any extension (it recognizes the file by its `SQLite format 3` header), but
`.db` is the most widespread convention and avoids confusion with other
formats.

- All examples, demos and probes in the project write `.db`.
- **If you omit the extension, `DBOpen`/`SqliteDB` add `.db` automatically**:
  `DBOpen(A_ScriptDir . "\data")` opens `data.db`.
- If you already pass an extension (`.db`, `.sqlite`, `.sqlite3`, …) it is
  respected as given.
- `":memory:"` (in-RAM database) and `file:...` URIs are not touched.

## How the DLL is loaded

When the first database is opened, AutoRustKey looks for `sqlite3.dll` in this
order:

1. the path in the **`ARK_SQLITE_DLL`** environment variable (if defined),
2. the Windows `PATH` (`sqlite3.dll` by itself),
3. the executable's directory (`ark.exe`),
4. `..` and `..\..` from the executable (for `cargo test` binaries).

If it does not find it, the error **lists every path tried** and reminds you of
the two workarounds: copy the DLL next to `ark.exe` or define `ARK_SQLITE_DLL`.
Previously the message was generic and did not say where it had looked.

To distribute: **put `sqlite3.dll` next to `ark.exe`** (the installer already
does this). Download it from https://www.sqlite.org/download.html → *Precompiled
Binaries for Windows* → *sqlite-dll-win-x64-XXXX.zip* (x64).

## Classic API

| Function | Returns | Notes |
|---|---|---|
| `DBOpen(path)` | `id` (number) | Opens (or creates) the file. `":memory:"` = in-RAM DB. If the path has no extension, `.db` is added. |
| `DBExec(id, sql, params?)` | affected rows | Runs DDL/DML. Discards result rows. Without parameters it accepts **several statements** separated by `;`; **with parameters it only runs the first one** (see below). |
| `DBExecScript(id, sql)` | affected rows | Runs **all** statements in the text, always. |
| `DBQuery(id, sql, params?)` | `Array` of rows (`Array`) | Each row is an `Array` of cells. |
| `DBQueryRow(id, sql, params?)` | first row (`Array`) | **Empty array** (`.Length = 0`) if there are no rows. |
| `DBQueryMap(id, sql, params?)` | `Array` of `Map` | Each row is a `Map` `column → value`. |
| `DBBegin(id)` / `DBCommit(id)` / `DBRollback(id)` | `""` | Explicit transaction. |
| `DBBusyTimeout(id, ms)` | the ms applied | `PRAGMA busy_timeout`. |
| `DBLastInsertRowid(id)` | number | `sqlite3_last_insert_rowid`. |
| `DBChanges(id)` | number | `sqlite3_changes` (last statement). |
| `DBClose(id)` | `""` | Closes the connection and frees its prepared statements. |

## Object-oriented API

```ahk
db := SqliteDB(path)              ; opens/connects (":memory:" by default if there is no path;
                                  ; if the path has no extension, ".db" is added)
db.Exec(sql, params?)             ; affected rows (accepts parameters)
rows := db.Query(sql, params?)    ; Array of Array
row  := db.QueryRow(sql, params?) ; Array (empty if there is no row)
maps := db.QueryMap(sql, params?) ; Array of Map (by column name)
db.ExecScript(sql)                ; several statements at once
db.Begin() / db.Commit() / db.Rollback()
db.BusyTimeout(ms)                ; wait when a file is locked
st := db.Prepare(sql)             ; reusable prepared statement
db.LastInsertRowid()              ; number
db.Changes()                      ; number
db.Close()
```

### Prepared statements (`db.Prepare`)

Compiling once and running a thousand times is the difference between a bulk
`INSERT` that takes seconds and one that takes minutes.

```ahk
st := db.Prepare("INSERT INTO member(name, age) VALUES(?1, ?2)")
Loop 1000 {
    st.Bind(1, "Member " . A_Index)
    st.Bind(2, 20 + Mod(A_Index, 50))
    st.Step()        ; an INSERT returns no rows: false
    st.Reset()       ; goes back to the start keeping the bindings
}
st.Finalize()        ; frees the statement (otherwise it is freed when the DB closes)
```

| Method | What it does |
|---|---|
| `st.Bind(i, value)` | Binds parameter `i` (**1-based**). |
| `st.BindAll([a, b, …])` | Binds a whole row at once. |
| `st.Step()` | `true` if there is a row, `false` when finished. |
| `st.Get(i)` / `st.Get("col")` | Value of a column in the current row. |
| `st.Row()` | The current row as a `Map` by column name. |
| `st.Reset()` | Goes back to the start, keeping the bindings. |
| `st.ClearBindings()` | Goes back to the start and drops the bindings. |
| `st.Finalize()` | Frees the statement now. |
| `st.Columns` | `Array` with the column names. |

To read a large `SELECT` without materializing it all, call `Step()` in a
`while`:

```ahk
st := db.Prepare("SELECT name, age FROM member ORDER BY age")
while st.Step() {
    line := st.Get(1) . " (" . st.Get(2) . ")"
}
st.Finalize()
```

### Transactions

Without a transaction, each `INSERT` is its own *commit* and SQLite writes to
disk every time. Wrapping a thousand inserts in `Begin`/`Commit` is **two
orders of magnitude** faster, and it also lets you undo:

```ahk
db.Begin()
try {
    Loop 500 {
        db.Exec("INSERT INTO log(msg) VALUES(?1)", ["line " . A_Index])
    }
    db.Commit()
} catch as e {
    db.Rollback()
    MsgBox "Nothing was saved: " . e.Message
}
```

## Parameters (to avoid SQL injection)

Both APIs accept positional values `?1, ?2, ...` in an extra argument. This
works for `SELECT` (`Query`/`QueryRow`/`DBQuery`/`DBQueryRow`) and for
`INSERT`/`UPDATE`/`DELETE` (`Exec`/`DBExec`):

```ahk
DBQuery(id, "SELECT * FROM t WHERE age > ?", [20])
db.Query("SELECT * FROM t WHERE id = ?", [5])
db.Exec("UPDATE t SET x = ? WHERE id = ?", [123, 5])
db.Exec("DELETE FROM t WHERE id = ?", [5])
```

`Array`, `Map` or a single scalar are accepted as the parameter container.
Types map automatically: number → `INTEGER`/`REAL`, text → `TEXT`,
`true`/`false` → `1`/`0`, `DbNull()` → `NULL`.

### Several statements in one call

`DBExec`/`Exec` **without parameters** run the whole text: you can chain
statements with `;` (`"DROP TABLE IF EXISTS a; DROP TABLE IF EXISTS b"`).

**With parameters only the first statement runs**, because SQLite compiles the
text one statement at a time when binding values. That is a SQLite trap, not
an interpreter bug, so there is a separate function that leaves no doubt:

```ahk
db.Exec("DROP TABLE IF EXISTS a; DROP TABLE IF EXISTS b")   ; OK: 2 statements
db.ExecScript("DROP TABLE IF EXISTS a; DROP TABLE IF EXISTS b; VACUUM")  ; always
db.Exec("INSERT INTO a VALUES(?1)", [1])                     ; 1 statement
```

## Data types

| SQLite | In the script |
|---|---|
| `NULL` | `Null` (prints as `""`; `Type()` says `"Null"`) |
| `INTEGER` (fits in f64) | number |
| `INTEGER` (large) | text (so precision is not lost) |
| `REAL` | number |
| `TEXT` | text |
| `BLOB` | text `"0x..."` (hex) |

### Null is not the same as empty

`NULL` and `""` are distinguished in both directions:

- A `NULL` cell arrives in the script as `Null`: `Type(cell)` is `"Null"`, and
  `cell = DbNull()` is true. It prints as `""`, so `Print` does not change.
- An empty text in the database arrives as `""` and `Type()` says `"String"`.
- When binding, `""` is written as empty text and `DbNull()` as `NULL`. To find
  out whether a column is null, `SELECT col IS NULL …` also works.

```ahk
db.Exec("INSERT INTO t(a, b) VALUES(?1, ?2)", ["", DbNull()])
r := db.QueryRow("SELECT a, b, a IS NULL, b IS NULL FROM t")
; r[1] = ""   r[2] = Null   r[3] = 0   r[4] = 1
```

## Column names instead of indexes

`f[9]`, `f[10]`, `f[11]`… is the first thing that breaks when someone adds a
column in the middle of the `SELECT`. `QueryMap` returns each row as a `Map`:

```ahk
for row in db.QueryMap("SELECT id, name, email FROM member") {
    MsgBox(row["name"] . " <" . row["email"] . ">")
}
```

## Minimal example

```ahk
id := DBOpen("data.db")
DBExec(id, "CREATE TABLE p(name TEXT, age INTEGER)")
DBExec(id, "INSERT INTO p VALUES('Ana', 30)")
rows := DBQuery(id, "SELECT name, age FROM p")
MsgBox rows[1][1] . " is " . rows[1][2] . " years old"
DBClose(id)
```

The **database** page of the `examples/demos/3_manual.ark` demo is a full
member CRUD: add (`INSERT`), search (`SELECT` with `LIKE`), edit (`UPDATE` by
id) and delete (`DELETE`), all with positional parameters and a `ListView` as
a grid. It creates `%TEMP%\ark_manual.db` and seeds four members if the table
is empty. It also demonstrates transactions and rollback.

## Notes / known limits

- The resulting file is a real `.db`: the official SQLite CLI and any tool
  that reads that format can open it.
- No connection *pool* is implemented: each `DBOpen`/`SqliteDB` opens its own
  connection. Several connections to the same file are arbitrated by SQLite;
  if you expect concurrent writes, set `db.BusyTimeout(5000)` on each one.
- `db.Prepare` keeps the compiled statement until `Finalize()` or until
  `db.Close()` (which frees those of that connection). Do not keep it beyond
  its connection.
- `BLOB`s are returned as hexadecimal text (`0x...`); to write them, pass text
  in that format or an `Array` of bytes (as convenient in your script).
- There is no result *streaming*: `Query` brings all rows into memory. For
  huge tables, use `Prepare` + `Step` and process row by row.
