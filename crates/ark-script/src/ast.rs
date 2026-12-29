//! Syntax tree for the AutoHotkey v2 subset that AutoRustKey understands.

#[derive(Debug, Clone, PartialEq)]
pub enum Expr {
    /// `5`, an Integer.
    Int(i64),
    /// `5.0`, a Float.
    Number(f64),
    Str(String),
    Var(String),
    /// `&var` — AHK v2 output parameter (`SplitPath path, &name`). It reads like
    /// the variable and, when it is an argument of a call that returns an
    /// Array, the items are written back to it.
    Ref(String),
    Call(String, Vec<Expr>),
    Index(Box<Expr>, Box<Expr>),
    /// `obj.prop` — `Token::Dot` keeps it distinct from the `.` concat operator.
    Prop(Box<Expr>, String),
    /// `obj.%expr%` — property name computed at run time (`OldText.%hCtl%`).
    PropDyn(Box<Expr>, Box<Expr>),
    /// `%expr%` — the variable whose name is the value of `expr`
    /// (`Type(%nombre%)`, `%campo% := 1`).
    DynVar(Box<Expr>),
    /// `obj.Method(args)`
    MethodCall(Box<Expr>, String, Vec<Expr>),
    Unary(String, Box<Expr>),
    Binary(String, Box<Expr>, Box<Expr>),
    /// `cond ? a : b`. Evaluated lazily: only the chosen branch runs.
    Ternary(Box<Expr>, Box<Expr>, Box<Expr>),
    /// `{a: 1, b: 2}` — an anonymous object, desugared to a `Map` at run time.
    Object(Vec<(String, Expr)>),
    /// AHK v2 fat-arrow function. The parser hoists these to top-level
    /// functions, so the runtime never evaluates this node.
    Lambda {
        /// `F(a) => a` inside an expression.
        name: Option<String>,
        params: Vec<Param>,
        variadic: bool,
        body: Box<Expr>,
    },
    /// A hoisted lambda that uses locals of the function it was written in.
    /// Evaluating it snapshots those variables (lowercase names) into a new
    /// `Func`; each call of that `Func` sees them as locals.
    Closure { name: String, captures: Vec<String> },
    /// Omitted argument (`Foo(1, , 3)`). Reads as an empty string; a COM call
    /// sends it as a missing argument.
    Omitted,
    /// `F(args*)`: the array's items are passed as separate arguments.
    Spread(Box<Expr>),
}

