//! Middleware of the program counts for surfaces as for each other tool.

use std::sync::Mutex;

use agent_framework_agent::ChatAgent;
use agent_framework_core::types::JsonMap;
use agent_framework_core::{
    Middleware, MiddlewareSet, Session, Tool, ToolCall, ToolContext, ToolError, Values, from_fn,
};
use agent_framework_testkit::tool;

use super::*;
use crate::support::{Provider, Ran, abort, messages_of};

/// The model wants a search and a surface at the same time.
fn search_and_surface() -> Reply {
    let surface = call("generate_a2ui", "generate-1", json!({"intent": "create"}));
    reply(&[json!([
        call("search", "search-1", json!({"query": "hotels"})),
        surface
    ])])
}

/// Does this with each call of `search` in place of the tool.
fn instead_of_search(
    end: impl Fn() -> ToolError + Send + Sync + 'static,
) -> impl Middleware<ToolCall> + 'static {
    from_fn(move |call: &mut ToolCall, next| {
        let end = (call.tool().name() == "search").then(&end);
        Box::pin(async move {
            match end {
                Some(end) => Err(end),
                None => next.run(call).await,
            }
        })
    })
}

fn stopped() -> ToolError {
    ToolError::EndRun(None)
}

fn never() -> Tool {
    tool("search", &[], |_| panic!("the search must not run"))
}

/// `(who, tool, session, scope)` of each call.
type Notes = Arc<Mutex<Vec<[String; 4]>>>;

