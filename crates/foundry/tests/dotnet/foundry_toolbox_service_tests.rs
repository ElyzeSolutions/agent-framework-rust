//! `FoundryToolboxServiceTests.cs`: the toolboxes of an agent for one request.

use std::time::Duration;

use agent_framework_core::Environment;
use agent_framework_foundry::FoundryToolbox;
use agent_framework_foundry::toolbox::ToolboxSet;
use agent_framework_testkit::Logs;
use tracing::Level;

use crate::toolboxes::{CALL_ID, LINK, NEEDS_CONSENT, Remote, SignIn, consent, failure, of, rules};

#[tokio::test]
async fn resolve_async_endpoint_override_wins_over_env_async() {
    let remote = Remote::start().await;
    let project = "https://from-env.services.ai.azure.com";
    let environment = Environment::empty()
        .with("TOOLBOX_ENDPOINT", format!("{project}/mcp"))
        .with("FOUNDRY_PROJECT_ENDPOINT", project)
        .with("TOOLBOX_NAME", "from-env");
    let toolbox = remote.builder().environment(environment).name("mine");
    let toolbox = toolbox.build().unwrap();
    toolbox.connect(&of("ann", "1")).await.unwrap();
    assert_eq!(toolbox.name(), "mine");
    assert_eq!(remote.http.calls("initialize").len(), 1);
}

#[tokio::test]
async fn start_async_with_endpoint_and_no_toolboxes_completes_async() {
    let set = ToolboxSet::default();
    let answer = set.open(&of("ann", "1")).await;
    assert_eq!((answer.tools.len(), answer.consents.len()), (0, 0));
    set.end_request(&of("ann", "1")).await.unwrap();
}

#[tokio::test]
async fn start_async_duplicate_names_opens_each_toolbox_once_per_response_async() {
    let remote = Remote::start().await;
    let named = |name: &str| remote.builder().name(name).build().unwrap();
    let set = ToolboxSet::new([named("tb"), named("TB")]);
    let names: Vec<_> = set.toolboxes().iter().map(FoundryToolbox::name).collect();
    assert_eq!(names, ["tb"]);
    assert_eq!(set.open(&of("ann", "1")).await.tools.len(), 1);
    assert_eq!(remote.http.calls("initialize").len(), 1);
}

#[test]
fn start_async_allows_well_formed_single_segment_name_async() {
    let project = "https://p.services.ai.azure.com/api/projects/demo/";
    for name in ["my-toolbox", "sales", "box.v2", "a..b", "a~b_c"] {
        let toolbox = FoundryToolbox::builder(SignIn::default());
        let toolbox = toolbox.environment(Environment::empty());
        let toolbox = toolbox.in_project(project, name).build().unwrap();
        assert_eq!(toolbox.name(), name);
    }
}

#[tokio::test]
async fn start_async_opens_no_toolbox_async() {
    let remote = Remote::start().await;
    let toolbox = remote.toolbox();
    let _skills = toolbox.skills().into_provider();
    let _set = ToolboxSet::new([toolbox]);
    assert_eq!(remote.http.seen().len(), 0);
    assert_eq!(remote.sign_in.scopes(), [""; 0]);
}

#[tokio::test]
async fn resolve_async_unreachable_toolbox_continues_without_its_tools_async() {
    let logs = Logs::start();
    let remote = Remote::start().await;
    let broken = remote.builder().endpoint("http://127.0.0.1:1/unreachable");
    let broken = broken.name("broken-toolbox").build().unwrap();
    let set = ToolboxSet::new([broken, remote.toolbox()]);
    let answer = set.open(&of("ann", "1")).await;
    assert_eq!(rules(&answer.tools), [("get_weather", false)]);
    assert_eq!(answer.consents.len(), 0);
    let warnings = logs.warnings();
    let named = warnings
        .iter()
        .filter(|line| line.contains("broken-toolbox"));
    assert_eq!(named.count(), 1, "{warnings:?}");
}

#[tokio::test]
async fn resolve_async_consent_mixed_with_other_failure_logs_no_consent_link_async() {
    let logs = Logs::start();
    let remote = Remote::start().await;
    let sources = [
        ("send_email", "CONSENT_REQUIRED", LINK),
        ("search", "UPSTREAM_ERROR", "Upstream returned 502."),
    ];
    remote.fail("tools/list", -32603, failure(&sources));
    let answer = ToolboxSet::new([remote.toolbox()])
        .open(&of("ann", "1"))
        .await;
    assert_eq!((answer.tools.len(), answer.consents.len()), (0, 0));
    // At this level the SDK for MCP writes each message.
    let lines = logs.lines().into_iter();
    let mut lines = lines.filter(|(level, _)| *level != Level::TRACE);
    assert!(lines.all(|(_, line)| !line.contains("azure-apim")));
    let expected = "send_email (CONSENT_REQUIRED), search (UPSTREAM_ERROR)";
    assert!(logs.warnings().iter().any(|line| line.contains(expected)));
}

