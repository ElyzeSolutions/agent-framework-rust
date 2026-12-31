//! Rules of the program that can change while a run is open, and work with a connection of its own.

use std::sync::Arc;

use agent_framework_core::types::{Content, Error, ErrorKind, JsonMap, Result};
use agent_framework_core::{BoxFuture, Tool, ToolContext, ToolError, Values};
use agent_framework_mcp::{
    ApprovalRule, CallHeaders, Credentials, McpError, McpServer, McpServerBuilder,
};
use serde_json::{Value, json};

use crate::support::fake::{FakeServer, tool};
use crate::support::{names, run_with};
use crate::{run_of, settle, sign_in};

/// A tool with the rule of the server for approvals.
fn ruled(name: &str, rule: &str) -> Value {
    let mut tool = tool(name);
    tool["_meta"] = json!({"rule": rule});
    tool
}

/// `always`, `never`, or an error.
fn rule() -> ApprovalRule {
    ApprovalRule::try_decide(|tool| {
        let rule = tool.meta().and_then(|meta| meta.get("rule"));
        match rule.and_then(Value::as_str) {
            Some("always") => Ok(true),
            Some("never") => Ok(false),
            _ => Err(Error::new(ErrorKind::ToolExecution, "a wrong rule")),
        }
    })
}

fn ruled_server(fake: &FakeServer) -> McpServerBuilder {
    fake.builder().credentials(sign_in()).approval(rule())
}

async fn call(tool: &Tool, values: Values) -> Result<Vec<Content>, String> {
    let context = ToolContext {
        values,
        ..ToolContext::default()
    };
    let result = run_with(tool, json!({}), context).await;
    result.map_err(|error| match error {
        ToolError::Failed(error) => error.message().to_owned(),
        other => format!("{other:?}"),
    })
}

#[tokio::test]
async fn a_rule_with_a_mistake_stops_the_list() {
    let fake = FakeServer::new().with_tools([ruled("a", "never"), ruled("b", "odd")]);
    let server = ruled_server(&fake).build().unwrap();
    let ann = run_of("ann-1");
    let error = server.tools(&ann, None).await.unwrap_err();
    assert_eq!(error.message(), "a wrong rule");
    fake.set_tools([ruled("a", "never"), ruled("b", "always")]);
    let tools = server.tools(&ann, None).await.unwrap();
    let needs: Vec<_> = tools.iter().map(|it| it.spec().needs_approval).collect();
    assert_eq!((names(&tools), needs), (vec!["a", "b"], vec![false, true]));
}

#[tokio::test]
async fn a_tool_without_a_yes_is_checked_again_before_each_call() {
    let fake = FakeServer::new().with_tools([ruled("a", "never")]);
    let server = ruled_server(&fake).build().unwrap();
    let ann = || run_of("ann-1");
    let old = server.tools(&ann(), None).await.unwrap().remove(0);
    call(&old, ann()).await.unwrap();
    assert_eq!(fake.count("tools/list"), 1, "no list for a call");

    fake.set_tools([ruled("a", "always")]);
    server.reload(&ann()).await.unwrap();
    let error = call(&old, ann()).await.unwrap_err();
    assert!(error.contains("approval policy"), "{error}");
    // A person says yes to the new one, so it runs.
    let new = server.tools(&ann(), None).await.unwrap().remove(0);
    assert!(new.spec().needs_approval);
    call(&new, ann()).await.unwrap();

    fake.set_tools([ruled("b", "never")]);
    server.reload(&ann()).await.unwrap();
    let error = call(&old, ann()).await.unwrap_err();
    assert!(error.contains("does not list the tool 'a'"), "{error}");
    assert_eq!(fake.count("tools/call"), 2);
}

#[tokio::test]
async fn after_a_load_that_failed_or_was_dropped_the_old_rule_does_not_count() {
    let fake = FakeServer::new().with_tools([ruled("a", "never")]);
    let server = ruled_server(&fake).build().unwrap();
    let ann = || run_of("ann-1");
    let old = server.tools(&ann(), None).await.unwrap().remove(0);
    let broken = || Err(McpError::Other("broken".into()));

    fake.next("tools/list", broken());
    server.reload(&ann()).await.unwrap_err();
    // The call asks for the list one more time.
    fake.next("tools/list", broken());
    let error = call(&old, ann()).await.unwrap_err();
    assert!(error.contains("broken"), "{error}");
    assert_eq!(fake.count("tools/call"), 0);
    call(&old, ann()).await.unwrap();

    fake.set_tools([ruled("a", "always")]);
    let ann_now = ann();
    let mut load = Box::pin(server.reload(&ann_now));
    assert!(futures_util::poll!(&mut load).is_pending());
    drop(load);
    let error = call(&old, ann()).await.unwrap_err();
    assert!(error.contains("approval policy"), "{error}");
    assert_eq!(fake.count("tools/call"), 1);
}

