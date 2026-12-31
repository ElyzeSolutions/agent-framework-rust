//! Rules of the Python version that no Python test covers.

use agent_framework_core::ToolChoice;
use agent_framework_core::types::Content;
use agent_framework_engine::RunEnd;
use agent_framework_testkit::{FakeClient, Play, answer, contents, kinds, options, results, say};

use super::{call, gives};

#[tokio::test]
async fn a_call_runs_although_the_caller_said_that_there_is_no_tool_choice() {
    for is_streamed in [false, true] {
        let work = gives("work", "ok");
        let client = FakeClient::default()
            .with_final(answer(vec![call("1", "work")]))
            .with_final(say("done"));
        let mut options = options(std::slice::from_ref(&work));
        options.tool_choice = Some(ToolChoice::NONE);
        let played = Play::new(&client, options).run(is_streamed).await;
        assert_eq!((work.call_count(), client.calls()), (1, 2));
        assert_eq!(played.response().messages.last().unwrap().text(), "done");
        let end = played.end.unwrap().end;
        assert_eq!(
            end,
            RunEnd::Answered,
            "the choice of the caller is not a limit"
        );
    }
}

#[tokio::test]
async fn without_tools_in_the_options_no_call_runs() {
    let hidden = gives("hidden", "ok");
    let client = FakeClient::new([answer(vec![call("1", "hidden"), call("2", "gone")])]);
    let play = Play::new(&client, options(&[]));
    let play = play.config(|config| config.host_tools.push(hidden.clone()));
    let answer = play.whole().await.unwrap();
    assert_eq!(answer.end, RunEnd::Paused);
    assert_eq!((hidden.call_count(), client.calls()), (0, 1));
    assert_eq!(kinds(&answer.response.messages), ["function_call"; 2]);
}

#[tokio::test]
async fn an_unknown_name_beside_an_approval_waits_for_the_person_too() {
    let (guarded, free) = (gives("guarded", "ok").needs_approval(), gives("free", "ok"));
    let calls = ["free", "guarded", "gone"].map(|name| call(name, name));
    let client = FakeClient::new([answer(calls.to_vec())]);
    let play = Play::new(&client, options(&[guarded.clone(), free.clone()]));
    let answer = play.whole().await.unwrap();
    assert_eq!(answer.end, RunEnd::Paused);
    assert_eq!(
        (guarded.call_count(), free.call_count(), client.calls()),
        (0, 0, 1)
    );
    let all = contents(&answer.response.messages);
    let requests: Vec<&str> = all
        .iter()
        .filter_map(|content| content.as_approval_request())
        .filter_map(|request| request.function_call.as_function_call())
        .map(|call| call.call_id.as_str())
        .collect();
    assert_eq!(requests, ["free", "guarded", "gone"]);
    assert_eq!(results(&answer.response.messages), []);
}

#[tokio::test]
async fn the_messages_of_the_caller_never_change() {
    let work = gives("work", "ok");
    let mut input = agent_framework_core::types::Message::user("hello");
    input.contents.push(Content::text("two"));
    let client = FakeClient::new([answer(vec![call("1", "work")]), say("done")]);
    let play = Play::new(&client, options(&[work])).messages(vec![input.clone()]);
    let answer = play.whole().await.unwrap();
    let kept = &answer.conversation.entries()[0].message;
    assert_eq!(serde_json::json!(**kept), serde_json::json!(input));
    let count = answer.conversation.entries().len();
    assert_eq!(count, 3, "the last answer is not a part of the input");
}

#[tokio::test]
#[ignore = "finding 1"]
async fn review_result_closes_its_own_occurrence() {
    let (first, second) = (gives("first", "one"), gives("second", "two"));
    let mut a = call("shared", "first");
    let mut b = call("shared", "second");
    a.as_function_call_mut().unwrap().id = Some("a".into());
    b.as_function_call_mut().unwrap().id = Some("b".into());
    let mut done = Content::function_result("shared", "two");
    done.as_function_result_mut().unwrap().id = Some("b".into());
    let client = FakeClient::new([answer(vec![a, b, done]), say("done")]);
    Play::new(&client, options(&[first.clone(), second.clone()]))
        .whole()
        .await
        .unwrap();
    assert_eq!((first.call_count(), second.call_count()), (1, 0));
}

#[tokio::test]
#[ignore = "finding 5"]
async fn review_two_complete_json_calls_have_distinct_ids() {
    use agent_framework_testkit::update;

    let part = update(vec![Content::function_call("same", "work", "{}")]);
    let client = FakeClient::new([vec![part.clone(), part]]).then(say("done"));
    let work = gives("work", "ok");
    let played = Play::new(&client, options(std::slice::from_ref(&work)))
        .stream()
        .await;
    let ids: Vec<_> = played
        .contents()
        .filter_map(Content::as_function_call)
        .map(|call| call.id.clone())
        .collect();
    assert_eq!(ids.len(), 2);
    assert_ne!(ids[0], ids[1], "tool runs: {}", work.call_count());
    assert_eq!(work.call_count(), 2);
}
