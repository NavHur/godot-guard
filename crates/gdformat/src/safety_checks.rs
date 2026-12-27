//! gdformat's safety checks: the formatted code keeps every comment, parses to the same tree up to
//! formatting, and formats to itself.

use gdscript::{Node, Tree};

use crate::comments::gather_comments;
use crate::expression_to_str::expression_to_str;
use crate::formatter::format_code;
use crate::lambda_end::OPEN_ENDED;
use crate::node::Ex;

/// What `check_formatting_safety` found wrong, named as gdtoolkit's exceptions are.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SafetyViolation {
    /// The formatted code parses to a different tree. gdtoolkit attaches a diff of the trees, which
    /// gdformat never prints; this doesn't build it.
    TreeInvariantViolation,
    /// Formatting the formatted code changes it again.
    FormattingStabilityViolation,
    /// A comment of the given code has no text of its own in the formatted code's comments.
    CommentPersistenceViolation { missing_comment: String },
}

impl SafetyViolation {
    pub fn name(&self) -> &'static str {
        match self {
            SafetyViolation::TreeInvariantViolation => "TreeInvariantViolation",
            SafetyViolation::FormattingStabilityViolation => "FormattingStabilityViolation",
            SafetyViolation::CommentPersistenceViolation { .. } => "CommentPersistenceViolation",
        }
    }
}

#[derive(Debug)]
pub enum SafetyError<E> {
    /// The formatted code doesn't parse.
    Parse(E),
    Violation(SafetyViolation),
}

/// The code tree and comment tree of some code, as `parser.parse(code, gather_metadata=True)` and
/// `parser.parse_comments(code)` build them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParsedCode {
    pub tree: Tree,
    pub comments: Tree,
}

/// gdtoolkit's `check_formatting_safety`, given the trees of `given_code` and `parse` to build those of
/// `formatted_code`, which runs only when the two differ.
pub fn check_formatting_safety<E>(
    given_code: &str,
    formatted_code: &str,
    max_line_length: i64,
    given_code_trees: &ParsedCode,
    spaces_for_indent: Option<usize>,
    parse: impl FnOnce(&str) -> Result<ParsedCode, E>,
) -> Result<(), SafetyError<E>> {
    if given_code == formatted_code {
        return Ok(());
    }
    let formatted = parse(formatted_code).map_err(SafetyError::Parse)?;
    check_comment_persistence(&given_code_trees.comments, &formatted.comments)
        .and_then(|()| check_tree_invariant(&given_code_trees.tree, &formatted.tree))
        .and_then(|()| {
            check_formatting_stability(
                formatted_code,
                max_line_length,
                &formatted,
                spaces_for_indent,
            )
        })
        .map_err(SafetyError::Violation)
}

pub fn check_tree_invariant(
    given_code_parse_tree: &Tree,
    formatted_code_parse_tree: &Tree,
) -> Result<(), SafetyViolation> {
    match loosen_tree(given_code_parse_tree) == loosen_tree(formatted_code_parse_tree) {
        true => Ok(()),
        false => Err(SafetyViolation::TreeInvariantViolation),
    }
}

pub fn check_formatting_stability(
    formatted_code: &str,
    max_line_length: i64,
    formatted: &ParsedCode,
    spaces_for_indent: Option<usize>,
) -> Result<(), SafetyViolation> {
    let code_formatted_again = format_code(
        formatted_code,
        max_line_length,
        spaces_for_indent,
        &formatted.tree,
        &formatted.comments,
    );
    match formatted_code == code_formatted_again {
        true => Ok(()),
        false => Err(SafetyViolation::FormattingStabilityViolation),
    }
}

pub fn check_comment_persistence(
    given_code_comment_parse_tree: &Tree,
    formatted_code_comment_parse_tree: &Tree,
) -> Result<(), SafetyViolation> {
    let mut unclaimed = gather_comments(formatted_code_comment_parse_tree);
    let mut originals = gather_comments(given_code_comment_parse_tree);
    // Longest first, so a comment never claims the text of a longer one that holds it.
    originals.sort_by_key(|comment| std::cmp::Reverse(comment.len()));
    for original_comment in originals {
        if !claim(&mut unclaimed, &original_comment) {
            return Err(SafetyViolation::CommentPersistenceViolation {
                missing_comment: original_comment,
            });
        }
    }
    Ok(())
}

/// Take one occurrence of `original` out of `unclaimed`. It may be part of a comment: the formatter joins
/// the inline comments of a statement it puts on one line.
fn claim(unclaimed: &mut [String], original: &str) -> bool {
    let Some(comment) = unclaimed.iter_mut().find(|c| c.contains(original)) else {
        return false;
    };
    // No comment holds a line break, so no later claim can span the gap.
    *comment = comment.replacen(original, "\n", 1);
    true
}

/// A tree after gdtoolkit's `LoosenTreeTransformer`: what formatting may change is normalized away.
/// A `Str` is the plain string the transformer puts in place of a string literal; it equals a token
/// with the same text, as a Python `str` equals a lark `Token`.
#[derive(Debug)]
enum Loose {
    Str(String),
    Token {
        kind: &'static str,
        value: String,
    },
    Tree {
        data: &'static str,
        children: Vec<Loose>,
    },
}

