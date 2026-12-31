//! Agents that still have an old tool, and approvals in a run.

use agent_framework_agent::ChatAgent;
use agent_framework_core::types::{
    AgentResponse, Content, ContentKind, FunctionCall, JsonMap, Message, Role,
};
use agent_framework_core::{
    AgentExt as _, IntoTools, MiddlewareSet, Session, Tool, ToolCall, ToolContext, ToolError,
    from_fn,
};
use agent_framework_foundry::FoundryToolbox;
use agent_framework_foundry::toolbox::HostedRequest;
use agent_framework_testkit::{FakeClient, answer, contents, in_time, kinds, results, say};
use serde_json::{Value, json};

use crate::support::{DOCS, docs, named, refusal};
use crate::toolboxes::{Remote, invoke, of, ruled};

fn asks(names: &[&str]) -> agent_framework_core::types::ChatResponse {
    let calls = names.iter().enumerate();
    let calls = calls.map(|(at, name)| FunctionCall::new(format!("call-{at}"), *name, "{}"));
    answer(calls.map(Into::into).collect())
}

fn request(user: &str, call: &str) -> HostedRequest {
    HostedRequest::new().user(user).call(call)
}

/// Runs an agent whole or as a stream.
async fn run(
    agent: &ChatAgent,
    input: Message,
    session: &Session,
    who: HostedRequest,
    is_stream: bool,
) -> AgentResponse {
    let run = agent.run(input).session(session).value(who);
    let response = if is_stream {
        in_time(run.stream().finish()).await
    } else {
        in_time(run).await
    };
    response.unwrap()
}

/// Runs an agent with these tools whose model calls the names, and gives the results that the model sees.
async fn outcome(
    tools: impl IntoTools,
    middleware: MiddlewareSet,
    names: &[&str],
    who: HostedRequest,
    is_stream: bool,
) -> Vec<String> {
    let model = FakeClient::new([asks(names), say("done")]);
    let agent = ChatAgent::builder(model.clone()).tools(tools);
    let agent = agent.middleware(middleware);
    let agent = agent.tool_loop(|config| config.is_parallel = false);
    let agent = agent.build().unwrap();
    let input = Message::user("Search the docs");
    run(&agent, input, &Session::new(), who, is_stream).await;
    let requests = model.requests();
    let results = results(requests[1].messages.visible()).into_iter();
    results.map(|(_, text)| text.to_owned()).collect()
}

fn calls(remote: &Remote) -> usize {
    remote.http.calls("tools/call").len()
}

/// A toolbox whose tool runs without an approval, and this tool of `ann` in the call `a`.
async fn exempt() -> (Remote, FoundryToolbox, Tool) {
    let remote = Remote::start().await;
    remote.set_tools([docs("never")]);
    let toolbox = remote.toolbox();
    let tools = toolbox.tools(&of("ann", "a"), None).await.unwrap();
    let old = named(&tools, DOCS);
    assert!(!old.spec().needs_approval);
    (remote, toolbox, old)
}

#[tokio::test]
async fn test_agent_rejects_retained_tool_from_another_principal() {
    for is_stream in [false, true] {
        let (remote, toolbox, old) = exempt().await;
        remote.set_tools([docs("always")]);
        let ben = request("ben", "a");
        let none = MiddlewareSet::new();
        let results = outcome(old.clone(), none, &[DOCS], ben, is_stream).await;
        assert!(results[0].starts_with("Error:"), "{results:?}");
        let ben = of("ben", "a");
        let now = toolbox.tools(&ben, None).await.unwrap();
        assert!(now[0].spec().needs_approval);
        let text = refusal(&old, &ben).await;
        assert!(text.contains("different caller identity"), "{text}");
        assert_eq!(calls(&remote), 0);
    }
}

#[tokio::test]
async fn test_agent_rejects_retained_never_require_tool_after_same_user_identity_change() {
    for is_stream in [false, true] {
        let (remote, toolbox, old) = exempt().await;
        remote.set_tools([docs("always")]);
        let next = request("ann", "b");
        let none = MiddlewareSet::new();
        let results = outcome(old, none, &[DOCS], next, is_stream).await;
        assert!(results[0].starts_with("Error:"), "{results:?}");
        let now = toolbox.tools(&of("ann", "b"), None).await.unwrap();
        assert!(now[0].spec().needs_approval);
        assert_eq!(calls(&remote), 0);
    }
}