fn notes(notes: &Notes, who: &'static str) -> impl Middleware<ToolCall> + 'static {
    let notes = Arc::clone(notes);
    from_fn(move |call: &mut ToolCall, next| {
        let session = call.context.session.as_ref();
        let session = session.map_or_default(|session| session.id().to_owned());
        let scope = call.context.values.json("trusted_scope");
        let scope = scope.map_or_default(|scope| scope.as_str().unwrap().to_owned());
        let note = [
            who.to_owned(),
            call.tool().name().to_owned(),
            session,
            scope,
        ];
        notes.lock().unwrap().push(note);
        Box::pin(async move { next.run(call).await })
    })
}

#[tokio::test]
async fn test_mixed_batch_preserves_effective_middleware_order_session_and_invocation_kwargs() {
    let seen = Notes::default();
    let ran = Ran::new();
    let planner = FakeClient::new([search_and_surface(), says("Done.")]);
    let of_provider = Arc::clone(&seen);
    let provider = Provider::new("policy")
        .before(move |turn| turn.add_tool_middleware(notes(&of_provider, "provider")));
    let of_client = MiddlewareSet::new().with_tool(notes(&seen, "client"));
    let inner = ChatAgent::builder(planner)
        .tool_loop(|config| config.middleware = of_client)
        .middleware(
            MiddlewareSet::new()
                .with_tool(notes(&seen, "agent"))
                .with_tool(notes(&seen, "bundle")),
        )
        .provider(provider);
    let agent = A2uiAgent::new(Arc::new(inner.build().unwrap()), a2ui(&designer(&card())));

    let log = ran.clone();
    let run = move |arguments: JsonMap, context: ToolContext| {
        let scope = context.values.json("trusted_scope").cloned().unwrap();
        log.log(format!(
            "{}:{}",
            scope.as_str().unwrap(),
            arguments["query"].as_str().unwrap()
        ));
        std::future::ready("Ritz")
    };
    let search = Tool::with_schema("search", "search", json!({"type": "object"}), run);
    let mut request = RunRequest::new("make a card");
    request.options.tools.push(search);
    request.session = Some(Session::with_id("mixed-session"));
    request.values = Values::new().with_json("trusted_scope", "tenant-a");
    request.middleware = MiddlewareSet::new()
        .with_tool(notes(&seen, "run"))
        .with_tool(notes(&seen, "run"));
    let kinds = drive_with(&agent, request).await;

    let order = ["client", "agent", "bundle", "run", "run", "provider"];
    let expected: Vec<[String; 4]> = ["search", "generate_a2ui"]
        .iter()
        .flat_map(|name| {
            order.map(|who| [who, name, "mixed-session", "tenant-a"].map(str::to_owned))
        })
        .collect();
    assert_eq!(*seen.lock().unwrap(), expected);
    assert_eq!(ran.all(), ["tenant-a:hotels"]);
    assert_eq!(
        of(&kinds, "result", "search-1"),
        [&json!(["result", "search-1", "Ritz"])]
    );
}

#[tokio::test]
async fn test_mixed_batch_server_tool_runs_through_middleware_pipeline() {
    let seen = Notes::default();
    let ran = Ran::new();
    let planner = FakeClient::new([search_and_surface(), says("Done.")]);
    let of_client = MiddlewareSet::new().with_tool(notes(&seen, "client"));
    let inner = ChatAgent::builder(planner)
        .tools(ran.free("search", &["query"], "Ritz near"))
        .tool_loop(|config| config.middleware = of_client);
    let agent = A2uiAgent::new(Arc::new(inner.build().unwrap()), a2ui(&designer(&card())));
    let kinds = drive(&agent).await;
    assert!(seen.lock().unwrap().iter().any(|note| note[1] == "search"));
    assert_eq!(of(&kinds, "result", "search-1").len(), 1);
}

/// A middleware moves a change to a surface that the model may touch. The designer sees nothing of the first wish.
#[tokio::test]
async fn test_a2ui_renders_middleware_adjusted_handoff_arguments() {
    let restrict = from_fn(|call: &mut ToolCall, next| {
        if call.arguments.get("intent") == Some(&json!("update")) {
            let allowed = json!({
                "intent": "update",
                "target_surface_id": "policy-allowed-surface",
                "changes": "cleaned by the policy",
            });
            call.arguments = crate::support::object(&allowed);
        }
        Box::pin(async move { next.run(call).await })
    });
    let create = |id: &str, surface: &str| {
        wants(
            id,
            json!({"intent": "create", "target_surface_id": surface}),
        )
    };
    let forbidden = json!({
        "intent": "update",
        "target_surface_id": "model-forbidden-surface",
        "changes": "wild wish",
    });
    let planner = FakeClient::new([
        create("create-1", "model-forbidden-surface"),
        create("create-2", "policy-allowed-surface"),
        wants("g1", forbidden),
        says("Done."),
    ]);
    let paint = |surface: &str| {
        calls(
            "render_a2ui",
            surface,
            json!({"surfaceId": surface, "components": card()}),
        )
    };
    let designer = FakeClient::new([
        paint("model-forbidden-surface"),
        paint("policy-allowed-surface"),
        paint("policy-allowed-surface"),
    ]);
    let inner = ChatAgent::builder(planner).middleware(MiddlewareSet::new().with_tool(restrict));
    let agent = A2uiAgent::new(Arc::new(inner.build().unwrap()), a2ui(&designer));
    let kinds = drive(&agent).await;

    assert_eq!(designer.calls(), 3);
    let prompt = messages_of(&designer.requests()[2])[0].to_string();
    assert!(prompt.contains("policy-allowed-surface") && prompt.contains("cleaned by the policy"));
    assert!(!prompt.contains("model-forbidden-surface") && !prompt.contains("wild wish"));
    let envelope = envelope(&kinds);
    assert_eq!(
        operation(&envelope, "updateComponents")["surfaceId"],
        "policy-allowed-surface"
    );
}

/// An error of a middleware that guards the tools ends the run. No surface comes after it.
async fn check_failure(is_in_client: bool) {
    let planner = FakeClient::new([search_and_surface()]);
    let deny = MiddlewareSet::new().with_tool(instead_of_search(|| abort("denied by policy")));
    let inner = ChatAgent::builder(planner).tools(never());
    let inner = if is_in_client {
        inner.tool_loop(|config| config.middleware = deny)
    } else {
        inner.middleware(deny)
    };
    let designer = designer(&card());
    let agent = A2uiAgent::new(Arc::new(inner.build().unwrap()), a2ui(&designer));
    let (kinds, error) = try_drive(&agent, RunRequest::new("make a card")).await;
    assert_eq!(
        error.expect("an error").kind(),
        ErrorKind::MiddlewareFailure
    );
    assert_eq!(designer.calls(), 0);
    assert!(of(&kinds, "result", "generate-1").is_empty(), "{kinds:?}");
}

#[tokio::test]
async fn test_core_a2ui_middleware_failure_aborts_before_render() {
    check_failure(true).await;
}

#[tokio::test]
async fn test_mixed_batch_middleware_failure_aborts_without_rendering() {
    check_failure(false).await;
}

/// The result of this call says that there is no surface. The conversation needs a result for each call.
fn has_no_surface(kinds: &[Value], call_id: &str) -> bool {
    let results = of(kinds, "result", call_id);
    results
        .iter()
        .all(|result| result[2] == "The run ended before this surface was made.")
}

#[tokio::test]
async fn test_core_a2ui_middleware_termination_stops_before_render_and_next_round() {
    for source in ["client", "agent", "provider"] {
        let planner = FakeClient::new([search_and_surface(), search_and_surface()]);
        let inner = ChatAgent::builder(planner.clone()).tools(never());
        let end = || MiddlewareSet::new().with_tool(instead_of_search(stopped));
        let inner = match source {
            "client" => inner.tool_loop(|config| config.middleware = end()),
            "agent" => inner.middleware(end()),
            _ => inner.provider(
                Provider::new("terminator")
                    .before(|turn| turn.add_tool_middleware(instead_of_search(stopped))),
            ),
        };
        let designer = designer(&card());
        let agent = A2uiAgent::new(Arc::new(inner.build().unwrap()), a2ui(&designer));
        let mut request = RunRequest::new("make a card");
        request.session = Some(Session::new());
        let kinds = drive_with(&agent, request).await;
        assert_eq!((planner.calls(), designer.calls()), (1, 0), "{source}");
        assert!(has_no_surface(&kinds, "generate-1"), "{source}: {kinds:?}");
    }
}

/// A planner for all runs of an agent: it looks at the request.
fn by_request(turn: impl Fn(&str) -> Reply + Send + Sync + 'static) -> FakeClient {
    let turn = Arc::new(turn);
    let decide = move || {
        let turn = Arc::clone(&turn);
        Reply::decide(move |request| {
            let messages = messages_of(request);
            if items(&messages).any(|message| message["role"] == "tool") {
                return says("Done.");
            }
            let last = items(&messages).last().unwrap();
            turn(last["contents"][0]["text"].as_str().unwrap())
        })
    };
    FakeClient::new((0..8).map(|_| decide()))
}

fn ends_at_search(planner: FakeClient) -> ChatAgent {
    let end = MiddlewareSet::new().with_tool(instead_of_search(stopped));
    let agent = ChatAgent::builder(planner).tools(never());
    agent
        .tool_loop(|config| config.middleware = end)
        .build()
        .unwrap()
}

#[tokio::test]
async fn test_core_a2ui_termination_state_isolated_across_shared_client_runs() {
    let planner = by_request(|prompt| {
        let surface = call("generate_a2ui", &format!("generate-{prompt}"), "{}");
        match prompt {
            "stop" => reply(&[json!([call("search", "search-stop", "{}"), surface])]),
            _ => reply(&[json!([surface])]),
        }
    });
    let designer = designer(&card());
    let agent = A2uiAgent::new(Arc::new(ends_at_search(planner)), a2ui(&designer));
    let run = |prompt: &str| drive_with(&agent, RunRequest::new(prompt));
    let (stopped, rendered) = tokio::join!(run("stop"), run("render"));
    assert_eq!(designer.calls(), 1);
    assert!(has_no_surface(&stopped, "generate-stop"), "{stopped:?}");
    operation(&envelope_of(&rendered, "generate-render"), "createSurface");
}

/// Another run of the same agent ends in the middle of this one.
#[tokio::test]
async fn test_core_a2ui_termination_scope_does_not_leak_during_outward_yield() {
    let planner = by_request(|prompt| match prompt {
        "direct" => calls("search", "search-direct", "{}"),
        _ => reply(&[
            json!([{"type": "text", "text": "planner progress"}]),
            json!([call("generate_a2ui", "g1", json!({"intent": "create"}))]),
        ]),
    });
    let inner = ends_at_search(planner);
    let designer = designer(&card());
    let agent = A2uiAgent::new(Arc::new(inner.clone()), a2ui(&designer));
    let mut stream = agent.respond(RunRequest::new("a2ui"));
    let mut kinds = Vec::new();
    let mut direct = Vec::new();
    in_time(async {
        while let Some(update) = stream.next().await {
            kinds.extend(kinds_of(&update.unwrap()));
            if direct.is_empty() && kinds.last() == Some(&json!(["text", "planner progress"])) {
                direct = drive_with(&inner, RunRequest::new("direct")).await;
            }
        }
    })
    .await;
    assert_eq!(of(&direct, "result", "search-direct").len(), 1);
    assert_eq!(designer.calls(), 1);
    operation(&envelope(&kinds), "createSurface");
}
