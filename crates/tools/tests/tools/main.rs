//! The tests of the Python package `tools`.
#![cfg(test)]

mod host;
#[cfg(unix)]
mod processes;
#[cfg(unix)]
mod records;
#[cfg(unix)]
mod test_local_shell_tool;
mod test_policy;
#[cfg(unix)]
mod test_shell_killtree;
mod test_shell_parse_rc;
mod test_shell_resolve;
mod test_shell_result;
mod test_shell_truncate_and_quote;