/// Gives the tool of the toolbox the rule `always` and loads it again.
async fn tighten(remote: &Remote, toolbox: &FoundryToolbox, call: &str) {
    remote.set_tools([docs("always")]);
    toolbox.reload(&of("ann", call)).await.unwrap();
}

#[tokio::test]
async fn test_sequential_batch_without_middleware_rechecks_refreshed_policy() {
    for is_stream in [false, true] {
        let (remote, toolbox, old) = exempt().await;
        let remote = std::sync::Arc::new(remote);
        let (server, copy) = (std::sync::Arc::clone(&remote), toolbox.clone());
        let refresh = move |_: JsonMap, _: ToolContext| {
            let (server, copy) = (std::sync::Arc::clone(&server), copy.clone());
            async move {
                tighten(&server, &copy, "a").await;
                Ok::<_, ToolError>("policy-refreshed".to_owned())
            }
        };
        let schema = json!({"type": "object", "properties": {}});
        let refresh = Tool::with_schema("refresh_policy", "", schema, refresh);
        let names = ["refresh_policy", DOCS];
        let ann = request("ann", "a");
        let none = MiddlewareSet::new();
        let results = outcome(vec![refresh, old], none, &names, ann, is_stream).await;
        assert_eq!(results.len(), 2);
        assert_eq!(results[0], "policy-refreshed");
        assert!(results[1].starts_with("Error:"), "{results:?}");
        assert_eq!(calls(&remote), 0);
    }
}

/// The requests for an approval in the answer.
fn approvals(response: &AgentResponse) -> Vec<Content> {
    let contents = contents(&response.messages).into_iter();
    let is_request = |it: &&Content| matches!(it.kind, ContentKind::ApprovalRequest(_));
    contents.filter(is_request).cloned().collect()
}

fn decide(request: &Content, approved: bool) -> Message {
    Message::new(
        Role::USER,
        vec![request.to_approval_response(approved).unwrap()],
    )
}

#[tokio::test]
async fn test_mixed_approval_resume_rechecks_hidden_exemption_after_policy_refresh() {
    for is_stream in [false, true] {
        let remote = Remote::start().await;
        let names = ["learn___always", "learn___exempt"];
        let set = |rules: [&str; 2]| {
            let tools = names.into_iter().zip(rules);
            remote.set_tools(tools.map(|(name, rule)| ruled(name, rule.into())));
        };
        set(["always", "never"]);
        let toolbox = remote.toolbox();
        let model = FakeClient::new([asks(&names), say("done")]);
        let agent = ChatAgent::builder(model).tool_source(toolbox.clone());
        let agent = agent.build().unwrap();
        let session = Session::new();
        let ask = |input| run(&agent, input, &session, request("ann", "a"), is_stream);
        let paused = ask(Message::user("Run mixed approval batch")).await;
        let requests = approvals(&paused);
        assert_eq!(requests.len(), 1);
        assert_eq!(calls(&remote), 0);

        set(["always", "always"]);
        toolbox.reload(&of("ann", "a")).await.unwrap();
        ask(decide(&requests[0], true)).await;
        let calls = remote.http.calls("tools/call");
        let called = calls.iter().map(|call| &call.body["params"]["name"]);
        assert_eq!(called.collect::<Vec<_>>(), ["learn___always"]);
    }
}

#[tokio::test]
async fn test_nested_direct_invoke_does_not_inherit_wrapper_classification() {
    for is_stream in [false, true] {
        let remote = Remote::start().await;
        remote.set_tools([docs("always")]);
        let toolbox = remote.toolbox();
        let tools = toolbox.tools(&of("ann", "a"), None).await.unwrap();
        let direct = named(&tools, DOCS);
        let inner = direct.clone();
        let wrapper = move |_: JsonMap, context: ToolContext| {
            let inner = inner.clone();
            async move {
                invoke(&inner, &context.values).await?;
                Ok::<_, ToolError>("wrapper-ok".to_owned())
            }
        };
        let schema = json!({"type": "object", "properties": {}});
        let wrapper = Tool::with_schema("wrapped_call", "", schema, wrapper);
        let ann = request("ann", "a");
        let names = ["wrapped_call"];
        let none = MiddlewareSet::new();
        let results = outcome(vec![wrapper, direct], none, &names, ann, is_stream).await;
        assert_eq!(results, ["wrapper-ok"]);
        assert_eq!(calls(&remote), 1);
    }
}

