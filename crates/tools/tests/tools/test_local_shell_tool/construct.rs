use agent_framework_core::types::JsonMap;
use agent_framework_core::{BoxFuture, ToolContext};
use agent_framework_tools::shell::parts::{Dialect, command_script};
use agent_framework_tools::shell::{
    OutputLimits, ShellApproval, ShellFunction, ShellPolicy, shell_function,
};
use serde_json::{Value, json};

use std::ffi::OsStr;

use super::*;
use crate::host::FakeHost;

fn arguments(command: &str) -> JsonMap {
    JsonMap::from_iter([("command".to_owned(), Value::from(command))])
}

#[test]
fn test_local_shell_rejects_invalid_output_limit_before_execution() {
    for (stdout, stderr, name) in [(0, 1024, "stdout"), (1024, 0, "stderr")] {
        let options = LocalShellOptions {
            limits: OutputLimits { stdout, stderr },
            ..LocalShellOptions::default()
        };
        let error = LocalShellTool::new(options).unwrap_err().to_string();
        let expected = format!("max_{name}_bytes must be positive");
        assert!(error.starts_with(&expected), "{error}");
    }
}

#[test]
fn test_local_shell_tool_handles_mode_and_environment_variants() {
    let host = FakeHost::posix(&["/bin/sh"]);
    let host = host.with("INHERITED", "yes").with("PATH", "/usr/bin");
    let host: Arc<FakeHost> = Arc::new(host);
    let with = |name: &str, clean_env| {
        let env = [(name, "1"), ("PATH", "/bin")];
        let env = env.map(|(name, value)| (name.to_owned(), Some(value.to_owned())));
        tool(LocalShellOptions {
            env: env.into(),
            clean_env,
            host: Arc::clone(&host) as _,
            ..stateless()
        })
    };
    let inherited = with("EXTRA", false).variables().unwrap();
    assert_eq!(inherited[OsStr::new("INHERITED")], "yes");
    assert_eq!(inherited[OsStr::new("EXTRA")], "1");
    let clean = with("ONLY", true).variables().unwrap();
    assert_eq!(clean[OsStr::new("ONLY")], "1");
    assert!(!clean.contains_key(OsStr::new("INHERITED")));

    let removed = tool(LocalShellOptions {
        env: [("INHERITED".to_owned(), None)].into(),
        host,
        ..stateless()
    });
    let removed = removed.variables().unwrap();
    assert!(!removed.contains_key(OsStr::new("INHERITED")));
}

#[test]
fn test_shell_path_without_full_directories_is_rejected() {
    let path = |path: Option<&str>| ("PATH".to_owned(), path.map(str::to_owned));
    let cases = [
        (path(Some(".")), false),
        (path(Some("bin")), false),
        (path(Some("")), false),
        (path(None), false),
        (("ONLY".to_owned(), Some("1".to_owned())), true),
    ];
    for (variable, clean_env) in cases {
        for options in [persistent(), stateless()] {
            let options = LocalShellOptions {
                env: [variable.clone()].into(),
                clean_env,
                ..options
            };
            let error = LocalShellTool::new(options).unwrap_err().to_string();
            assert!(
                error.contains("at least one full directory path"),
                "{error}"
            );
        }
    }
}

#[tokio::test]
async fn test_local_shell_tool_stateless_start_is_noop() {
    let tool = tool(stateless());
    tool.start().await.unwrap();
    assert!(tool.session().is_none());
    tool.close().await.unwrap();
}

#[tokio::test]
async fn test_local_shell_tool_as_function_returns_policy_errors() {
    let tool = tool(LocalShellOptions {
        policy: ShellPolicy::new().with_denylist(["pwd"]).unwrap(),
        ..persistent()
    });
    let function = tool.as_function(ShellFunction {
        description: Some("custom shell".to_owned()),
        ..ShellFunction::default()
    });
    let result = function.invoke_raw(arguments("pwd"), ToolContext::default());
    let result = result.await.unwrap();
    let result = result.as_str().unwrap();
    assert!(
        result.starts_with("Command rejected by policy: "),
        "{result}"
    );
    assert_eq!(function.spec().description, "custom shell");
    assert!(tool.session().is_none());
}

#[test]
fn test_local_shell_tool_resets_workdir_with_powershell_paths() {
    let script = command_script(Dialect::PowerShell, Some("/it's here"), "dir", "mark");
    let go = "try { Microsoft.PowerShell.Management\\Set-Location -LiteralPath '/it''s here' -ErrorAction Stop; ";
    let (_, rest) = script.split_once(go).unwrap();
    assert!(rest.contains("Invoke-Expression"), "{script}");
    // In a block of its own the variables of the command would go away.
    assert!(script.starts_with(". {"), "{script}");
}

#[test]
fn test_as_function_wires_kind_and_approval() {
    let tool = tool(LocalShellOptions::default());
    let function = tool.as_function(ShellFunction {
        name: "shell_exec".to_owned(),
        ..ShellFunction::default()
    });
    let spec = function.spec();
    assert_eq!(spec.name, "shell_exec");
    assert_eq!(spec.kind.as_deref(), Some("shell"));
    assert!(spec.needs_approval);
}

struct Fixed(ShellResult);

impl ShellExecutor for Fixed {
    fn start(&self) -> BoxFuture<'_, Result<(), ShellError>> {
        Box::pin(async { Ok(()) })
    }

    fn close(&self) -> BoxFuture<'_, Result<(), ShellError>> {
        Box::pin(async { Ok(()) })
    }

    fn run<'a>(
        &'a self,
        _: &'a str,
        _: Option<Duration>,
    ) -> BoxFuture<'a, Result<ShellResult, ShellError>> {
        Box::pin(async { Ok(self.0.clone()) })
    }
}

#[tokio::test]
async fn test_as_function_preserves_structured_shell_result() {
    let mut shell_result = ShellResult::new("partial output", "command failed", 3);
    shell_result.duration = Duration::from_millis(12);
    shell_result.truncated = true;
    shell_result.timed_out = true;
    let function = shell_function(
        Arc::new(Fixed(shell_result.clone())),
        ShellFunction::default(),
        "A shell".to_owned(),
        ShellApproval::NotRequired,
    );
    let result = function.invoke(arguments("ignored"), ToolContext::default());
    let result = result.await.unwrap();
    let [content] = result.as_slice() else {
        panic!("{result:?}");
    };
    assert_eq!(content.as_text(), Some(&*shell_result.format_for_model()));
    let expected = json!({
        "stdout": "partial output",
        "stderr": "command failed",
        "exit_code": 3,
        "truncated": true,
        "timed_out": true,
    });
    let properties = Value::Object(content.additional_properties.clone());
    assert_eq!(properties, expected);
    let raw = function.invoke_raw(arguments("ignored"), ToolContext::default());
    assert_eq!(raw.await.unwrap(), shell_result.format_for_model());
}
