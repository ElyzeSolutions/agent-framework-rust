//! What a request to a toolbox says about the caller.

use agent_framework_core::telemetry::{FreshProcess, features};
use agent_framework_core::types::{Error, ErrorKind};
use agent_framework_core::{Environment, Values};
use agent_framework_foundry::toolbox::{FoundryToolboxBuilder, TOOLBOX_SCOPE};
use agent_framework_skills::{SkillsSource, SkillsSourceContext};
use http::HeaderMap;
use tokio::join;

use crate::mcp_http::{HttpServer, Response};
use crate::support::{call, caller, echo, named, texts, with_prompts};
use crate::toolboxes::{CALL_ID, Remote, invoke, of};

const TOOL: &str = "get_weather";

#[test]
fn test_toolbox_owns_feature_index_53() {
    assert_eq!(features::FOUNDRY_TOOLBOX, 53);
}

#[tokio::test]
async fn test_toolbox_marks_feature_on_successful_connect_not_construction() {
    let process = FreshProcess::start();
    let remote = Remote::start().await;
    let toolbox = remote.toolbox();
    assert_eq!(process.token(), None);
    remote.fail("initialize", -32603, "Away");
    toolbox.connect(&of("ann", "1")).await.unwrap_err();
    let number = || {
        let token = process.token();
        let token = token.as_deref().and_then(|token| token.strip_prefix("v1."));
        token.map_or(0, |number| u64::from_str_radix(number, 16).unwrap())
    };
    let mark = 1 << features::FOUNDRY_TOOLBOX;
    assert_eq!(number() & mark, 0);
    remote.repair();
    toolbox.connect(&of("ann", "1")).await.unwrap();
    assert_eq!(number() & mark, mark);
}

#[tokio::test]
async fn test_auth_flow_injects_bearer_token() {
    let remote = Remote::start().await;
    remote.toolbox().connect(&of("ann", "1")).await.unwrap();
    let sent = remote.http.seen();
    let is_signed = |header| header == Some("Bearer secret");
    assert!(sent.iter().all(|it| is_signed(it.header("authorization"))));
    let scopes = remote.sign_in.scopes();
    assert_eq!(scopes[0], TOOLBOX_SCOPE);
    assert!(scopes.iter().all(|scope| scope == TOOLBOX_SCOPE));
}

#[tokio::test]
async fn test_auth_flow_injects_foundry_features_header() {
    for (more, expected) in [
        (None, "Toolboxes=V1Preview"),
        (Some("   "), "Toolboxes=V1Preview"),
        (
            Some("FeatureOne=Enabled,FeatureTwo=Enabled"),
            "Toolboxes=V1Preview,FeatureOne=Enabled,FeatureTwo=Enabled",
        ),
        // A header has no space at its end.
        (
            Some("FeatureOne=Enabled, toolboxes=v1preview "),
            "FeatureOne=Enabled, toolboxes=v1preview",
        ),
    ] {
        let remote = Remote::start().await;
        let environment = Environment::empty();
        let environment = match more {
            None => environment,
            Some(more) => environment.with("FOUNDRY_AGENT_TOOLSET_FEATURES", more),
        };
        let toolbox = remote.builder().environment(environment).build().unwrap();
        toolbox.connect(&of("ann", "1")).await.unwrap();
        let sent = remote.headers("initialize", "foundry-features");
        assert_eq!(sent, [Some(expected.to_owned())]);
    }
}

/// Sends each request with this method to another server, which must see nothing.
async fn redirect(method: &str) {
    let other = HttpServer::start(|_| Response::status(500)).await;
    let remote = Remote::start().await;
    let url = other.url();
    remote.answer(method, move |_| {
        Response::status(307).with("location", &url)
    });
    let toolbox = remote.toolbox();
    let result = call(&toolbox, TOOL, &of("ann", "1")).await;
    result.unwrap_err();
    assert_ne!(remote.http.calls(method).len(), 0);
    assert_eq!(other.seen().len(), 0);
}