#[derive(Debug, Clone, PartialEq)]
pub enum AssignTarget {
    Var(String),
    Index(Box<Expr>, Box<Expr>),
    Prop(Box<Expr>, String),
    /// `obj.%name% := v`
    PropDyn(Box<Expr>, Box<Expr>),
    /// `%name% := v` — assigns to the variable whose name is the value.
    DynVar(Box<Expr>),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Stmt {
    /// Source line of the statements that follow in the same block. Only the
    /// runtime reads it (error messages, `A_LineNumber`).
    Line(usize),
    Call { name: String, args: Vec<Expr> },
    Assign { target: AssignTarget, value: Expr },
    Expr(Expr),
    Block(Vec<Stmt>),
    If {
        cond: Expr,
        then_body: Vec<Stmt>,
        else_body: Vec<Stmt>,
    },
    /// The body of a loop closed by `} Until cond`: always the only statement
    /// of that loop. True ends it, also after a `continue`.
    Until {
        body: Vec<Stmt>,
        cond: Expr,
    },
    While {
        cond: Expr,
        body: Vec<Stmt>,
    },
    Loop {
        count: Option<Expr>,
        body: Vec<Stmt>,
    },
    /// `Loop Parse input, delims, omit` — walks the fields of a string.
    LoopParse {
        input: Expr,
        delims: Option<Expr>,
        omit: Option<Expr>,
        body: Vec<Stmt>,
    },
    /// `Loop Files pattern, mode` — walks the files/folders matching a
    /// wildcard pattern (`mode`: `F`, `D`, `R`, as in AHK v2).
    LoopFiles {
        pattern: Expr,
        mode: Option<Expr>,
        body: Vec<Stmt>,
    },
    /// `Loop Reg key, mode` — walks registry values/subkeys (`mode`: `V`, `K`, `R`).
    LoopReg {
        key: Expr,
        mode: Option<Expr>,
        body: Vec<Stmt>,
    },
    /// `Loop Read input, output` — one pass per line of a text file.
    LoopRead {
        input: Expr,
        output: Option<Expr>,
        body: Vec<Stmt>,
    },
    /// A loop and its `else`, for when it made no pass. The body of the loop
    /// starts with `LoopRan`.
    LoopElse(Box<Stmt>, Vec<Stmt>),
    LoopRan,
    /// `Global a, b` — the named variables live in the script-wide scope, so
    /// assignments inside the function are visible everywhere. An optional
    /// `:=` initializer assigns on declaration, exactly like AHK v2.
    GlobalDecl(Vec<(String, Option<Expr>)>),
    /// `static x := 0` — survives across calls of the same function.
    StaticDecl(Vec<(String, Option<Expr>)>),
    /// `local a, b := 2`: never the variable of the function around it.
    LocalDecl(Vec<(String, Option<Expr>)>),
    ForEach {
        /// An empty name: `for , v in x`.
        vars: Vec<String>,
        iterable: Expr,
        body: Vec<Stmt>,
    },
    Return(Option<Expr>),
    /// `break` / `break 2`: how many loops it leaves.
    Break(u32),
    /// `continue` / `continue 2`: which enclosing loop goes on.
    Continue(u32),
    /// `name:`. Its body is the statement after it when it is the only one of
    /// an `if` or a loop, or a loop that `break name` ends; else it is empty.
    Label(String, Vec<Stmt>),
    /// `Goto name` is a text, `Goto(expr)` what it gives.
    Goto(Expr),
    /// A function written inside another one. The parser hoists it to a
    /// top-level function, so the runtime never sees this node.
    Function(Function),
    Throw(Option<Expr>),
    Try {
        body: Vec<Stmt>,
        /// Tried in order until one matches the thrown class.
        catches: Vec<Catch>,
        /// Runs when the body threw nothing.
        else_body: Option<Vec<Stmt>>,
        finally_body: Option<Vec<Stmt>>,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct Catch {
    /// `catch ValueError as e` filters on this class; `None` catches everything.
    pub class: Option<String>,
    /// `catch as e` / `catch Error as e` bind the thrown value here.
    pub var: Option<String>,
    pub body: Vec<Stmt>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Param {
    pub name: String,
    pub default: Option<Expr>,
    pub variadic: bool,
    /// `&name` in the signature: assignments inside the function are written
    /// back to the caller's variable.
    pub byref: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Function {
    pub name: String,
    pub params: Vec<Param>,
    pub body: Vec<Stmt>,
    /// Line where the function header was found, for `A_LineNumber`.
    pub line: usize,
    /// `static F()` inside another function: it takes no variables from it.
    pub is_static: bool,
}

/// `name := expr` inside a `class` body.
#[derive(Debug, Clone, PartialEq)]
pub struct Field {
    pub name: String,
    pub value: Expr,
    pub is_static: bool,
    pub line: usize,
}

/// A method inside a `class` body (a `Function` plus `static`).
#[derive(Debug, Clone, PartialEq)]
pub struct Method {
    pub func: Function,
    pub is_static: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ClassDef {
    pub name: String,
    pub base: Option<String>,
    pub fields: Vec<Field>,
    pub methods: Vec<Method>,
    pub line: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Item {
    /// `^!t::` plus its body.
    Hotkey {
        spec: String,
        line: usize,
        body: Vec<Stmt>,
    },
    /// `::btw::by the way`
    Hotstring {
        options: String,
        trigger: String,
        replacement: String,
        line: usize,
        /// Code to run instead of typing text: `:X:t::Expr()` or `::t::` + `{ }`.
        body: Option<Vec<Stmt>>,
    },
    /// `#Requires`, `#SingleInstance`, `#HotIf`, ...
    Directive { text: String, line: usize },
    Function(Function),
    Class(ClassDef),
    Stmt(Stmt),
}
