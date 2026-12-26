//! What follows a multi-line lambda. Godot ends such a lambda at a comma or a closing bracket on its last
//! line, or at a line as indented as the statement around it; gdtoolkit also writes brackets between the two.

use crate::context::Context;
use crate::expression_to_str::expression_to_str;
use crate::expression_utils::{is_expression_forcing_multiple_lines, remove_outer_parentheses};
use crate::node::Ex;
use crate::types::FormattedLines;

/// The kinds of expression whose last child is written last, with no bracket after it.
pub(crate) const OPEN_ENDED: [&str; 11] = [
    "expr",
    "c_dict_element",
    "eq_dict_element",
    "asless_actual_not_test",
    "asless_actual_neg_expr",
    "asless_actual_bitw_not",
    "await_expr",
    "assnmnt_expr",
    "func_arg_regular",
    "func_arg_inf",
    "func_arg_typed",
];

/// The kinds whose last child the formatter writes without its outer parentheses.
const DROPS_PARENTHESES: [&str; 3] = ["expr", "c_dict_element", "eq_dict_element"];

/// The lambda that ends `expression`, if there is one with no bracket after it.
pub(crate) fn lambda_at_end<'a>(expression: &Ex<'a>) -> Option<Ex<'a>> {
    if expression.is("lambda") {
        return Some(expression.clone());
    }
    if expression.is_token() || !OPEN_ENDED.contains(&expression.data()) {
        return None;
    }
    let last = expression.child(-1);
    if DROPS_PARENTHESES.contains(&expression.data()) {
        return lambda_at_end(&remove_outer_parentheses(&last));
    }
    lambda_at_end(&last)
}

/// The multi-line lambda that ends `expression`, formatted as `lines`, when a closing bracket on the next
/// line, indented by `bracket_indent`, would not end it.
pub(crate) fn unended_lambda<'a>(
    expression: &Ex<'a>,
    lines: &FormattedLines,
    bracket_indent: usize,
    context: &Context,
) -> Option<Ex<'a>> {
    if bracket_indent == context.statement_indent {
        return None;
    }
    let lambda = lambda_at_end(expression)?;
    let on_one_line = !is_expression_forcing_multiple_lines(&lambda, context.standalone_comments)
        && lines[last_code_line(lines)]
            .1
            .ends_with(&expression_to_str(&lambda));
    (!on_one_line).then_some(lambda)
}

/// The index of the last line that is neither blank nor a comment: those two have no line number.
fn last_code_line(lines: &FormattedLines) -> usize {
    lines
        .iter()
        .rposition(|(number, _)| number.is_some())
        .expect("an expression without code")
}

/// Add `suffix` after the lambda that ends `lines`.
pub(crate) fn push_after_lambda(
    lines: &mut FormattedLines,
    lambda: &Ex,
    suffix: &str,
    context: &Context,
) {
    if suffix.is_empty() {
        return;
    }
    let last_code = last_code_line(lines);
    if ends_with_match(lambda) {
        let statement_indent = context
            .single_indent_string
            .repeat(context.statement_indent / context.single_indent);
        lines.push((lines[last_code].0, format!("{statement_indent}{suffix}")));
    } else {
        lines[last_code].1.push_str(suffix);
    }
}

/// Whether the last statement in `block` is a `match`, which only a dedent ends.
fn ends_with_match(block: &Ex) -> bool {
    !block.is_token()
        && !block.is_empty()
        && (block.is("match_stmt") || ends_with_match(&block.child(-1)))
}
