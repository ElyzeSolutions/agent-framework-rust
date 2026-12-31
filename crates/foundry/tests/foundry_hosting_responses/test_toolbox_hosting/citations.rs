//! Web addresses that belong to the result of a search.

use agent_framework_agent::ChatAgent;
use agent_framework_core::types::{Content, ContentKind, FunctionCall, FunctionResult};
use agent_framework_core::{AgentExt as _, Session};
use agent_framework_foundry::FoundryToolbox;
use agent_framework_foundry::toolbox::HostedRequest;
use agent_framework_mcp::{HOST_PAYLOAD, ResultContent};
use agent_framework_testkit::{
    FakeClient, answer, contents as all_contents, in_time, reloaded, say,
};
use serde_json::{Value, json};

use crate::support::{DOCS, call, docs, text, texts};
use crate::toolboxes::{Remote, of};

const SOURCE: &str = "https://example.test/source";

/// A server whose tool has this result.
async fn remote(result: Value) -> Remote {
    let remote = Remote::start().await;
    remote.set_tools([docs("never")]);
    remote.answer("tools/call", move |request| request.result(result.clone()));
    remote
}

async fn contents(toolbox: &FoundryToolbox) -> Vec<Content> {
    call(toolbox, DOCS, &of("ann", "1")).await.unwrap()
}

async fn search(result: &Value) -> Vec<Content> {
    contents(&remote(result.clone()).await.toolbox()).await
}

fn cited(url: &str, start: impl Into<Value>, end: impl Into<Value>) -> Value {
    let (start, end) = (start.into(), end.into());
    json!({"type": "url_citation", "url": url, "start_index": start, "end_index": end})
}

/// The citations of a content.
fn found(content: &Content) -> Value {
    json!(content.annotations)
}

/// What a content has for one citation.
fn citation(url: &str, span: Option<(usize, usize)>) -> Value {
    let mut citation = json!({"type": "citation", "url": url});
    if let Some((start, end)) = span {
        let region = json!({"type": "text_span", "start_index": start, "end_index": end});
        citation["annotated_regions"] = json!([region]);
    }
    json!([citation])
}

/// A block of text with citations of its own.
fn block(body: &str, citations: Value) -> Value {
    let mut block = text(body);
    block["_meta"] = json!({"annotations": citations});
    block
}

#[tokio::test]
async fn test_web_search_preserves_prose_and_citation_metadata() {
    let mut source = cited(SOURCE, 0, 4);
    source["title"] = "Source".into();
    let annotations = json!({"annotations": [source]});
    for (place, in_structured) in [
        ("", true),
        ("block", false),
        ("resource", false),
        ("block", true),
        ("resource", true),
    ] {
        let mut resource = json!({"uri": "about:web-search", "text": "Mars is red."});
        if place == "resource" {
            resource["_meta"] = annotations.clone();
        }
        let mut block = json!({"type": "resource", "resource": resource});
        if place == "block" {
            block["_meta"] = annotations.clone();
        }
        let mut structured = json!({"query": "Mars"});
        if in_structured {
            structured["annotations"] = annotations["annotations"].clone();
        }
        let result = json!({"content": [block], "structuredContent": structured});
        let contents = search(&result).await;
        assert_eq!(texts(&contents)[0], "Mars is red.");
        assert_eq!(json_of(&contents[1]), structured);
        let span = (!place.is_empty()).then_some((0, 4));
        let mut expected = citation(SOURCE, span);
        expected[0]["title"] = "Source".into();
        let cited = &contents[usize::from(place.is_empty())];
        assert_eq!(found(cited), expected, "{place} {in_structured}");
    }
}

/// The JSON in the text of a content.
fn json_of(content: &Content) -> Value {
    serde_json::from_str(content.as_text().unwrap()).unwrap()
}

#[tokio::test]
async fn test_web_search_keeps_aggregate_citations_unbound_when_content_has_multiple_blocks() {
    let structured = json!({"annotations": [cited(SOURCE, 0, 5)]});
    let blocks = [text("First"), text("Second")];
    let contents = search(&json!({"content": blocks, "structuredContent": structured})).await;
    assert_eq!(texts(&contents)[..2], ["First", "Second"]);
    assert_eq!(json_of(&contents[2]), structured);
    assert_eq!(
        (&contents[0].annotations, &contents[1].annotations),
        (&None, &None)
    );
    assert_eq!(found(&contents[2]), citation(SOURCE, None));
}

