//! The tests of the Python package `tools`.
#![cfg(test)]

mod host;
#[cfg(unix)]
mod processes;
mod test_policy;
#[cfg(unix)]
mod test_shell_killtree;
mod test_shell_resolve;
mod test_shell_result;
mod test_shell_truncate_and_quote;
