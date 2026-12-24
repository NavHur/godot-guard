//! A bare parenthesized statement nests as deep as the source does, so linting it must not use stack
//! for each level.

use gdlint::{Config, lint_code};

const NESTED_PARENS: usize = 40_000;
/// Under 14 bytes for each level: any recursion over the parentheses overflows it.
const SMALL_STACK_BYTES: usize = 512 * 1024;

#[test]
fn a_deeply_nested_statement_lints_on_a_small_stack() {
    let code = format!(
        "func f():\n\t{}1{}\n",
        "(".repeat(NESTED_PARENS),
        ")".repeat(NESTED_PARENS)
    );
    let config = Config::defaults();
    let names = std::thread::Builder::new()
        .stack_size(SMALL_STACK_BYTES)
        .spawn(move || {
            let tree = gdscript::parse(&code).expect("nested parentheses parse");
            let problems = lint_code(&code, &tree, &config);
            problems
                .iter()
                .map(|problem| problem.name)
                .collect::<Vec<_>>()
        })
        .expect("spawning the small-stack thread")
        .join()
        .expect("the statement is linted");
    assert!(names.contains(&"expression-not-assigned"), "{names:?}");
}
