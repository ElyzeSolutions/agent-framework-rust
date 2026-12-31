//! A check looks at the output of a run before it goes into the history.

use agent_framework_core::{Session, keys};
use agent_framework_engine::SaveGate;
use agent_framework_testkit::{
    FakeClient, TestAgent, answer, describe, history, recorded_results, say,
};

use super::{Strict, call, gives};

async fn held_run(is_streamed: bool, saves_each_call: bool, is_allowed: bool) -> (Session, u32) {
    let client = FakeClient::new([
        answer(vec![call("1", "lookup")]),
        answer(vec![call("2", "lookup")]),
        say("done"),
    ]);
    let lookup = gives("lookup", "found");
    let mut agent =
        TestAgent::with_history(&client, std::slice::from_ref(&lookup)).provider(Strict);
    agent.saves_each_call = saves_each_call;
    let gate = SaveGate::new();
    agent.gate = Some(gate.clone());
    let session = Session::new();
    let mut held = gate.hold().unwrap();
    let played = agent.run(&session, ["go"], is_streamed).await;
    // The later calls see the earlier ones, although no history has them.
    let requests = client.requests();
    let expected = [
        "user:text:go",
        "assistant:function_call:1",
        "tool:function_result:1",
        "assistant:function_call:2",
        "tool:function_result:2",
    ];
    assert_eq!(describe(requests[2].messages.visible()), expected);
    assert_eq!(played.response().text(), "done");
    assert_eq!(history(&session).len(), 0);
    if is_allowed {
        held.release().await.unwrap();
    }
    drop(held);
    (session, lookup.call_count())
}

#[tokio::test]
async fn an_allowed_output_is_saved_once() {
    for (is_streamed, saves_each_call) in
        [(false, false), (false, true), (true, false), (true, true)]
    {
        let (session, calls) = held_run(is_streamed, saves_each_call, true).await;
        let expected = [
            "user:text:go",
            "assistant:function_call:1",
            "tool:function_result:1",
            "assistant:function_call:2",
            "tool:function_result:2",
            "assistant:text:done",
        ];
        assert_eq!(describe(&history(&session)), expected);
        assert_eq!(calls, 2);
        assert!(!session.contains(keys::SETTLEMENT));
    }
}

/// The output is lost, and the results of the tools stay in the record: the tools did their work.
#[tokio::test]
async fn a_refused_output_never_reaches_the_history() {
    for (is_streamed, saves_each_call) in
        [(false, false), (false, true), (true, false), (true, true)]
    {
        let (session, _) = held_run(is_streamed, saves_each_call, false).await;
        assert_eq!(history(&session).len(), 0);
        assert_eq!(recorded_results(&session).len(), 2);
        let text = serde_json::to_string(&session).unwrap();
        assert!(!text.contains("done"));
    }
}