#[tokio::test]
async fn test_auth_flow_attaches_credentials_only_to_pinned_origin() {
    redirect("tools/call").await;
}

#[tokio::test]
async fn test_toolbox_client_pins_credentials_to_configured_endpoint() {
    redirect("initialize").await;
}

/// The value `custom` of the run goes into a header. It must be there.
fn with_custom(remote: &Remote) -> FoundryToolboxBuilder {
    remote.builder().headers(|values| {
        let custom = values.json("custom").and_then(|custom| custom.as_str());
        let custom = custom.ok_or_else(|| Error::new(ErrorKind::InvalidValue, "no custom"))?;
        let mut headers = HeaderMap::new();
        headers.insert("x-custom-header", custom.parse().unwrap());
        headers.insert(CALL_ID, "untrusted-override".parse().unwrap());
        headers.insert("authorization", "untrusted".parse().unwrap());
        Ok(headers)
    })
}

fn custom(values: Values) -> Values {
    values.with_json("custom", "custom-value")
}

#[tokio::test]
async fn test_toolbox_header_provider_forwards_platform_headers_and_preserves_caller_headers() {
    let remote = Remote::start().await;
    let toolbox = with_custom(&remote).build().unwrap();
    toolbox
        .connect(&custom(of("ann", "call-xyz")))
        .await
        .unwrap();
    toolbox.connect(&custom(Values::new())).await.unwrap();
    let sent = |name| remote.headers("initialize", name);
    let both = |text: &str| [Some(text.to_owned()), Some(text.to_owned())];
    assert_eq!(sent("x-custom-header"), both("custom-value"));
    assert_eq!(sent("authorization"), both("Bearer secret"));
    // What the platform does not say is not there, whatever the program says.
    assert_eq!(sent(CALL_ID), [Some("call-xyz".to_owned()), None]);
}

#[tokio::test]
async fn test_toolbox_header_provider_does_not_retain_prior_platform_context() {
    let remote = Remote::start().await;
    let toolbox = remote.toolbox();
    for values in [of("ann", "canary-call-id"), Values::new()] {
        call(&toolbox, TOOL, &values).await.unwrap();
    }
    let sent = remote.headers("tools/call", CALL_ID);
    assert_eq!(sent, [Some("canary-call-id".to_owned()), None]);
}

#[tokio::test]
async fn test_prompt_in_detached_child_uses_current_platform_context() {
    let remote = Remote::start().await;
    echo(&remote);
    let toolbox = with_prompts(&remote);
    let first = of("ann", "CALL-A");
    let tools = toolbox.tools(&first, None).await.unwrap();
    let prompt = named(&tools, "request-prompt");
    call(&toolbox, TOOL, &first).await.unwrap();
    let child = tokio::spawn(async move {
        let next = of("ann", "CALL-B");
        let by_tool = invoke(&prompt, &next).await.unwrap();
        assert_eq!(texts(&by_tool), ["CALL-B"]);
        let server = toolbox.server();
        let by_name = server.get_prompt("request-prompt", <_>::default(), &next);
        assert_eq!(by_name.await.unwrap(), "CALL-B");
    });
    child.await.unwrap();
    let requests = remote.http.calls("prompts/get");
    assert_eq!(requests.len(), 2);
    for request in requests {
        assert_eq!(request.header("mcp-session-id"), Some("session-CALL-B"));
    }
    assert_eq!(remote.http.calls("initialize").len(), 2);
}

#[tokio::test]
async fn test_custom_header_provider_key_error_does_not_drop_platform_headers() {
    let remote = Remote::start().await;
    let toolbox = with_custom(&remote).build().unwrap();
    let values = of("ann", "CALL-X");
    call(&toolbox, TOOL, &custom(values.clone())).await.unwrap();
    let error = call(&toolbox, TOOL, &values).await.unwrap_err();
    assert_eq!(error.message(), "no custom");
    let calls = remote.http.calls("tools/call");
    assert_eq!(calls.len(), 1);
    assert_eq!(caller(&calls[0]), "CALL-X");
    assert_eq!(calls[0].header("x-custom-header"), Some("custom-value"));
}

