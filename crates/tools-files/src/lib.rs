//! File tools for the Seshat agent library: [`fs`] (`read_file`, `write_file`, `edit_file`, `apply_patch`, `list_dir`,
//! `glob` and, with the feature `search`, `grep`), and [`paths`], the rule that keeps a path the model gave inside the
//! working directory.

pub mod fs;
pub mod paths;