#[tokio::test]
async fn resolve_async_toolbox_times_out_without_response_cancellation_continues_with_other_toolboxes_async()
 {
    let (slow, fast) = (Remote::start().await, Remote::start().await);
    slow.silence("tools/list");
    let soon = Duration::from_millis(100);
    let toolbox = slow.builder().name("slow");
    let toolbox = toolbox.server(move |server| server.request_timeout(soon));
    let set = ToolboxSet::new([toolbox.build().unwrap(), fast.toolbox()]);
    let answer = set.open(&of("ann", "1")).await;
    assert_eq!(rules(&answer.tools), [("get_weather", false)]);
}

#[tokio::test]
async fn resolve_async_response_canceled_propagates_and_scope_ends_opened_connections_async() {
    let (opened, waiting) = (Remote::start().await, Remote::start().await);
    waiting.silence("tools/list");
    let toolbox = opened.toolbox();
    let other = waiting.builder().name("waiting").build().unwrap();
    let set = ToolboxSet::new([toolbox.clone(), other]);
    let ann = of("ann", "1");
    let soon = Duration::from_millis(300);
    tokio::time::timeout(soon, set.open(&ann))
        .await
        .unwrap_err();
    assert!(toolbox.server().is_connected(&ann).await.unwrap());
    set.end_request(&ann).await.unwrap();
    assert_eq!((opened.ends(), waiting.ends()), (1, 1));
}

#[tokio::test]
async fn resolve_async_consent_required_returns_consents_without_tools_async() {
    let (ready, closed) = (Remote::start().await, Remote::start().await);
    closed.fail("tools/list", NEEDS_CONSENT, consent());
    let other = closed.builder().name("needs-consent").build().unwrap();
    let set = ToolboxSet::new([ready.toolbox(), other]);
    let ann = of("ann", "1");
    let answer = set.open(&ann).await;
    assert_eq!(answer.tools.len(), 0);
    let [consent] = &*answer.consents else {
        panic!("{answer:?}");
    };
    assert_eq!(consent.toolbox(), "needs-consent");
    assert_eq!(consent.contents().len(), 1);
    set.end_request(&ann).await.unwrap();
    assert_eq!(ready.ends(), 1);
}

#[tokio::test]
async fn resolve_async_concurrent_scopes_open_independent_connections_async() {
    let remote = Remote::start().await;
    let set = ToolboxSet::new([remote.toolbox()]);
    // The same user, but two requests.
    let (one, two) = (of("ann", "1"), of("ann", "2"));
    tokio::join!(set.open(&one), set.open(&two));
    let mut ids = remote.headers("tools/list", CALL_ID);
    ids.sort();
    assert_eq!(ids, [Some("1".to_owned()), Some("2".to_owned())]);
    let mut sessions = remote.headers("tools/list", "mcp-session-id");
    sessions.sort();
    sessions.dedup();
    assert_eq!(sessions.len(), 2);
    set.end_request(&one).await.unwrap();
    assert_eq!(remote.ends(), 1);
    set.end_request(&two).await.unwrap();
    assert_eq!(remote.ends(), 2);
}

#[tokio::test]
async fn dispose_async_ends_every_connection_the_scope_opened_async() {
    let (one, two) = (Remote::start().await, Remote::start().await);
    let other = two.builder().name("calendar").build().unwrap();
    let set = ToolboxSet::new([one.toolbox(), other]);
    let ann = of("ann", "1");
    set.open(&ann).await;
    set.end_request(&ann).await.unwrap();
    // A second time does nothing.
    set.end_request(&ann).await.unwrap();
    assert_eq!((one.ends(), two.ends()), (1, 1));
}

#[tokio::test]
async fn dispose_async_disposal_failure_disposes_remaining_resources_and_does_not_throw_async() {
    let (broken, good) = (Remote::start().await, Remote::start().await);
    let other = good.builder().name("continues").build().unwrap();
    let set = ToolboxSet::new([broken.toolbox(), other]);
    let ann = of("ann", "1");
    set.open(&ann).await;
    broken.sign_in.fail();
    // Rust gives the failure to the caller. The other toolbox ends in any case.
    set.end_request(&ann).await.unwrap_err();
    assert_eq!((broken.ends(), good.ends()), (0, 1));
}

#[tokio::test]
async fn resolve_async_opens_every_toolbox_with_the_scope_call_id_async() {
    let (one, two) = (Remote::start().await, Remote::start().await);
    let other = two.builder().name("calendar").build().unwrap();
    let set = ToolboxSet::new([one.toolbox(), other]);
    assert_eq!(set.open(&of("ann", "call-a")).await.tools.len(), 2);
    for remote in [one, two] {
        let ids = remote.headers("initialize", CALL_ID);
        assert_eq!(ids, [Some("call-a".to_owned())]);
    }
}