#[tokio::test]
async fn test_custom_header_provider_missing_seeded_value_still_fails_connect() {
    let remote = Remote::start().await;
    let toolbox = with_custom(&remote).build().unwrap();
    toolbox.connect(&of("ann", "CALL-X")).await.unwrap_err();
    assert_eq!(remote.http.seen().len(), 0);
}

#[tokio::test]
async fn test_toolbox_rebinds_after_connection_without_request_context() {
    let remote = Remote::start().await;
    echo(&remote);
    let toolbox = remote.toolbox();
    toolbox.connect(&Values::new()).await.unwrap();
    let values = of("ann", "CALL-B");
    call(&toolbox, TOOL, &values).await.unwrap();
    let starts = remote.headers("initialize", CALL_ID);
    assert_eq!(starts, [None, Some("CALL-B".to_owned())]);
    let calls = remote.http.calls("tools/call");
    assert_eq!(calls[0].header("mcp-session-id"), Some("session-CALL-B"));
}

#[tokio::test]
async fn test_toolbox_concurrent_callers_use_their_own_call_id() {
    let remote = Remote::start().await;
    echo(&remote);
    let toolbox = remote.toolbox();
    toolbox.connect(&of("ann", "CALL-A")).await.unwrap();
    let (second, third) = (of("ann", "CALL-B"), of("ann", "CALL-C"));
    let calls = join!(call(&toolbox, TOOL, &second), call(&toolbox, TOOL, &third));
    assert_eq!(texts(&calls.0.unwrap()), ["CALL-B"]);
    assert_eq!(texts(&calls.1.unwrap()), ["CALL-C"]);
    for request in remote.http.calls("tools/call") {
        let session = format!("session-{}", caller(&request));
        assert_eq!(request.header("mcp-session-id"), Some(&*session));
    }
}

#[tokio::test]
async fn test_toolbox_concurrent_skill_reads_use_their_own_call_id() {
    let remote = Remote::start().await;
    echo(&remote);
    let toolbox = with_custom(&remote).build().unwrap();
    toolbox.connect(&custom(of("ann", "CALL-A"))).await.unwrap();
    let provider = toolbox.skills().into_provider();
    let read = async |id: &str| {
        let context = SkillsSourceContext {
            values: custom(of("ann", id)),
            ..SkillsSourceContext::default()
        };
        let skills = provider.source().skills(&context).await.unwrap();
        assert_eq!(skills.len(), 1);
        let content = skills[0].content().await.unwrap();
        let resource = skills[0].resource("reference.md").await.unwrap().unwrap();
        let resource = resource.read(<_>::default()).await.unwrap();
        for text in [&*content, resource[0].as_text().unwrap()] {
            assert!(text.contains(&format!("Call ID: {id}")), "{text}");
        }
    };
    join!(read("CALL-B"), read("CALL-C"));
    let requests = remote.http.calls("resources/read");
    let count = |id| requests.iter().filter(|it| caller(it) == id).count();
    assert_eq!(
        (count("CALL-B"), count("CALL-C"), requests.len()),
        (3, 3, 6)
    );
    for request in requests {
        let session = format!("session-{}", caller(&request));
        assert_eq!(request.header("mcp-session-id"), Some(&*session));
        assert_eq!(request.header("x-custom-header"), Some("custom-value"));
    }
}

#[tokio::test]
async fn test_toolbox_skills_reject_header_provider_that_requires_runtime_kwargs() {
    let remote = Remote::start().await;
    echo(&remote);
    let toolbox = with_custom(&remote).build().unwrap();
    let provider = toolbox.skills().into_provider();
    let context = SkillsSourceContext {
        values: of("ann", "CALL-X"),
        ..SkillsSourceContext::default()
    };
    let error = provider.source().skills(&context).await.err().unwrap();
    assert_eq!(error.message(), "no custom");
    assert_eq!(remote.http.calls("resources/read").len(), 0);
}
