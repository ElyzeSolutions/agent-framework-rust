//! What the caller gets of the work.

use agent_framework_core::types::{Content, Message};
use serde_json::{Value, json};

use super::{
    COMMITTED, ID, TALK, THREAD, TOKEN, WORK, Work, assert_done, at_once, later, reason, start,
    texts, usage,
};
use crate::support::cites::{assistant, cited, pages, search_result, url, url_note};
use crate::support::{Caller, call, content, of_type, text};
use agent_framework_core::types::AgentResponse;

#[tokio::test(start_paused = true)]
async fn test_provider_background_forwards_finish_reason_without_extra_update() {
    let cases = [
        ("stop", None),
        ("tool_calls", None),
        ("length", Some("max_output_tokens")),
        ("content_filter", Some("content_filter")),
        ("provider_specific", None),
    ];
    for (name, expected) in cases {
        let mut answer = texts("finished");
        answer.finish_reason = Some(reason(name));
        let answer = Work::new(later(answer)).run(json!({})).await;
        assert_eq!(answer["output"].as_array().unwrap().len(), 1);
        match expected {
            Some(reason) => {
                assert_eq!(answer["status"], "incomplete");
                assert_eq!(answer["incomplete_details"], json!({"reason": reason}));
            }
            None => assert_done(&answer),
        }
    }
}

#[tokio::test(start_paused = true)]
async fn test_provider_background_forwards_finish_reason_without_output() {
    let answer = AgentResponse {
        finish_reason: Some(reason("content_filter")),
        ..AgentResponse::default()
    };
    let answer = Work::new(later(answer)).run(json!({})).await;
    assert_eq!(answer["output"], json!([]));
    assert_eq!(answer["status"], "incomplete");
    assert_eq!(answer["incomplete_details"]["reason"], "content_filter");
}

#[tokio::test(start_paused = true)]
async fn test_provider_background_uses_response_total_once() {
    let totals = [
        (Some(json!({"input_token_count": 9})), 9),
        (Some(json!({"input_token_count": 0})), 0),
        (Some(json!({})), 4),
        (Some(json!({"provider_call_count": 1})), 4),
        (None, 4),
    ];
    for (total, expected) in totals {
        let mut message = Message::assistant("done");
        message
            .contents
            .push(usage(json!({"input_token_count": 4})));
        let mut answer = AgentResponse::new(vec![message]);
        answer.usage_details = total.clone().map(|it| serde_json::from_value(it).unwrap());
        let answer = Work::new(at_once(answer)).run(json!({})).await;
        assert_done(&answer);
        assert_eq!(answer["usage"]["input_tokens"], expected, "{total:?}");
    }
}

fn part_of(item: &str, number: &str, index: u32) -> Value {
    json!({"openai": {"item_id": item, number: index}})
}

fn words(text: &str, item: &str, has_source: bool) -> Content {
    let notes = has_source.then(|| url_note(0, text.trim_end().len()));
    let mut words = cited(text, notes.into_iter().collect());
    words.additional_properties = crate::support::map(part_of(item, "content_index", 0));
    words
}

