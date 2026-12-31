//! What happens when the interpreter or the run fails.

use std::sync::Arc;

use agent_framework_agent::ChatAgent;
use agent_framework_core::types::FunctionCall;
use agent_framework_core::{BoxFuture, StopToken, ToolContext};
use agent_framework_monty::{
    FileMount, HostFailure, MontyError, MontyOptions, MontyRuntime, MountMode, Program, Started,
    Step,
};
use agent_framework_testkit::{FakeClient, answer, in_time, say};
use serde_json::{Value, json};
use tokio::sync::Notify;

use crate::common::{Play, Script, errors, execute, guest, provider, texts, try_execute};

struct Missing;

impl MontyRuntime for Missing {
    fn start(&self, _: Program) -> BoxFuture<'_, Result<Started, MontyError>> {
        let error = MontyError::Unavailable("no file /home/me/monty".to_owned());
        Box::pin(std::future::ready(Err(error)))
    }
}

#[tokio::test]
async fn a_missing_interpreter_is_a_clear_error() {
    let text = "Monty is not available, so the code did not run";
    for detailed_errors in [false, true] {
        let options = MontyOptions {
            detailed_errors,
            ..MontyOptions::default()
        };
        let contents = execute(&provider(Arc::new(Missing), options).tool(), "print(1)").await;
        assert_eq!(contents.len(), 1);
        let details = errors(&contents)[0].error_details.clone().unwrap();
        assert!(details.starts_with(text));
        // The path is for the log and for the program.
        assert_eq!(details.contains("/home/me"), detailed_errors);
    }
}

#[tokio::test]
async fn questions_that_nobody_can_answer_end_the_run() {
    for (step, text) in [
        (
            Step::Name("secret".to_owned()),
            Some("Name lookup not supported: 'secret'"),
        ),
        (Step::Wait(vec![7]), None),
    ] {
        let script = Script::new([Play::Step(step), Play::Print("not here")]);
        let tool = provider(Arc::new(script.clone()), MontyOptions::default()).tool();
        let contents = execute(&tool, "x").await;
        assert_eq!(contents.len(), 1);
        assert_eq!(errors(&contents)[0].error_details.as_deref(), text);
        assert_eq!(script.answers(), []);
    }
}

#[tokio::test]
async fn a_failure_in_the_middle_gives_no_output_and_no_files() {
    let folder = tempfile::tempdir().unwrap();
    let written = guest(|mut guest| async move {
        guest.print("half done");
        std::fs::write(guest.file("/input/half.txt").await?, "half").unwrap();
        Err(HostFailure::new("ValueError", "a secret of the program"))
    });
    let error = MontyError::Runtime("a secret of the program".to_owned());
    let broken = Script::new([Play::Print("half done"), Play::Fail(error)]);
    for runtime in [written, Arc::new(broken)] {
        let options = MontyOptions {
            workspace_root: Some(folder.path().to_owned()),
            ..MontyOptions::default()
        };
        let contents = execute(&provider(runtime, options).tool(), "x").await;
        assert_eq!(contents.len(), 1);
        assert_eq!(errors(&contents)[0].error_details, None);
    }
}

/// Says when the program is gone.
struct Gone(Arc<Notify>);

impl Drop for Gone {
    fn drop(&mut self) {
        self.0.notify_one();
    }
}

#[tokio::test]
async fn a_stop_of_the_run_ends_the_program() {
    let (started, gone) = (Arc::new(Notify::new()), Arc::new(Notify::new()));
    let runtime = {
        let (started, gone) = (Arc::clone(&started), Arc::clone(&gone));
        guest(move |_| {
            let (started, gone) = (Arc::clone(&started), Gone(Arc::clone(&gone)));
            async move {
                let _gone = gone;
                started.notify_one();
                std::future::pending::<()>().await;
                Ok(Value::Null)
            }
        })
    };
    let tool = provider(runtime, MontyOptions::default()).tool();
    let stop = StopToken::new();
    let context = ToolContext {
        stop: stop.clone(),
        ..ToolContext::default()
    };
    let (result, ()) = in_time(async {
        tokio::join!(try_execute(&tool, "code", context), async {
            started.notified().await;
            stop.stop("enough");
        })
    })
    .await;
    assert!(result.is_err());
    in_time(gone.notified()).await;
}

#[tokio::test]
async fn an_agent_inside_of_the_code_uses_the_same_turn() {
    let folder = tempfile::tempdir().unwrap();
    let mount = FileMount::new(folder.path(), "/work").unwrap();
    let runtime = guest(|mut guest| async move {
        if guest.program.code.ends_with("inner") {
            return Ok(json!("from the inner code"));
        }
        guest.call_tool("helper", json!({"task": "go"})).await
    });
    let options = MontyOptions {
        file_mounts: vec![mount.with_mode(MountMode::ReadWrite)],
        ..MontyOptions::default()
    };
    let provider = Arc::new(provider(runtime, options));
    let call = FunctionCall::new("1", "execute_code", r#"{"code": "inner"}"#);
    let client = FakeClient::new([answer(vec![call.into()]), say("the helper is done")]);
    let helper = ChatAgent::builder(client.clone()).name("helper");
    let helper = helper.shared_provider(Arc::<_>::clone(&provider) as _);
    let helper = helper.build().unwrap().as_tool().build().unwrap();
    provider.add_tools([helper]);
    let contents = in_time(execute(&provider.tool(), "outer")).await;
    assert_eq!(texts(&contents), ["\"the helper is done\""]);
    assert_eq!(client.calls(), 2);
}
