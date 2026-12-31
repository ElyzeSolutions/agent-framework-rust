//! The tests of the Python package `tools`.
#![cfg(test)]

#[cfg(unix)]
mod docker;
mod executors;
mod host;
#[cfg(unix)]
mod processes;
#[cfg(unix)]
mod records;
#[cfg(unix)]
mod stdin;
#[cfg(unix)]
mod test_docker_shell_tool;
#[cfg(unix)]
mod test_local_shell_tool;
mod test_policy;
mod test_security;
mod test_shell_environment_provider;
mod test_shell_killtree;
mod test_shell_parse_rc;
mod test_shell_resolve;
mod test_shell_result;
mod test_shell_truncate_and_quote;