#[tokio::test(start_paused = true)]
async fn test_provider_background_preserves_completed_parts_and_citation_offsets() {
    let id = "rs_0123456789abcdef00reasn0reasn0reasn0reasn0reasn012";
    let thought = |text: &str, index| {
        let place = part_of(id, "summary_index", index);
        content(json!({
            "type": "text_reasoning", "id": id, "text": text, "additional_properties": place,
            "protected_data": (index == 0).then_some("opaque"),
        }))
    };
    for has_first in [false, true] {
        let message = assistant(vec![
            thought("First.", 0),
            thought("Second.", 1),
            words("See ", "msg_first", has_first),
            words("Python", "msg_second", true),
        ]);
        let mut answer = AgentResponse::new(vec![message]);
        answer.finish_reason = Some(reason("stop"));
        let work = Work::new(at_once(answer));
        let caller = work.caller();
        let more = json!({"store": true, "background": true});
        let reply = caller.say_with("hello", true, more).await;
        let answer = reply.complete();
        let reasoning = &reply.output_of("reasoning")[0];
        let summary = reasoning["summary"].as_array().unwrap();
        let summary: Vec<&Value> = summary.iter().map(|part| &part["text"]).collect();
        assert_eq!(summary, ["First.", "Second."]);
        assert_eq!(reasoning["encrypted_content"], "opaque");
        let message = &of_type(answer["output"].as_array().unwrap(), "message")[0];
        let parts = message["content"].as_array().unwrap();
        assert_eq!(
            (&parts[0]["text"], &parts[1]["text"]),
            (&json!("See "), &json!("Python"))
        );
        let first = if has_first {
            json!([url(0, 3)])
        } else {
            json!([])
        };
        assert_eq!(parts[0]["annotations"], first);
        let last = url(0, 6);
        assert_eq!(parts[1]["annotations"], json!([last]));
        let notes = reply.events_of("response.output_text.annotation.added");
        let places: Vec<&Value> = notes.iter().map(|event| &event["content_index"]).collect();
        let expected: &[i32] = if has_first { &[0, 1] } else { &[1] };
        assert_eq!(places, expected);
        assert_eq!(notes.last().unwrap()["annotation"], last);
        let done = reply.events_of("response.content_part.done");
        let done = done.iter().find(|event| event["content_index"] == 1);
        assert_eq!(done.unwrap()["part"], parts[1]);
        let items = reply.events_of("response.output_item.done");
        let item = items
            .iter()
            .find(|event| event["item"]["type"] == "message");
        assert_eq!(item.unwrap()["item"], *message);
    }
}

#[tokio::test(start_paused = true)]
async fn test_provider_background_attaches_tool_result_sources_to_final_answer() {
    let last = "Python 3.13.15 is out.";
    let mut answer = AgentResponse::new(vec![
        assistant(vec![
            text("Let me search."),
            call("call_1", "web_search", json!({})),
        ]),
        Message::tool(vec![search_result("call_1")]),
        Message::assistant(last),
    ]);
    answer.finish_reason = Some(reason("stop"));
    let answer = Work::new(at_once(answer)).run(json!({})).await;
    assert_done(&answer);
    let messages = of_type(answer["output"].as_array().unwrap(), "message");
    let parts = messages.iter().map(|item| &item["content"][0]);
    let parts: Vec<&Value> = parts.collect();
    assert_eq!(parts[0]["text"], "Let me search.");
    assert_eq!(parts[0]["annotations"], json!([]));
    assert_eq!(parts[1]["text"], last);
    let sources = json!(pages(last));
    assert_eq!(parts[1]["annotations"], sources);
}

#[tokio::test(start_paused = true)]
async fn test_provider_background_keeps_private_token_under_outer_response() {
    let work = Work::new(later(texts("finished")));
    let host = crate::support::parse_with(work.host(), crate::test_responses::settings);
    let caller = Caller::local(host).with_header("x-agent-response-id", ID);
    start(&caller, json!({"temperature": 0.35})).await;
    let answer = caller.until_done(ID).await;
    assert_done(&answer);
    assert!(!answer.to_string().contains(TOKEN));
    let requests = work.agent.requests();
    assert_eq!(requests.len(), 2);
    for request in &requests {
        assert_eq!(request.options.extra["background"], true);
        assert_eq!(request.options.temperature, Some(0.35));
    }
    let token = requests[1].options.continuation_token.clone().unwrap();
    assert_eq!(token.0, super::token());
    let saved = work.sessions.get(ID).unwrap();
    assert_eq!(saved.service_id(), Some(json!(THREAD)));
    let state = work.state().unwrap();
    assert_eq!(state["completed"], true);
    assert_eq!(state["continuation_token"], json!({"response_id": TOKEN}));

    // The next answer has no work at the service, and the saved one stays as it is.
    let next = Work {
        agent: Work::new(at_once(texts("next"))).agent,
        ..work.clone()
    };
    let next = Caller::local(next.host());
    let more = json!({"previous_response_id": ID});
    let reply = next.say_with("next", false, more).await;
    reply.complete();
    assert_eq!(work.sessions.state(&reply.id(), WORK), None);
    assert_eq!(work.state().unwrap()["completed"], true);
}

#[tokio::test(start_paused = true)]
async fn test_provider_background_conversation_head_omits_private_recovery_token() {
    let work = Work::new(later(texts("done")));
    assert_done(&work.run(json!({"conversation": TALK})).await);
    assert_eq!(work.state().unwrap()["completed"], true);
    assert_eq!(work.head(WORK), None);
    assert_eq!(work.head(COMMITTED), Some(json!(ID)));
}
