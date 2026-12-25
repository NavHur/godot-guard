//! godot-guard's rules that read the parse tree: complexity scores, nested ternaries, syntax patterns, and
//! a script's Inputs.
//!
//! Ports `complexity.py` and `patterns.py` module for module, and what `interface.py` counts.

pub mod complexity;
pub mod inputs;
pub mod interface;
pub mod patterns;
