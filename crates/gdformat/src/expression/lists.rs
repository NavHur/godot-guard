//! The comma-separated-list and key/value parts of gdtoolkit's `expression.py`.

use super::{format_concrete, format_standalone_expression};
use crate::context::{Context, ExpressionContext};
use crate::expression_utils::{is_any_comma, is_trailing_comma, remove_outer_parentheses};
use crate::lambda_end::{lambda_at_end, push_after_lambda, unended_lambda};
use crate::node::Ex;
use crate::types::FormattedLines;

pub(super) fn format_array_to_multiple_lines<'a>(
    expression: &Ex<'a>,
    expression_context: &ExpressionContext,
    context: &Context<'a>,
) -> FormattedLines {
    format_enclosed(expression, "[", "]", expression_context, context)
}

pub(super) fn format_dict_to_multiple_lines<'a>(
    expression: &Ex<'a>,
    expression_context: &ExpressionContext,
    context: &Context<'a>,
) -> FormattedLines {
    format_enclosed(expression, "{", "}", expression_context, context)
}

pub(super) fn format_args_to_multiple_lines<'a>(
    expression: &Ex<'a>,
    expression_context: &ExpressionContext,
    context: &Context<'a>,
) -> FormattedLines {
    format_enclosed(expression, "(", ")", expression_context, context)
}

pub(super) fn format_comma_separated_list<'a>(
    a_list: Vec<Ex<'a>>,
    expression_context: &ExpressionContext,
    context: &Context<'a>,
) -> FormattedLines {
    let fake_expression = Ex::fake(
        "comma_separated_list",
        a_list,
        expression_context.prefix_line,
        expression_context.suffix_line,
    );
    format_concrete(&fake_expression, expression_context, context)
}

/// `_format_array_to_multiple_lines`, `_format_dict_to_multiple_lines` and
/// `_format_args_to_multiple_lines`: the children between `open` and `close`, one per line.
fn format_enclosed<'a>(
    expression: &Ex<'a>,
    open: &str,
    close: &str,
    expression_context: &ExpressionContext,
    context: &Context<'a>,
) -> FormattedLines {
    let new_expression_context = ExpressionContext::new(
        format!("{}{open}", expression_context.prefix_string),
        expression_context.prefix_line,
        format!("{close}{}", expression_context.suffix_string),
        expression.end_line(),
    );
    format_comma_separated_list(expression.children(), &new_expression_context, context)
}

pub(super) fn format_kv_pair_to_multiple_lines<'a>(
    expression: &Ex<'a>,
    expression_context: &ExpressionContext,
    context: &Context<'a>,
) -> FormattedLines {
    let suffix = match expression.data() {
        "c_dict_element" | "kv_pair_pattern" => ":",
        _ => " =",
    };
    let key_expression_context = ExpressionContext::new(
        expression_context.prefix_string.clone(),
        expression_context.prefix_line,
        suffix,
        expression_context.suffix_line,
    );
    let mut key_lines =
        format_standalone_expression(&expression.child(0), &key_expression_context, context);
    let value = expression.child(1);
    let value_expression_context = ExpressionContext::new(
        "",
        value.line(),
        expression_context.suffix_string.clone(),
        expression_context.suffix_line,
    );
    key_lines.extend(format_standalone_expression(
        &value,
        &value_expression_context,
        context,
    ));
    key_lines
}

pub(super) fn format_comma_separated_list_to_multiple_lines<'a>(
    expression: &Ex<'a>,
    expression_context: &ExpressionContext,
    context: &Context<'a>,
) -> FormattedLines {
    let a_list = expression.children();
    let child_context = context.create_child_context(expression_context.prefix_line);
    let child_expression_context = ExpressionContext::new(
        "",
        expression_context.prefix_line,
        "",
        expression_context.suffix_line,
    );
    let list_is_empty = a_list.is_empty();
    let fake_expression = Ex::fake(
        "contextless_comma_separated_list",
        a_list,
        expression_context.prefix_line,
        expression_context.suffix_line,
    );
    let mut formatted_lines = vec![(
        Some(expression_context.prefix_line),
        format!(
            "{}{}",
            context.indent_string, expression_context.prefix_string
        ),
    )];
    if !list_is_empty {
        formatted_lines.extend(format_concrete(
            &fake_expression,
            &child_expression_context,
            &child_context,
        ));
    }
    formatted_lines.push((
        Some(expression_context.suffix_line),
        format!(
            "{}{}",
            context.indent_string, expression_context.suffix_string
        ),
    ));
    formatted_lines
}

pub(super) fn format_contextless_comma_separated_list_to_multiple_lines<'a>(
    expression: &Ex<'a>,
    context: &Context<'a>,
) -> FormattedLines {
    let a_list = expression.children();
    let elements: Vec<&Ex> = a_list.iter().filter(|node| !is_any_comma(node)).collect();
    let trailing_comma_present = a_list.last().is_some_and(is_trailing_comma);
    let mut formatted_lines = FormattedLines::new();
    for (i, element) in elements.iter().enumerate() {
        let suffix = if i != elements.len() - 1 || trailing_comma_present {
            ","
        } else {
            ""
        };
        let child_expression_context =
            ExpressionContext::new("", element.line(), suffix, element.end_line());
        place_comments_above(&elements[..i], element, &mut formatted_lines, context);
        formatted_lines.extend(format_standalone_expression(
            element,
            &child_expression_context,
            context,
        ));
    }
    if let Some(last) = elements.last().filter(|_| !trailing_comma_present) {
        end_last_element(last, &mut formatted_lines, context);
    }
    formatted_lines
}

