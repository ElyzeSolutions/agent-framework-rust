//! Containers with a program that stands in for `docker`. The tests with real containers need a service, so they are not here.

mod argv;
mod available;
mod cleanup;
mod construct;
mod session;
mod stateless;

use std::time::Duration;

use agent_framework_tools::shell::{DockerShellOptions, ShellExecutor, ShellFunction};

use crate::docker::{Docker, tool};
use crate::host::strings;
use crate::processes::{id_in, is_alive, until};

fn position(arguments: &[String], text: &str) -> usize {
    let position = arguments.iter().position(|argument| argument == text);
    position.unwrap_or_else(|| panic!("no {text} in {arguments:?}"))
}

fn after<'a>(arguments: &'a [String], option: &str) -> &'a str {
    &arguments[position(arguments, option) + 1]
}

/// A later option wins, so the ones of the program come after the ones of the tool.
fn assert_last(arguments: &[String], option: &str) {
    for ours in [
        "--user",
        "--network",
        "--memory",
        "--pids-limit",
        "--cap-drop",
        "--security-opt",
        "--read-only",
    ] {
        assert!(position(arguments, option) > position(arguments, ours));
    }
}
