//! The search on the web and the shell.

use std::sync::Arc;
use std::time::Duration;

use agent_framework_agent::ChatAgent;
use agent_framework_core::{BoxFuture, Tool, ToolRunner};
use agent_framework_testkit::Logs;
use agent_framework_tools::shell::{
    ShellApproval, ShellEnvironmentOptions, ShellEnvironmentProvider, ShellError, ShellExecutor,
    ShellFunction, ShellResult, shell_function,
};

use crate::harness::{Offers, harness, ids, names_of, of};
use crate::talk::free;

fn is_search(tool: &Tool) -> bool {
    matches!(tool.runner(), ToolRunner::Service(json) if json["type"] == "web_search")
}

fn has_search(agent: &ChatAgent) -> bool {
    agent.options().tools.iter().any(is_search)
}

#[test]
fn test_create_harness_agent_auto_adds_web_search_tool() {
    assert!(has_search(&of(&Offers::search()).build().unwrap()));
}

#[test]
fn test_create_harness_agent_disable_web_search() {
    let agent = of(&Offers::search()).without_web_search();
    assert!(!has_search(&agent.build().unwrap()));
}

#[test]
fn test_create_harness_agent_no_web_search_when_unsupported() {
    assert!(!has_search(&harness().build().unwrap()));
}

#[test]
fn test_create_harness_agent_logs_warning_when_no_web_search() {
    let logs = Logs::start();
    harness().build().unwrap();
    let warnings = logs.warnings();
    assert!(
        warnings
            .iter()
            .any(|line| line.contains("no search on the web")),
        "{warnings:?}"
    );
}

/// A shell that does nothing.
struct NoShell;

impl ShellExecutor for NoShell {
    fn start(&self) -> BoxFuture<'_, Result<(), ShellError>> {
        Box::pin(std::future::ready(Ok(())))
    }

    fn close(&self) -> BoxFuture<'_, Result<(), ShellError>> {
        Box::pin(std::future::ready(Ok(())))
    }

    fn run<'a>(
        &'a self,
        _: &'a str,
        _: Option<Duration>,
    ) -> BoxFuture<'a, Result<ShellResult, ShellError>> {
        Box::pin(std::future::ready(Err(ShellError::Session(String::new()))))
    }
}

fn shell() -> (Tool, ShellEnvironmentProvider) {
    let executor: Arc<dyn ShellExecutor> = Arc::new(NoShell);
    let function = ShellFunction::default();
    let text = "Runs a command.".to_owned();
    let tool = shell_function(
        Arc::clone(&executor),
        function,
        text,
        ShellApproval::Required,
    );
    let options = ShellEnvironmentOptions::default();
    (tool, ShellEnvironmentProvider::new(executor, options))
}

#[test]
fn test_create_harness_agent_adds_shell_tool_and_provider() {
    let client = Offers::shell();
    let (tool, about) = shell();
    let agent = of(&client).without_web_search().shell(tool, about);
    let agent = agent.build().unwrap();
    assert_eq!(names_of(&agent.options().tools), ["run_shell"]);
    assert_eq!(*client.shells.lock().unwrap(), ["run_shell"]);
    assert!(ids(&agent).contains(&ShellEnvironmentProvider::ID));
}

/// The program makes the provider with its own settings, and the agent takes this one.
#[test]
fn test_create_harness_agent_shell_passes_custom_options() {
    let (tool, about) = shell();
    let agent = of(&Offers::shell()).without_web_search();
    let agent = agent
        .shell(tool, about.with_id("my_shell"))
        .build()
        .unwrap();
    assert!(ids(&agent).contains(&"my_shell"));
}

#[test]
fn test_create_harness_agent_shell_skipped_when_unsupported() {
    let logs = Logs::start();
    let (tool, about) = shell();
    let agent = harness().without_web_search().shell(tool, about);
    let agent = agent.build().unwrap();
    let warnings = logs.warnings();
    assert!(
        warnings.iter().any(|line| line.contains("no shell")),
        "{warnings:?}"
    );
    assert!(!ids(&agent).contains(&ShellEnvironmentProvider::ID));
    assert_eq!(names_of(&agent.options().tools), Vec::<String>::new());
}

#[test]
fn test_create_harness_agent_no_shell_by_default() {
    let agent = of(&Offers::shell()).without_web_search().build().unwrap();
    assert!(!ids(&agent).contains(&ShellEnvironmentProvider::ID));
    let own = free("own", "");
    let agent = of(&Offers::shell()).agent(|agent| agent.tools(own));
    let agent = agent.build().unwrap();
    assert_eq!(names_of(&agent.options().tools), ["own"]);
}
