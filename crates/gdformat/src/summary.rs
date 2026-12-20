//! What gdformat prints after the files, and the exit status it goes with.

/// `"s"` unless there is exactly one.
fn plural(count: usize) -> &'static str {
    if count == 1 { "" } else { "s" }
}

/// What `--check` prints after the files, and its exit status.
pub(crate) fn check_summary(files: usize, formattable: usize, failed: usize) -> Summary {
    if formattable == 0 {
        return Summary {
            stdout: format!("{files} file{} would be left unchanged\n", plural(files)),
            stderr: String::new(),
            exit_status: i32::from(failed != 0),
        };
    }
    let left_unchanged = files - formattable;
    Summary {
        stdout: String::new(),
        stderr: format!(
            "{formattable} file{} would be reformatted, {left_unchanged} file{} would be left unchanged.\n",
            plural(formattable),
            plural(left_unchanged)
        ),
        exit_status: 1,
    }
}

/// What formatting in place prints after the files, and its exit status.
pub(crate) fn format_summary(files: usize, reformatted: usize, failed: usize) -> Summary {
    let left_unchanged = files - reformatted;
    Summary {
        stdout: format!(
            "{reformatted} file{} reformatted, {left_unchanged} file{} left unchanged.\n",
            plural(reformatted),
            plural(left_unchanged)
        ),
        stderr: String::new(),
        exit_status: i32::from(failed != 0),
    }
}

pub(crate) struct Summary {
    pub stdout: String,
    pub stderr: String,
    pub exit_status: i32,
}
