//! Parser crate for AutoRustKey: AutoHotkey v2-style syntax in, AST out.

pub mod ast;
mod check;
mod explain;
pub mod lexer;
pub use lexer::{tokenize, Token};
pub mod parser;
pub mod preprocess;

pub use ast::*;
pub use lexer::strip_block_comments;
pub use check::{has_label, About, Known, Warning};
pub use parser::{NO_BRACE, local_names, spelling, parse, parse_checked, parse_expression, parse_stmt, DYN_CALL, DYN_KEY, ONCE};
pub use preprocess::{LoadError, preprocess, origin, Preprocessed, SingleInstanceMode};
