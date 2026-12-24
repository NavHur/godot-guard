//! Trees nest as deep as the source does, so freeing one must not use stack for each level.

const NESTED_PARENS: usize = 40_000;
/// Under 14 bytes for each level: any recursion over the tree overflows it.
const SMALL_STACK_BYTES: usize = 512 * 1024;

#[test]
fn a_deeply_nested_tree_is_freed_on_a_small_stack() {
    let code = format!(
        "var x = {}1{}\n",
        "(".repeat(NESTED_PARENS),
        ")".repeat(NESTED_PARENS)
    );
    std::thread::Builder::new()
        .stack_size(SMALL_STACK_BYTES)
        .spawn(move || drop(gdscript::parse(&code).expect("nested parentheses parse")))
        .expect("spawning the small-stack thread")
        .join()
        .expect("the tree is parsed and freed");
}
