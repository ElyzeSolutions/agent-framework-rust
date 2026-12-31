//! An agent speaks again although nobody said something new.

use super::*;

const NEEDS: &str = "A2A agent 'remote' requires a real message or an explicit continuation token";

async fn refuses(builder: GroupChatBuilder, is_streamed: bool) {
    let workflow = builder.build().unwrap();
    let run = workflow.run("Investigate the incident".to_owned());
    let error = questions(run, is_streamed).await.unwrap_err();
    assert!(error.message().contains(NEEDS), "{error}");
}

#[tokio::test]
async fn test_consecutive_a2a_selection_rejects_empty_invocation_without_remote_call() {
    for is_streamed in [false, true] {
        let remote = asking("task-1", &[]);
        let builder = chat(&remote, &[], &["remote", "remote"]).await;
        refuses(builder, is_streamed).await;
        assert_eq!(remote.messages().len(), 1);
    }
}

#[tokio::test]
async fn test_a2a_reselection_after_textless_peer_rejects_empty_invocation() {
    for is_streamed in [false, true] {
        let remote = asking("task-1", &[]);
        let control = Content::function_call("control-1", "internal_control", "{}");
        let textless = ScriptedAgent::saying("textless", vec![control]);
        let speakers = &["remote", "textless", "remote"];
        let builder = chat(&remote, &[&textless], speakers).await;
        refuses(builder, is_streamed).await;
        assert_eq!((remote.messages().len(), textless.runs()), (1, 1));
    }
}

#[tokio::test]
async fn test_consecutive_session_backed_participant_still_receives_empty_turn() {
    for is_streamed in [false, true] {
        let peer = session_backed();
        let speakers = &["session-backed", "session-backed"];
        let builder = chat(&Remote::default(), &[&peer], speakers).await;
        let workflow = builder.build().unwrap();
        let run = workflow.run("Investigate the incident".to_owned());
        questions(run, is_streamed).await.unwrap();
        let inputs = peer.inputs();
        assert_eq!(inputs.len(), 2);
        assert_eq!(inputs[1].len(), 0);
    }
}
