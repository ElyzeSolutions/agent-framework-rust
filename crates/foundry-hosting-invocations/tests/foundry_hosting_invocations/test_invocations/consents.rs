//! The agent needs a consent of the person.

use std::sync::Arc;

use agent_framework_core::types::{Content, Error, ErrorKind};
use agent_framework_foundry::toolbox::ConsentOrigins;
use agent_framework_foundry_hosting::AgentSource;
use agent_framework_foundry_hosting_invocations::{InvocationRequest, InvocationsHost};
use agent_framework_testkit::{Act, ActingAgent};

use super::host;
use crate::support::Caller;
use crate::support::sessions::Sessions;
use crate::support::tools::{CONSENT_LINK, agent, connect, has_keys, script};

const OTHER_LINK: &str = "https://consent.example.com/authorize";

fn needs_consent(link: &str) -> Error {
    let contents = vec![Content::consent_request(link)];
    Error::new(ErrorKind::UserInputRequired, "a consent is missing").with_detail(contents)
}

/// The agent has a tool that needs a consent.
fn with_tool(link: &'static str) -> InvocationsHost {
    let call = vec![Content::function_call("call-1", "connect", "{}")];
    let client = script([call, vec![Content::text("Connected.")]]);
    let source = AgentSource::new(agent(&client, vec![connect(link)])).unwrap();
    InvocationsHost::new(source).sessions(Arc::new(Sessions::default()))
}

/// The program cannot make the agent without a consent.
fn at_the_start(link: &'static str) -> InvocationsHost {
    let source = AgentSource::from_factory(move |_: Arc<InvocationRequest>| async move {
        Err::<ActingAgent, _>(needs_consent(link))
    });
    InvocationsHost::new(source).sessions(Arc::new(Sessions::default()))
}

#[tokio::test]
async fn test_consent_that_a_tool_needs_becomes_a_request_frame_without_a_request_id() {
    for is_stream in [false, true] {
        let paused = Caller::local(with_tool(CONSENT_LINK))
            .say("connect", is_stream)
            .await;
        paused.text();
        let frames = paused.requests();
        assert_eq!(frames.len(), 1);
        // Nobody answers it: the person gives the consent on the page, and the caller sends a new turn.
        assert!(has_keys(&frames[0], &["type", "data"]));
        assert_eq!(frames[0]["data"]["type"], "oauth_consent_request");
        assert_eq!(frames[0]["data"]["consent_link"], CONSENT_LINK);
    }
}

#[tokio::test]
async fn test_consent_error_from_the_agent_becomes_a_request_frame() {
    for is_stream in [false, true] {
        let failing = ActingAgent::new(Act::Break(Vec::new(), needs_consent(CONSENT_LINK)));
        let run = host(&failing, &Sessions::default());
        for host in [at_the_start(CONSENT_LINK), run] {
            let paused = Caller::local(host).say("connect", is_stream).await;
            assert_eq!(paused.text(), "");
            let frames = paused.requests();
            assert_eq!(frames.len(), 1);
            assert!(has_keys(&frames[0], &["type", "data"]));
            assert_eq!(frames[0]["data"]["consent_link"], CONSENT_LINK);
        }
    }
}

#[tokio::test]
async fn test_consent_link_outside_the_allowlist_fails_the_turn() {
    for is_stream in [false, true] {
        for new in [with_tool, at_the_start] {
            let failed = Caller::local(new(OTHER_LINK))
                .say("connect", is_stream)
                .await;
            let (status, code, _) = failed.failure();
            assert_eq!((status, code.as_str()), (500, "invalid_agent_output"));
            assert!(!failed.body.contains(OTHER_LINK) && !failed.body.contains("request_info"));
            let origins = ConsentOrigins::only(["https://consent.example.com"]).unwrap();
            let caller = Caller::local(new(OTHER_LINK).consent_origins(origins));
            let frames = caller.say("connect", is_stream).await.requests();
            assert_eq!(frames[0]["data"]["consent_link"], OTHER_LINK);
        }
    }
}
