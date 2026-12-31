//! The second model designs a surface, and the person sees it while it arrives.

use agent_framework_core::AgentExt;
use agent_framework_core::types::{Content, JsonMap, MergeMode};
use agent_framework_testkit::{answer, update};

use super::*;

#[tokio::test]
async fn test_streaming_progressive_paint_balancing_and_envelope() {
    let kinds = drive(&agent(&planner(), &designer(&card()))).await;
    assert_eq!(of(&kinds, "call", "render_a2ui").len(), 3);
    let rendered = of(&kinds, "result", "r1");
    assert_eq!(rendered.len(), 1);
    assert_eq!(rendered[0][2], r#"{"status": "rendered"}"#);
    let envelope = envelope(&kinds);
    assert_eq!(operation(&envelope, "createSurface")["surfaceId"], "s1");
    assert_eq!(
        operation(&envelope, "updateComponents")["components"],
        card()
    );
    assert_eq!(kinds.last(), Some(&json!(["text", "Done."])));
}

#[tokio::test]
async fn test_streaming_recovery_exhaustion() {
    let designer = designer(&json!([{"id": "x", "component": "Card"}]));
    let envelope = envelope(&drive(&agent(&planner(), &designer)).await);
    assert_eq!(mistakes(&envelope), ["no_root"; 3]);
    assert_eq!(designer.calls(), 3);
}

#[tokio::test]
async fn test_streaming_retry_then_success() {
    let wrong = json!([{"id": "x", "component": "Card"}]);
    let designer = FakeClient::new([painted(&wrong), painted(&card())]);
    let envelope = envelope(&drive(&agent(&planner(), &designer)).await);
    operation(&envelope, "createSurface");
    // The second try knows the mistake of the first one.
    let requests = designer.requests();
    let prompts: Vec<_> = requests
        .iter()
        .map(|request| request.messages.visible().next().unwrap().text())
        .collect();
    assert!(!prompts[0].contains("no_root") && prompts[1].contains("- [no_root] components"));
}

/// The components of the client say that a card needs a text.
#[tokio::test]
async fn test_forwarded_schema_drives_validation_catalog() {
    let schema = json!({"components": {"Card": {"required": ["text"]}}});
    let settings = a2ui(&designer(&card())).context(components_of_client(schema.to_string()));
    let agent = A2uiAgent::new(Arc::new(chat_agent(&planner(), NO_TOOLS)), settings);
    let envelope = envelope(&drive(&agent).await);
    assert!(mistakes(&envelope).contains(&"missing_required_prop"));
}

/// A client sends its components as a list, and the check looks for them by name.
#[tokio::test]
async fn test_forwarded_list_catalog_normalized_not_crash() {
    let schema = json!({"catalogId": "cat", "components": [{"name": "Card"}]});
    let settings = a2ui(&designer(&card())).context(components_of_client(schema.to_string()));
    let agent = A2uiAgent::new(Arc::new(chat_agent(&planner(), NO_TOOLS)), settings);
    operation(&envelope(&drive(&agent).await), "createSurface");
    let catalog = objects(&json!([schema])).remove(0);
    let button = json!([{"id": "root", "component": "Button"}]);
    let button: Vec<Value> = items(&button).cloned().collect();
    let problems = check_a2ui_components(&button, &JsonMap::default(), Some(&catalog));
    assert_eq!(problems[0].code, "unknown_component");
}

#[tokio::test]
async fn test_forwarded_catalog_id_binds_surface_when_unconfigured() {
    let id = "https://x/custom_catalog.json";
    let schema = json!({"catalogId": id, "components": [{"name": "Card"}]});
    let settings = a2ui(&designer(&card())).context(components_of_client(schema.to_string()));
    let agent = A2uiAgent::new(Arc::new(chat_agent(&planner(), NO_TOOLS)), settings);
    let envelope = envelope(&drive(&agent).await);
    assert_eq!(operation(&envelope, "createSurface")["catalogId"], id);
}

#[tokio::test]
async fn test_recoverable_subagent_error_retries() {
    let broken = || {
        let error = failure(ErrorKind::ChatClient, "transient sk-private");
        Reply::Broken(Vec::new(), error)
    };
    let designer = FakeClient::new([broken(), broken(), broken()]);
    let envelope = envelope(&drive(&agent(&planner(), &designer)).await);
    assert_eq!(mistakes(&envelope), ["subagent_error"; 3]);
    // The model and the client read this result, so the words of the provider stay out of it.
    assert!(!envelope.to_string().contains("sk-private"));
}

/// Another try cannot correct a mistake of the program.
#[tokio::test]
async fn test_programmer_error_is_rethrown() {
    let error = failure(ErrorKind::InvalidType, "bug");
    let designer = FakeClient::new([Reply::Broken(Vec::new(), error)]);
    let agent = agent(&planner(), &designer);
    let (_, error) = try_drive(&agent, RunRequest::new("make a card")).await;
    assert_eq!(error.expect("an error").kind(), ErrorKind::InvalidType);
    assert_eq!(designer.calls(), 1);
}

#[tokio::test]
async fn test_mid_stream_death_balances_render_call() {
    let start = Content::function_call("rX", "render_a2ui", r#"{"surfaceId":"s","comp"#);
    let error = failure(ErrorKind::ChatClient, "died mid-stream");
    let dies = Reply::Broken(vec![update(vec![start])], error);
    let designer = FakeClient::new([dies, painted(&card())]);
    let kinds = drive(&agent(&planner(), &designer)).await;
    assert_eq!(of(&kinds, "result", "rX").len(), 1);
    operation(&envelope(&kinds), "createSurface");
}

/// The caller wants the whole answer, so the second model gives its answer whole too.
#[tokio::test]
async fn test_non_streaming_tool_body_runs_recovery() {
    let arguments = json!({"surfaceId": "s", "components": card()}).to_string();
    let render =
        |arguments: String| answer(vec![Content::function_call("r", "render_a2ui", arguments)]);
    let designer = FakeClient::new([render("{}".to_owned()), render(arguments)]);
    let agent = agent(&planner(), &designer);
    let answer = in_time(agent.run("make a card")).await.unwrap();
    assert_eq!(answer.text(), "Done.");
    let contents = crate::support::contents_in(&as_json(&answer.messages));
    let result = items(&contents)
        .find(|it| it["type"] == "function_result")
        .unwrap();
    let envelope: Value = serde_json::from_str(result["result"].as_str().unwrap()).unwrap();
    operation(&envelope, "createSurface");
    assert_eq!(designer.calls(), 2);
    let deliveries = designer.requests().into_iter().map(|it| it.delivery);
    assert!(deliveries.eq([agent_framework_core::Delivery::Whole; 2]));
}

/// A model that asks for a change of a surface that nobody made. The answer needs both arguments.
fn ghost(updates: &[&str], is_repeated: bool) -> Reply {
    let part = |id: &str, name: &str, text: &str| {
        update(vec![Content::function_call(id, name, text.to_owned())])
    };
    let whole = r#"{"intent":"update","target_surface_id":"ghost-surface"}"#;
    let mut parts = vec![part("g1", "generate_a2ui", "")];
    parts.extend(updates.iter().map(|text| part("", "", text)));
    if is_repeated {
        let last = Content::function_call("g1", "generate_a2ui", whole);
        parts.push(update(vec![last.with_merge_mode(MergeMode::Replace)]));
    }
    Reply::Both(
        parts,
        answer(vec![Content::function_call("g1", "generate_a2ui", whole)]),
    )
}

const PIECES: [&str; 3] = [
    r#"{"intent":"upda"#,
    r#"te","target_surface_id":"#,
    r#""ghost-surface"}"#,
];

async fn check_ghost(planner: FakeClient) {
    let kinds = drive(&agent(&planner, &designer(&card()))).await;
    let envelope = envelope(&kinds);
    assert!(
        envelope["error"]
            .as_str()
            .unwrap()
            .contains("ghost-surface")
    );
    assert!(envelope.get("a2ui_operations").is_none());
}

/// A client can send the parts of the arguments and then all of them again. It marks the last ones, as the clients of this
/// framework do.
#[tokio::test]
async fn test_streaming_coalesces_fragmented_generate_call() {
    check_ghost(FakeClient::new([ghost(&PIECES, true), says("Done.")])).await;
}

#[tokio::test]
async fn test_streaming_generate_reassembles_deltas_only_provider() {
    check_ghost(FakeClient::new([ghost(&PIECES, false), says("Done.")])).await;
}

fn painted_in_pieces(is_repeated: bool) -> FakeClient {
    let whole = json!({"surfaceId": "s1", "components": card()}).to_string();
    let part = |id: &str, name: &str, text: &str| {
        update(vec![Content::function_call(id, name, text.to_owned())])
    };
    let mut parts = vec![
        part("r1", "render_a2ui", ""),
        part("", "", &whole[..15]),
        part("", "", &whole[15..]),
    ];
    if is_repeated {
        parts.push(part("r1", "render_a2ui", &whole));
    }
    let answer = answer(vec![Content::function_call("r1", "render_a2ui", whole)]);
    FakeClient::new([Reply::Both(parts, answer)])
}

#[tokio::test]
async fn test_streaming_render_selects_coalesced_args_not_doubled() {
    let kinds = drive(&agent(&planner(), &painted_in_pieces(true))).await;
    assert_eq!(
        operation(&envelope(&kinds), "updateComponents")["components"],
        card()
    );
}

#[tokio::test]
async fn test_streaming_render_reassembles_deltas_only_provider() {
    let kinds = drive(&agent(&planner(), &painted_in_pieces(false))).await;
    assert_eq!(
        operation(&envelope(&kinds), "updateComponents")["components"],
        card()
    );
}

/// The person goes away while the surface arrives. The second model stops, and nothing waits for a reader.
#[tokio::test]
async fn test_streaming_aclose_mid_render_does_not_raise_generator_exit() {
    let start = Content::function_call("r1", "render_a2ui", r#"{"surfaceId":"s1","#);
    let designer = FakeClient::new([Reply::Silent(vec![update(vec![start])])]);
    let mut stream = agent(&planner(), &designer).respond(RunRequest::new("x"));
    in_time(async {
        while let Some(update) = stream.next().await {
            let kinds = kinds_of(&update.unwrap());
            if !of(&kinds, "call", "render_a2ui").is_empty() {
                break;
            }
        }
        assert_eq!(designer.open_requests(), 1);
        drop(stream);
        while designer.open_requests() > 0 {
            tokio::task::yield_now().await;
        }
    })
    .await;
}

/// Two calls whose parts come in turns. A client of this framework gives each part the id of its call.
#[tokio::test]
async fn test_streaming_attributes_interleaved_fragments_by_index() {
    let part = |id: &str, name: &str, text: &str| {
        update(vec![Content::function_call(id, name, text.to_owned())])
    };
    let whole = |id: &str| json!({"intent": "update", "target_surface_id": id}).to_string();
    let (a, b) = (whole("A"), whole("B"));
    let call = |id: &str, text: &str| Content::function_call(id, "generate_a2ui", text.to_owned());
    let parts = vec![
        part("g1", "generate_a2ui", ""),
        part("g2", "generate_a2ui", ""),
        part("g1", "", &a[..12]),
        part("g2", "", &b[..12]),
        part("g1", "", &a[12..]),
        part("g2", "", &b[12..]),
    ];
    let both = Reply::Both(parts, answer(vec![call("g1", &a), call("g2", &b)]));
    let planner = FakeClient::new([both, says("Done.")]);
    let kinds = drive(&agent(&planner, &designer(&card()))).await;
    for (call_id, id) in [("g1", "'A'"), ("g2", "'B'")] {
        let envelope = envelope_of(&kinds, call_id);
        assert!(
            envelope["error"].as_str().unwrap().contains(id),
            "{envelope}"
        );
    }
}
