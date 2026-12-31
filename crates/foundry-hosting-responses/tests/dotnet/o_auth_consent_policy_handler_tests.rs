//! `OAuthConsentPolicyHandlerTests.cs`: the links of the consents that a toolbox of the host needs.

use agent_framework_foundry::toolbox::ConsentOrigins;
use agent_framework_foundry_hosting_responses::ResponsesHost;
use agent_framework_testkit::Logs;
use serde_json::json;
use tracing::Level;

use crate::boxes::{Eager, calling, host_with};
use crate::support::{Caller, Reply};
use crate::toolboxes::{NEEDS_CONSENT, Remote, failure};

const LINK: &str = "https://auth.example.com/authorize?state=private-state";

fn example() -> ConsentOrigins {
    ConsentOrigins::only(["https://auth.example.com"]).unwrap()
}

/// Asks a host whose toolbox needs a consent at this place. The toolbox itself allows the example.
async fn ask(
    link: &str,
    change: impl FnOnce(ResponsesHost) -> ResponsesHost,
) -> (Reply, Eager, String) {
    let logs = Logs::start();
    let remote = Remote::start().await;
    let text = failure(&[("send_email", "CONSENT_REQUIRED", link)]);
    remote.fail("tools/list", NEEDS_CONSENT, text);
    let toolbox = remote.builder().consent_origins(example()).build().unwrap();
    let agent = Eager::new();
    let host = change(host_with(agent.clone(), [toolbox]));
    let caller = calling(&Caller::local(host), "call-a");
    let reply = caller.say("Send a mail", false).await;
    // The SDK of MCP writes each message as it is, but only for somebody who looks for an error in it.
    let lines = logs.lines().into_iter();
    let lines = lines.filter(|(level, _)| *level <= Level::INFO);
    let lines: Vec<_> = lines.map(|(_, text)| text).collect();
    (reply, agent, lines.join("\n"))
}

#[tokio::test]
async fn create_async_pending_consent_outside_allowlist_fails_without_surfacing_link_async() {
    let (reply, agent, lines) = ask(LINK, |host| host).await;
    reply.assert_failed("must include an allowed safe HTTPS consent link");
    assert!(!reply.body.contains("auth.example.com"));
    assert!(!lines.contains("private-state"), "{lines}");
    assert!(agent.seen().is_empty());
}

#[tokio::test]
async fn create_async_pending_consent_matching_allowlist_surfaces_consent_request_async() {
    let (reply, agent, lines) = ask(LINK, |host| host.consent_origins(example())).await;
    let answer = reply.answer();
    assert_eq!(answer["status"], "incomplete");
    let output = answer["output"].as_array().unwrap();
    assert_eq!(output.len(), 1);
    assert_eq!(output[0]["consent_link"], LINK);
    assert!(!lines.contains("private-state"), "{lines}");
    assert!(agent.seen().is_empty());
}

/// .NET fails here. In Python and in Rust such a toolbox is down, so the run goes on without its tools. Nobody sees the link.
#[tokio::test]
async fn create_async_pending_invalid_consent_without_allowlist_fails_without_surfacing_link_async()
{
    let link = "http://auth.example.com/authorize?state=private-state";
    let (reply, agent, lines) = ask(link, |host| host).await;
    reply.complete();
    assert!(!reply.body.contains("auth.example.com"));
    assert!(!lines.contains("private-state"), "{lines}");
    assert_eq!(json!(agent.seen()), json!([[]]));
}