#[tokio::test]
async fn the_rule_of_the_person_who_calls_counts() {
    let fake = FakeServer::new().with_tools([ruled("a", "never")]);
    let server = ruled_server(&fake).build().unwrap();
    let of_ann = server.tools(&run_of("ann-1"), None).await.unwrap();
    fake.set_tools([ruled("a", "always")]);
    let error = call(&of_ann[0], run_of("ben-1")).await.unwrap_err();
    assert!(error.contains("approval policy"), "{error}");
    call(&of_ann[0], run_of("ann-1")).await.unwrap();
    assert_eq!(fake.count("tools/call"), 1);
}

#[tokio::test]
async fn a_server_can_keep_each_tool_for_its_person() {
    let fake = FakeServer::new().with_tools([tool("a")]);
    let builder = fake.builder().credentials(sign_in());
    let server = builder.bind_tools_to_person(true).build().unwrap();
    let of_ann = server.tools(&run_of("ann-1"), None).await.unwrap();
    call(&of_ann[0], run_of("ann-2")).await.unwrap();
    let error = call(&of_ann[0], run_of("ben-1")).await.unwrap_err();
    assert!(error.contains("different caller identity"), "{error}");
    assert_eq!(fake.count("tools/call"), 1);
}

#[derive(Clone)]
struct Part(&'static str);

/// One person whose requests each have an id.
struct Parts;

impl Credentials for Parts {
    fn headers<'a>(&'a self, values: &'a Values) -> BoxFuture<'a, Result<CallHeaders>> {
        let Part(part) = values.get::<Part>().unwrap();
        let headers = [(http::header::ETAG, http::HeaderValue::from_static(part))];
        let headers = CallHeaders::new(http::HeaderMap::from_iter(headers));
        Box::pin(async move { Ok(headers.of("ann").within(*part)) })
    }
}

#[tokio::test]
async fn a_scope_has_a_connection_that_the_program_can_end() {
    let fake = FakeServer::new().with_tools([tool("a")]);
    let builder = fake.builder().credentials(Arc::new(Parts));
    let server: McpServer = builder.bind_tools_to_person(true).build().unwrap();
    let part = |part| Values::new().with(Part(part));
    let first = server.tools(&part("1"), None).await.unwrap();
    server.tools(&part("2"), None).await.unwrap();
    assert_eq!(fake.connects(), 2);
    // Both parts belong to the same person.
    call(&first[0], part("2")).await.unwrap();
    assert_eq!(fake.seen("tools/call")[0].headers["etag"], "2");

    server.close_for(&part("1")).await.unwrap();
    server.close_for(&part("1")).await.unwrap();
    settle().await;
    assert!(!server.is_connected(&part("1")).await.unwrap());
    assert!(server.is_connected(&part("2")).await.unwrap());
    let shown = format!("{:?}", CallHeaders::default().of("ann").within("secret"));
    assert!(
        !shown.contains("ann") && !shown.contains("secret"),
        "{shown}"
    );
}

#[tokio::test]
async fn the_program_can_give_its_own_error_for_one_of_the_server() {
    let fake = FakeServer::new().with_tools([tool("a")]);
    let builder = fake.builder().explain_errors(|error| {
        let is_known = matches!(error, McpError::Rpc { code: -5, .. });
        is_known.then(|| Error::new(ErrorKind::ToolExecution, "explained"))
    });
    let server = builder.build().unwrap();
    let values = Values::new();
    let fail = |method, code| {
        fake.next(method, Err(McpError::rpc(code, "https://secret")));
    };
    fail("tools/list", -5);
    let error = server.tools(&values, None).await.unwrap_err();
    assert_eq!(error.message(), "explained");
    for (code, text) in [(-5, "explained"), (-6, "https://secret")] {
        fail("tools/call", code);
        let result = server.call_tool("a", JsonMap::new(), &values).await;
        assert_eq!(result.unwrap_err().message(), text);
    }
    let fake = FakeServer::new();
    fake.fail_connect(McpError::rpc(-5, "https://secret"));
    let builder = fake.builder();
    let builder = builder.explain_errors(|_| Some(Error::new(ErrorKind::Tool, "explained")));
    let error = builder.build().unwrap().connect(&values).await.unwrap_err();
    assert_eq!(error.message(), "explained");
}

#[tokio::test]
async fn an_error_of_the_server_can_become_a_question_for_the_person() {
    let fake = FakeServer::new().with_tools([tool("a")]);
    let builder = fake.builder().explain_errors(|_| {
        let error = Error::new(ErrorKind::UserInputRequired, "sign in first");
        Some(error.with_detail(vec![Content::text("the question")]))
    });
    let server = builder.build().unwrap();
    let tools = server.tools(&Values::new(), None).await.unwrap();
    fake.next("tools/call", Err(McpError::rpc(-5, "https://secret")));
    let result = run_with(&tools[0], json!({}), ToolContext::default()).await;
    let Err(ToolError::NeedsInput(contents)) = result else {
        panic!("{result:?}");
    };
    assert_eq!(crate::support::text(&contents), "the question");
}
