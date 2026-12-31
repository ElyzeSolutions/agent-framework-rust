//! Files and pages that a text names.

use agent_framework_core::types::{Content, Role, UsageDetails};
use agent_framework_testkit::{Act, agent_update};
use serde_json::{Value, json};

use crate::support::cites::{
    DOCS, FILE_SEARCH, WEB_SEARCH, cited, container_cite, container_file, container_note,
    container_updates, file_cite, file_note, file_search, file_search_item, found, page,
    result_with, says, search_updates, source_note, tool, update, url, url_note, url_of,
};
use crate::support::{Caller, Reply, agent, bare, content, host, of_type, stream, types};

async fn say(act: Act, is_stream: bool) -> Reply {
    Caller::local(host(&agent(act)))
        .say("Hello", is_stream)
        .await
}

fn notes(reply: &Reply, text: &str) -> Value {
    reply.part(text)["annotations"].clone()
}

#[tokio::test]
async fn test_function_result_container_file_citation_is_added_to_output_text() {
    let reply = say(Act::Stream(container_updates()), false).await;
    assert_eq!(notes(&reply, "Preparing the download."), json!([]));
    assert_eq!(
        notes(&reply, "Download result.txt"),
        json!([container_note()])
    );
}

#[tokio::test]
async fn test_framework_url_and_file_citations_are_added_to_output_text() {
    let all = vec![source_note(0, 1), url_note(0, 6), file_note()];
    let reply = say(stream(vec![vec![cited("Python sources", all)]]), false).await;
    let expected = json!([url(0, 6), file_cite()]);
    assert_eq!(notes(&reply, "Python sources"), expected);
}

fn usage(input: i64, output: i64) -> Content {
    let counts = UsageDetails::new().with(UsageDetails::INPUT, input);
    Content::usage(counts.with(UsageDetails::OUTPUT, output))
}

#[tokio::test]
async fn test_native_file_search_call_is_returned_before_cited_answer() {
    for is_stream in [false, true] {
        let [call, result] = file_search(FILE_SEARCH, "kestrel", "completed", json!([found()]));
        let answer = cited("Kestrel notes.", vec![file_note()]);
        let act = Act::Stream(vec![
            agent_update(Some("msg_search"), vec![call, usage(5, 1)]),
            agent_update(Some("msg_search"), vec![result, usage(10, 2)]),
            agent_update(Some("msg_answer"), vec![answer]),
        ]);
        let reply = say(act, is_stream).await;
        if is_stream {
            for step in ["in_progress", "searching", "completed"] {
                let name = format!("response.file_search_call.{step}");
                assert_eq!(reply.events_of(&name).len(), 1);
            }
        }
        let output = reply.output();
        assert_eq!(types(&output), ["file_search_call", "message"]);
        let expected = file_search_item(FILE_SEARCH, "kestrel", "completed", json!([found()]));
        assert_eq!(bare(&output[0]), expected);
        assert_eq!(notes(&reply, "Kestrel notes."), json!([file_cite()]));
        let usage = reply.answer()["usage"].clone();
        assert_eq!(usage["input_tokens"], 15);
        assert_eq!(usage["output_tokens"], 3);
        assert_eq!(usage["total_tokens"], 18);
    }
}

#[tokio::test]
async fn test_web_search_without_valid_action_is_omitted_without_failing_response() {
    for is_stream in [false, true] {
        for with_result in [false, true] {
            let call = json!({
                "type": "search_tool_call", "call_id": WEB_SEARCH, "tool_name": "web_search",
            });
            let result = json!({
                "type": "search_tool_result", "call_id": WEB_SEARCH, "tool_name": "web_search",
                "result": {"action": {}},
            });
            let mut contents = vec![content(call)];
            contents.extend(with_result.then(|| content(result)));
            contents.push(Content::text("answer"));
            let reply = say(stream(vec![contents]), is_stream).await;
            assert_eq!(types(&reply.output()), ["message"]);
            assert_eq!(reply.text(), "answer");
        }
    }
}

#[tokio::test]
async fn test_function_result_url_citations_wait_for_final_output_text() {
    let answer = "Python 3.13.15 is out.";
    let releases = "https://www.python.org/downloads/";
    let interim = "Let me search more.";
    let list = cited("Release list.", vec![page(releases, "Releases")]);
    let mut updates = search_updates(interim);
    updates.extend(tool(
        "web_search",
        "call_2",
        result_with("call_2", vec![list]),
    ));
    updates.push(agent_update(
        Some("msg_final"),
        vec![cited(answer, vec![url_note(0, 6)])],
    ));
    let reply = say(Act::Stream(updates), false).await;
    let round = ["function_call", "function_call_output", "message"];
    assert_eq!(types(&reply.output()), [round, round].concat());
    assert_eq!(notes(&reply, interim), json!([]));
    let end = answer.len();
    let expected = json!([
        url(0, 6),
        url_of(DOCS, "What's New", end, end),
        url_of(releases, "Releases", end, end),
    ]);
    assert_eq!(notes(&reply, answer), expected);
}

#[tokio::test]
async fn test_latest_pending_container_file_citation_replaces_same_filename() {
    let old = container_file("call_1", "cntr_old", "cfile_old", "result.txt");
    let new = container_file("call_2", "cntr_new", "cfile_new", "result.txt");
    let mut updates = tool("code_interpreter", "call_1", old);
    updates.push(says("msg_working", "Still working."));
    updates.extend(tool("code_interpreter", "call_2", new));
    updates.push(says("msg_final", "Download result.txt"));
    let reply = say(Act::Stream(updates), false).await;
    let expected = json!([container_cite("cntr_new", "cfile_new", "result.txt")]);
    assert_eq!(notes(&reply, "Download result.txt"), expected);
}

#[tokio::test]
async fn test_container_file_citations_require_complete_non_overlapping_filename_matches() {
    let files = [
        ("a", "a"),
        ("data", "data.csv"),
        ("metadata", "metadata.csv"),
        ("report", "report.txt"),
        ("my_report", "my report.txt"),
    ];
    let ids = |name: &str| (format!("cntr_{name}"), format!("cfile_{name}"));
    let mut updates = Vec::new();
    for (name, file) in files {
        let (container, id) = ids(name);
        let result = container_file(name, &container, &id, file);
        let call = crate::support::call(name, "code_interpreter", json!({}));
        updates.push(agent_update(None, vec![call]));
        updates.push(update(Role::TOOL, None, vec![result]));
    }
    updates.push(says("msg_preparing", "Preparing the download."));
    for name in ["metadata", "data", "a", "my_report", "report"] {
        let (_, file) = files.iter().find(|(known, _)| *known == name).unwrap();
        updates.push(says(&format!("msg_{name}"), &format!("Download {file}")));
    }
    let reply = say(Act::Stream(updates), false).await;
    assert_eq!(notes(&reply, "Preparing the download."), json!([]));
    for (name, file) in files {
        let (container, id) = ids(name);
        let expected = json!([container_cite(&container, &id, file)]);
        assert_eq!(notes(&reply, &format!("Download {file}")), expected);
    }
    assert_eq!(of_type(&reply.output(), "message").len(), 6);
}