impl PartialEq for Loose {
    fn eq(&self, other: &Loose) -> bool {
        match (self, other) {
            (Loose::Str(a), Loose::Str(b)) => a == b,
            (Loose::Str(a), Loose::Token { value, .. })
            | (Loose::Token { value, .. }, Loose::Str(a)) => a == value,
            (
                Loose::Token { kind, value },
                Loose::Token {
                    kind: other_kind,
                    value: other_value,
                },
            ) => kind == other_kind && value == other_value,
            (
                Loose::Tree { data, children },
                Loose::Tree {
                    data: other_data,
                    children: other_children,
                },
            ) => data == other_data && children == other_children,
            _ => false,
        }
    }
}

/// The `asless_X` trees `LoosenTreeTransformer` renames to `X`: gdtoolkit's `asless_X = X` aliases.
const ASLESS: &[(&str, &str)] = &[
    ("asless_comparison", "comparison"),
    ("asless_and_test", "and_test"),
    ("asless_or_test", "or_test"),
    ("asless_bitw_or", "bitw_or"),
    ("asless_bitw_xor", "bitw_xor"),
    ("asless_bitw_and", "bitw_and"),
    ("asless_shift_expr", "shift_expr"),
    ("asless_type_test", "type_test"),
    ("asless_content_test", "content_test"),
    ("asless_test_expr", "test_expr"),
    ("asless_arith_expr", "arith_expr"),
    ("asless_mdr_expr", "mdr_expr"),
    ("asless_pow_expr", "pow_expr"),
];

fn loosened_name(data: &'static str) -> &'static str {
    ASLESS
        .iter()
        .find(|(asless, _)| *asless == data)
        .map_or(data, |(_, name)| name)
}

fn tree_of(data: &'static str, children: Vec<Loose>) -> Loose {
    Loose::Tree { data, children }
}

/// The formatter moves an inline property body to the lines below its variable. gdtoolkit leaves out
/// property bodies and annotations here, and so lets the formatter change them.
fn with_property_bodies_below(statements: Vec<Loose>) -> Vec<Loose> {
    statements
        .into_iter()
        .flat_map(|mut statement| {
            let body = take_inline_property_body(&mut statement);
            std::iter::once(statement).chain(body)
        })
        .collect()
}

fn take_inline_property_body(statement: &mut Loose) -> Option<Loose> {
    let Loose::Tree { data, children } = statement else {
        return None;
    };
    if *data == "inline_property_body" && !children.is_empty() {
        return Some(tree_of("property_body_def", std::mem::take(children)));
    }
    children.last_mut().and_then(take_inline_property_body)
}

/// The formatter joins a minus to a number, and the parser reads the two as one number.
fn negation(tree: &Tree, args: Vec<Loose>) -> Loose {
    match &args[1] {
        Loose::Token {
            kind: kind @ ("NUMBER" | "HEX" | "BIN"),
            value,
        } => Loose::Token {
            kind,
            value: format!("-{value}"),
        },
        _ => tree_of(tree.data, args),
    }
}

fn signal_stmt(mut args: Vec<Loose>) -> Loose {
    if args.len() > 1 && matches!(&args[1], Loose::Tree { children, .. } if children.is_empty()) {
        args.pop();
    }
    tree_of("signal_stmt", args)
}

fn is_tree_named(node: &Loose, name: &str) -> bool {
    matches!(node, Loose::Tree { data, .. } if *data == name)
}

/// The formatter ends a multi-line lambda with a comma where Godot needs one; see `lambda_end`.
fn ends_in_lambda(node: &Loose) -> bool {
    match node {
        Loose::Tree { data: "lambda", .. } => true,
        Loose::Tree { data, children } if OPEN_ENDED.contains(data) => {
            children.last().is_some_and(ends_in_lambda)
        }
        _ => false,
    }
}

fn loosen_tree(tree: &Tree) -> Loose {
    let mut args: Vec<Loose> = tree.children.iter().map(loosen).collect();
    if let [.., element, last] = args.as_slice()
        && is_tree_named(last, "trailing_comma")
        && ends_in_lambda(element)
    {
        args.pop();
    }
    match tree.data {
        "par_expr" | "par_pattern" | "string" | "rstring" => {
            args.into_iter().next().expect("a tree without its child")
        }
        "asless_actual_neg_expr" | "neg_pattern" => negation(tree, args),
        "signal_stmt" => signal_stmt(args),
        "start" | "class_def" => tree_of(tree.data, with_property_bodies_below(args)),
        data => tree_of(loosened_name(data), args),
    }
}

fn loosen(node: &Node) -> Loose {
    match node {
        Node::Tree(tree) => loosen_tree(tree),
        // Some trees, `unique_node_path` among them, hold a string token with no `string` tree.
        Node::Token(token) => match token.kind {
            "LONG_STRING" | "REGULAR_STRING" | "LONG_RSTRING" | "REGULAR_RSTRING" => {
                Loose::Str(expression_to_str(&Ex::Token(token)))
            }
            kind => Loose::Token {
                kind,
                value: token.value.clone(),
            },
        },
    }
}