/// Add a comma where the closing bracket after `element` would not end its lambda.
fn end_last_element<'a>(element: &Ex<'a>, lines: &mut FormattedLines, context: &Context<'a>) {
    // `context` is the elements'; their closing bracket is one level out.
    let bracket_indent = context.indent - context.single_indent;
    let written = remove_outer_parentheses(element);
    if let Some(lambda) = unended_lambda(&written, lines, bracket_indent, context) {
        push_after_lambda(lines, &lambda, ",", context);
    }
}

fn is_dict_element(element: &Ex) -> bool {
    !element.is_token() && matches!(element.data(), "c_dict_element" | "eq_dict_element")
}

/// Between a lambda and the next dictionary entry, comments from the first one indented no deeper than
/// the entry stay above it, and earlier ones stay in the body. gdtoolkit puts them all in the body.
fn place_comments_above(
    previous: &[&Ex],
    entry: &Ex,
    lines: &mut FormattedLines,
    context: &Context,
) {
    let Some(lambda) = previous
        .last()
        .and_then(|element| lambda_at_end(&remove_outer_parentheses(element)))
    else {
        return;
    };
    if !is_dict_element(entry) {
        return;
    }
    let entry_line = entry.line() as usize;
    // The source may be indented with other characters than the output.
    let indent_of = |line: usize| {
        let code = context.gdscript_code_lines[line];
        code.len() - code.trim_start().len()
    };
    let body_end_line = last_statement_end_line(&lambda);
    let comments = comments_in_gap(body_end_line, entry_line, context);
    let Some(body_count) = comments
        .iter()
        .position(|&(line, _)| indent_of(line) <= indent_of(entry_line))
    else {
        return;
    };

    // The comma after a body ending in `match` has its own line, below the body's comments.
    let comma = lines.pop_if(|(number, line)| number.is_some() && line.trim() == ",");
    let written = drop_written_past(lines, body_count);
    let body_indent = format!("{}{}", context.indent_string, context.single_indent_string);
    lines.extend(
        comments[written..body_count]
            .iter()
            .map(|(_, comment)| (None, format!("{body_indent}{comment}"))),
    );
    lines.extend(comma);
    lines.extend(
        comments[body_count..]
            .iter()
            .map(|(_, comment)| (None, format!("{}{comment}", context.indent_string))),
    );
}

/// The statements and branches whose last child is inside their block.
const BLOCK_PARENTS: [&str; 10] = [
    "if_stmt",
    "if_branch",
    "elif_branch",
    "else_branch",
    "while_stmt",
    "for_stmt",
    "for_stmt_typed",
    "match_stmt",
    "match_branch",
    "guarded_match_branch",
];

/// The source line on which the final statement of `lambda` ends.
fn last_statement_end_line(lambda: &Ex) -> usize {
    let mut statement = lambda.child(-1);
    // A block's own end is its DEDENT's, which may be on a later comment's or comma's line. A DEDENT
    // without a column also marks a statement that ends in a nested lambda.
    while matches!(&statement, Ex::Tree(tree) if BLOCK_PARENTS.contains(&tree.data)
        || tree.meta.is_some_and(|meta| meta.end_column.is_none()))
    {
        statement = statement.child(-1);
    }
    statement.end_line() as usize
}

/// The standalone comments, with their line numbers, between `entry_line` and the code above it, none
/// of them inside the lambda's final statement, which ends on `body_end_line`.
fn comments_in_gap<'c>(
    body_end_line: usize,
    entry_line: usize,
    context: &'c Context,
) -> Vec<(usize, &'c String)> {
    let gap_start = (body_end_line + 1..entry_line)
        .rev()
        .take_while(|&line| {
            // A line holding only the commas and parentheses that end the lambda is part of the gap.
            let code = context.gdscript_code_lines[line].trim();
            context.standalone_comments[line].is_some() || code.chars().all(|c| ",)".contains(c))
        })
        .last()
        .unwrap_or(entry_line);
    (gap_start..entry_line)
        .filter_map(|line| Some((line, context.standalone_comments[line].as_ref()?)))
        .collect()
}

/// The lambda's block may already have written some of the gap's comments. Drop those past the first
/// `keep`, and the blank lines at the end, and return how many stay.
fn drop_written_past(lines: &mut FormattedLines, keep: usize) -> usize {
    let mut written = lines
        .iter()
        .rev()
        .take_while(|(number, _)| number.is_none())
        .filter(|(_, line)| !line.is_empty())
        .count();
    while written > keep || lines.last().is_some_and(|(_, line)| line.is_empty()) {
        if let Some((_, line)) = lines.pop()
            && !line.is_empty()
        {
            written -= 1;
        }
    }
    written
}
