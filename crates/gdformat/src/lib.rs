//! gdformat: gdtoolkit 4.5.0's formatter, byte for byte except the deviations docs/rust-port.md allows.
//!
//! One module per module of `gdtoolkit/formatter`, with the Python's names. The formatter reads the trees
//! `gdscript` parses; `node` adds the fake trees gdtoolkit builds while formatting. The Python behavior the
//! output depends on (string semantics, text-mode reading, the YAML loader) is in `pycompat`.

mod access_acl;
mod annotation;
mod args;
mod block;
mod class_statement;
pub mod cli;
mod comments;
pub mod config;
mod const_statement;
mod constants;
mod context;
mod dot_chain;
mod expression;
mod expression_to_str;
mod expression_utils;
mod formatter;
mod function_statement;
mod function_statement_to_str;
mod lambda_end;
mod node;
mod parse;
mod property;
mod quotes;
mod replace_file;
mod safety_checks;
mod statement_utils;
mod summary;
mod types;
mod var_statement;

pub use formatter::format_code;
pub use parse::{ParseFailure, parse_code};
pub use safety_checks::{ParsedCode, SafetyError, SafetyViolation, check_formatting_safety};