#[tokio::test]
async fn test_web_search_keeps_block_citations_with_their_owning_text() {
    let url = |name| format!("https://example.test/{name}");
    let (first, second) = (cited(&url("first"), 0, 5), cited(&url("second"), 0, 6));
    let other = cited(&url("other"), 0, 5);
    let contents = search(&json!({
        "content": [block("First", json!([first])), block("Second", json!([second]))],
        "structuredContent": {"annotations": [first, second, other]},
    }))
    .await;
    assert_eq!(contents.len(), 3);
    let expected = [
        citation(&url("first"), Some((0, 5))),
        citation(&url("second"), Some((0, 6))),
        citation(&url("other"), None),
    ];
    assert_eq!(contents.iter().map(found).collect::<Vec<_>>(), expected);
}

#[tokio::test]
async fn test_web_search_keeps_repeated_aggregate_citations_not_matched_to_a_block() {
    let source = cited(SOURCE, 0, 5);
    let contents = search(&json!({
        "content": [block("First", json!([source])), text("Second")],
        "structuredContent": {"annotations": [source, source]},
    }))
    .await;
    assert_eq!(found(&contents[0]), citation(SOURCE, Some((0, 5))));
    assert_eq!(contents[1].annotations, None);
    assert_eq!(found(&contents[2]), citation(SOURCE, None));
}

#[tokio::test]
async fn test_web_search_keeps_citations_on_non_text_blocks_without_a_span() {
    let url = "https://example.test/image";
    let source = cited(url, 0, 5);
    let meta = json!({"annotations": [source]});
    let image = json!({"type": "image", "data": "eA==", "mimeType": "image/png", "_meta": meta});
    let structured = json!({"annotations": [source]});
    let blocks = [image, text("Search prose")];
    let contents = search(&json!({"content": blocks, "structuredContent": structured})).await;
    assert!(matches!(contents[0].kind, ContentKind::Data(_)));
    assert_eq!(found(&contents[0]), citation(url, None));
    assert_eq!(contents[1].as_text(), Some("Search prose"));
    assert_eq!(json_of(&contents[2]), structured);
}

#[tokio::test]
async fn test_web_search_ignores_invalid_utf16_citation_spans() {
    let text = "A\u{1f30e}BC";
    for (start, end, span) in [
        (json!(1), 3, Some((1, 2))),
        (json!(2), 3, None),
        (json!(true), 3, None),
        (json!(-1), 3, None),
        (json!(1), 6, None),
    ] {
        let block = block(text, json!([cited(SOURCE, start, end)]));
        let contents = search(&json!({"content": [block]})).await;
        assert_eq!(found(&contents[0]), citation(SOURCE, span));
        if let Some((start, end)) = span {
            let part = text.chars().skip(start).take(end - start);
            assert_eq!(part.collect::<String>(), "\u{1f30e}");
        }
    }
}

#[tokio::test]
async fn test_web_search_preserves_unrecognized_structured_entries() {
    let url = "https://example.test";
    let structured = json!({
        "annotations": [
            {"type": "url_citation", "url": url},
            {"type": "url_citation", "title": "missing URL"},
            {"type": "url_citation", "url": "  "},
            {"type": "other", "value": 7},
            "invalid",
        ],
        "query": "Mars",
    });
    let blocks = [text("Search prose")];
    let contents = search(&json!({"content": blocks, "structuredContent": structured})).await;
    assert_eq!(contents[0].as_text(), Some("Search prose"));
    assert_eq!(found(&contents[1]), citation(url, None));
    assert_eq!(json_of(&contents[1]), structured);
}

#[tokio::test]
async fn test_web_search_without_prose_keeps_structured_result() {
    let url = "https://example.test";
    let structured = json!({"annotations": [{"type": "url_citation", "url": url}]});
    for blocks in [json!([]), json!([text("")])] {
        let contents = search(&json!({"content": blocks, "structuredContent": structured})).await;
        assert_eq!(json_of(&contents[0]), structured);
        assert_eq!(found(&contents[0]), citation(url, None));
    }
}

/// Prose, and a citation in the structured content.
fn prose_and_citation() -> (Value, Value) {
    let source = json!({"type": "url_citation", "url": "https://example.test"});
    let structured = json!({"annotations": [source]});
    let result = json!({"content": [text("Search prose")], "structuredContent": structured});
    (result, structured)
}

