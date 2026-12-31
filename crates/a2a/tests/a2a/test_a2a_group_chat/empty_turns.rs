//! An agent has its turn again, and nobody said something since its last one.

use agent_framework_core::types::{Error, ErrorKind, JsonMap};
use agent_framework_workflows::Workflow;

use super::*;

const NO_MESSAGE: &str =
    "A2A agent 'remote' requires a real message or an explicit continuation token";

/// The other agent ends its first task. It has no second answer, so a second call fails the test.
fn answers_once() -> Remote {
    let remote = Remote::default();
    remote.add(ends("Remote answer"));
    remote
}

async fn refused(workflow: &Workflow, stream: bool) -> Error {
    let work = workflow.run("Investigate the incident".to_owned());
    let error = try_run(work, stream).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::AgentInvalidRequest);
    assert!(error.message().contains(NO_MESSAGE), "{error}");
    error
}

#[tokio::test]
async fn test_consecutive_a2a_selection_rejects_empty_invocation_without_remote_call() {
    for stream in [false, true] {
        let remote = answers_once();
        let agents = [named(&remote, "remote").await];
        let workflow = chat(agents, &["remote", "remote"]).build().unwrap();
        refused(&workflow, stream).await;
        assert_eq!(remote.calls().len(), 1);
    }
}

/// The answer of the peer has only a call of a tool, and the other participants never see one.
#[tokio::test]
async fn test_a2a_reselection_after_textless_peer_rejects_empty_invocation() {
    for stream in [false, true] {
        let remote = answers_once();
        let call = Content::function_call("control-1", "internal_control", JsonMap::new());
        let textless = ScriptedAgent::saying("textless", vec![call]);
        let agents = [
            Participant::from(named(&remote, "remote").await),
            (&textless).into(),
        ];
        let speakers = &["remote", "textless", "remote"];
        let workflow = chat(agents, speakers).build().unwrap();
        refused(&workflow, stream).await;
        assert_eq!(remote.calls().len(), 1);
        assert_eq!(textless.runs(), 1);
    }
}

#[tokio::test]
async fn test_consecutive_session_backed_participant_still_receives_empty_turn() {
    for stream in [false, true] {
        let agent = session_backed();
        let workflow = chat([&agent], &[PEER, PEER]).build().unwrap();
        let work = workflow.run("Investigate the incident".to_owned());
        run(work, stream).await;
        let inputs = agent.inputs();
        assert_eq!(inputs.len(), 2);
        assert_eq!(inputs[1], [""; 0]);
    }
}