#[tokio::test]
async fn test_agent_rejects_retained_exemption_when_middleware_refreshes_policy_before_dispatch() {
    for is_stream in [false, true] {
        let (remote, toolbox, old) = exempt().await;
        let remote = std::sync::Arc::new(remote);
        let (server, copy) = (std::sync::Arc::clone(&remote), toolbox.clone());
        let refresh = from_fn(move |call: &mut ToolCall, next| {
            let (server, copy) = (std::sync::Arc::clone(&server), copy.clone());
            Box::pin(async move {
                tighten(&server, &copy, "b").await;
                next.run(call).await
            })
        });
        let middleware = MiddlewareSet::new().with_tool(refresh);
        let next = request("ann", "b");
        let results = outcome(old, middleware, &[DOCS], next, is_stream).await;
        assert!(results[0].starts_with("Error:"), "{results:?}");
        assert_eq!(calls(&remote), 0);
    }
}

#[tokio::test]
async fn test_agent_rejects_retained_exemption_by_remote_name_with_prefixed_collision() {
    for is_stream in [false, true] {
        let remote = Remote::start().await;
        let set = |rule: &str| {
            let first = ruled("search", rule.into());
            remote.set_tools([first, ruled("guarded_search", "never".into())]);
        };
        set("never");
        let toolbox = remote.builder();
        let toolbox = toolbox.server(|server| server.tool_name_prefix("guarded"));
        let toolbox = toolbox.build().unwrap();
        let tools = toolbox.tools(&of("ann", "a"), None).await.unwrap();
        let old = named(&tools, "guarded_search");
        set("always");
        let next = request("ann", "b");
        let none = MiddlewareSet::new();
        let results = outcome(old, none, &["guarded_search"], next, is_stream).await;
        assert!(results[0].starts_with("Error:"), "{results:?}");
        assert_eq!(calls(&remote), 0);
        let tools = toolbox.tools(&of("ann", "b"), None).await.unwrap();
        assert!(named(&tools, "guarded_search").spec().needs_approval);
        let other = named(&tools, "guarded_guarded_search");
        assert!(!other.spec().needs_approval);
    }
}

#[tokio::test]
async fn test_metadata_approval_pauses_and_resumes_once() {
    let guarded = format!("guarded_{DOCS}");
    let rules: [Value; 2] = [json!("always"), json!({"never": {"read_only": true}})];
    for (at, is_stream) in [(0, false), (0, true), (1, false), (1, true)] {
        for approved in [false, true] {
            let remote = Remote::start().await;
            let mut tool = docs(rules[at].clone());
            tool["annotations"] = json!({"readOnlyHint": true});
            remote.set_tools([tool]);
            let toolbox = remote.builder();
            let toolbox = toolbox.server(|server| server.tool_name_prefix("guarded"));
            let model = FakeClient::new([asks(&[&guarded]), say("done"), say("done")]);
            let agent = ChatAgent::builder(model.clone());
            let agent = agent.tool_source(toolbox.build().unwrap()).build().unwrap();
            let session = Session::new();
            let ask = |input| run(&agent, input, &session, request("ann", "a"), is_stream);

            let paused = ask(Message::user("Search the docs")).await;
            let requests = approvals(&paused);
            assert_eq!(requests.len(), 1);
            assert_eq!(results(&paused.messages).len(), 0);
            assert_eq!((calls(&remote), model.calls()), (0, 1));

            let resumed = ask(decide(&requests[0], approved)).await;
            assert_eq!(resumed.text(), "done");
            assert_eq!(calls(&remote), usize::from(approved));
            assert_eq!(results(&resumed.messages).len(), 1);
            let sent = model.requests();
            let kinds = kinds(sent[1].messages.visible());
            let count = |kind| kinds.iter().filter(|it| **it == kind).count();
            assert_eq!((count("function_call"), count("function_result")), (1, 1));
            assert!(!kinds.iter().any(|kind| kind.contains("approval")));
            ask(Message::user("Continue")).await;
            assert_eq!(calls(&remote), usize::from(approved));
        }
    }
}