#[tokio::test]
async fn test_other_mcp_content_modes_replace_citation_handling() {
    let (result, structured) = prose_and_citation();
    let remote = remote(result).await;
    for (mode, count) in [
        (ResultContent::ContentFirst, 1),
        (ResultContent::ContentOnly, 1),
        (ResultContent::Both, 2),
    ] {
        let toolbox = remote.builder();
        let toolbox = toolbox.server(move |server| server.result_content(mode));
        let contents = contents(&toolbox.build().unwrap()).await;
        assert_eq!(contents.len(), count);
        assert_eq!(contents[0].as_text(), Some("Search prose"));
        if let Some(second) = contents.get(1) {
            assert_eq!(json_of(second), structured);
        }
        assert!(contents.iter().all(|it| it.annotations.is_none()));
    }
}

#[tokio::test]
async fn test_custom_mcp_result_parser_overrides_toolbox_projection() {
    let remote = remote(prose_and_citation().0).await;
    let toolbox = remote
        .builder()
        .server(|server| server.parse_result(|_| Ok(vec![Content::text("Custom result")])));
    let contents = contents(&toolbox.build().unwrap()).await;
    assert_eq!(texts(&contents), ["Custom result"]);
}

#[tokio::test]
async fn test_non_web_search_result_keeps_default_mcp_selection() {
    let result = json!({"content": [text("Summary")], "structuredContent": {"value": 42}});
    let contents = search(&result).await;
    assert_eq!(contents.len(), 1);
    assert_eq!(json_of(&contents[0]), json!({"value": 42}));
}

/// The results of tools in these messages.
fn results(contents: Vec<&Content>) -> Vec<&FunctionResult> {
    let contents = contents.into_iter();
    contents
        .filter_map(|content| match &content.kind {
            ContentKind::FunctionResult(result) => Some(result),
            _ => None,
        })
        .collect()
}

#[tokio::test]
async fn test_web_search_provenance_survives_function_invocation() {
    let source = cited(SOURCE, 0, 4);
    let resource = json!({
        "uri": "about:web-search",
        "text": "Mars is red.",
        "_meta": {"annotations": [source]},
    });
    let structured = json!({"annotations": [source]});
    let result = json!({
        "content": [{"type": "resource", "resource": resource}],
        "structuredContent": structured,
        "_meta": {"source": "server"},
    });
    for is_stream in [false, true] {
        let remote = remote(result.clone()).await;
        let call = answer(vec![FunctionCall::new("call-search", DOCS, "{}").into()]);
        let model = FakeClient::new([call, say("done"), say("done")]);
        let agent = ChatAgent::builder(model.clone()).tool_source(remote.toolbox());
        let agent = agent.build().unwrap();
        let ask = async |text: &str, session: &Session| {
            let run = agent.run(text).session(session).value(HostedRequest::new());
            let response = if is_stream {
                in_time(run.stream().finish()).await
            } else {
                in_time(run).await
            };
            response.unwrap()
        };
        let session = Session::new();
        let response = ask("Search", &session).await;
        ask("Continue", &reloaded(&session)).await;

        let requests = model.requests();
        let of_response = results(all_contents(&response.messages));
        for found_in in [
            of_response.clone(),
            results(all_contents(requests[1].messages.visible())),
            results(all_contents(requests[2].messages.visible())),
        ] {
            let [one] = found_in[..] else {
                panic!("{found_in:?}");
            };
            assert_eq!(one.call_id, "call-search");
            let items = one.items.as_ref().unwrap();
            assert_eq!(texts(items)[0], "Mars is red.");
            assert_eq!(json_of(&items[1]), structured);
            assert_eq!(found(&items[0]), citation(SOURCE, Some((0, 4))));
            let meta = &items[0].additional_properties["_meta"];
            assert_eq!(meta, &json!({"source": "server"}));
        }
        // The program gets the whole result of the server.
        let whole = all_contents(&response.messages).into_iter();
        let mut whole = whole.filter_map(|it| {
            let properties = &it.additional_properties;
            properties.get(HOST_PAYLOAD)
        });
        let whole = whole.next().unwrap();
        assert_eq!(whole["content"], result["content"]);
        assert_eq!(whole["structuredContent"], structured);
        assert_eq!(whole["_meta"], result["_meta"]);
        assert_eq!(remote.http.calls("tools/call").len(), 1);
    }
}
