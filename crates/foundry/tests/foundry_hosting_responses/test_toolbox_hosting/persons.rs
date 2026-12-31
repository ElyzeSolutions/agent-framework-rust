//! A tool or a skill of one person in the run of another one.

use agent_framework_core::{Tool, Values};
use agent_framework_mcp::{McpError, McpServer};

use crate::support::{DOCS, call, caller, docs, echo, named, refusal, texts, with_prompts};
use crate::toolboxes::{NEEDS_CONSENT, Remote, consent, invoke, of};

const OTHER: &str = "different caller identity";

#[tokio::test]
async fn test_closed_toolbox_discovers_fresh_functions_for_new_principal() {
    let remote = Remote::start().await;
    remote.set_tools([docs("never")]);
    let toolbox = remote.toolbox();
    let (ann, ben) = (of("ann", "shared"), of("ben", "shared"));
    let old = named(&toolbox.tools(&ann, None).await.unwrap(), DOCS);
    toolbox.close().await;
    let new = named(&toolbox.tools(&ben, None).await.unwrap(), DOCS);
    invoke(&new, &ben).await.unwrap();
    assert!(refusal(&old, &ben).await.contains(OTHER));
    assert_eq!(remote.http.calls("tools/call").len(), 1);
}

/// The names of the lists say who asked.
fn personal(remote: &Remote) {
    use serde_json::json;
    echo(remote);
    remote.answer("tools/list", |request| {
        let mut tool = docs("never");
        tool["name"] = format!("record_{}", caller(request)).into();
        request.result(json!({"tools": [tool]}))
    });
    remote.answer("prompts/list", |request| {
        let name = format!("prompt_{}", caller(request));
        request.result(json!({"prompts": [{"name": name}]}))
    });
}

/// What each person finds before and after the end of the connection. It gives the tool of the second one, and the values of the first.
async fn finds(remote: &Remote, method: &str, prefix: &str) -> (Tool, Values) {
    personal(remote);
    let toolbox = with_prompts(remote);
    let (ann, ben) = (of("ann", "call_a"), of("ben", "call_b"));
    let names = async |values: &Values| {
        let tools = toolbox.tools(values, None).await.unwrap();
        let names = tools.iter().map(|tool| tool.name().to_owned());
        names
            .filter(|name| name.starts_with(prefix))
            .collect::<Vec<_>>()
    };
    assert_eq!(names(&ann).await, [format!("{prefix}_call_a")]);
    toolbox.close().await;
    toolbox.reload(&ben).await.unwrap();
    assert_eq!(names(&ben).await, [format!("{prefix}_call_b")]);
    let requests = remote.http.calls(method);
    assert_eq!(caller(requests.last().unwrap()), "call_b");
    let tools = toolbox.tools(&ben, None).await.unwrap();
    (named(&tools, &format!("{prefix}_call_b")), ann)
}

#[tokio::test]
async fn test_closed_toolbox_load_tools_rebinds_disconnected_owner_context() {
    let remote = Remote::start().await;
    let (of_ben, ann) = finds(&remote, "tools/list", "record").await;
    let text = refusal(&of_ben, &ann).await;
    assert!(text.contains(OTHER), "{text}");
}

#[tokio::test]
async fn test_closed_toolbox_load_prompts_rebinds_disconnected_owner_context() {
    let remote = Remote::start().await;
    let (of_ben, ann) = finds(&remote, "prompts/list", "prompt").await;
    // A prompt runs with the sign-in of the person who uses it.
    let contents = invoke(&of_ben, &ann).await.unwrap();
    assert_eq!(texts(&contents), ["call_a"]);
}

#[tokio::test]
async fn test_generic_mcp_does_not_translate_toolbox_consent() {
    let remote = Remote::start().await;
    remote.fail("tools/call", NEEDS_CONSENT, consent());
    let server = McpServer::http("generic", remote.endpoint("weather"));
    let server = server.build().unwrap();
    let values = of("ann", "1");
    let call_of_server = server.call_tool("get_weather", <_>::default(), &values);
    let error = call_of_server.await.unwrap_err();
    let cause: &McpError = error.downcast_ref().unwrap();
    assert!(matches!(
        cause,
        McpError::Rpc {
            code: NEEDS_CONSENT,
            ..
        }
    ));
    // The toolbox does.
    let error = call(&remote.toolbox(), "get_weather", &values).await;
    let error = error.unwrap_err();
    assert!(agent_framework_foundry::toolbox::ConsentNeeded::of(&error).is_some());
}
