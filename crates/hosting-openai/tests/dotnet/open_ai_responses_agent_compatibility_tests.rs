use std::sync::Arc;

use agent_framework_agent::ChatAgent;
use agent_framework_core::{Agent, AgentInfo, AgentStream, RunRequest, ToolRunner};
use agent_framework_hosting::{AgentState, Agents};
use agent_framework_hosting_openai::AllowedOptions;
use agent_framework_hosting_openai::responses::{ResponsesServer, ResponsesSettings};
use agent_framework_testkit::{ActingAgent, FakeClient, say};
use serde_json::{Value, json};

use crate::server::{site_of, text};
use crate::site::Site;

/// Hides what is inside, as an agent of a program can do.
struct Wrapped<A>(A);

impl<A: Agent> Agent for Wrapped<A> {
    fn info(&self) -> &AgentInfo {
        self.0.info()
    }

    fn respond(&self, request: RunRequest) -> AgentStream {
        self.0.respond(request)
    }
}

/// The agent alone, and the same agent among others.
fn sites(make: impl Fn() -> Arc<dyn Agent>) -> [Site; 2] {
    let settings = || ResponsesSettings {
        allowed: AllowedOptions::only(["function_tools"]).refuse_others(),
        ..ResponsesSettings::default()
    };
    let alone = ResponsesServer::new(AgentState::from_shared(make()));
    let agents = Agents::new().with(AgentState::from_shared(make())).unwrap();
    let named = ResponsesServer::choosing(agents);
    [alone, named].map(|server| site_of(&server.settings(settings())))
}

fn request(with_tools: bool) -> Value {
    let mut body = json!({"agent": {"name": "test-agent"}, "input": "hello"});
    if with_tools {
        body["tools"] = json!([{"type": "function", "name": "client_function"}]);
    }
    body
}

fn chat(client: &FakeClient) -> ChatAgent {
    ChatAgent::builder(client.clone())
        .name("test-agent")
        .build()
        .unwrap()
}

#[tokio::test]
async fn default_mapping_forwards_functions_without_requiring_discoverable_chat_client_agent_async()
{
    for is_wrapped in [false, true] {
        let client = FakeClient::new([say("One"), say("Two")]);
        let sites = sites(|| {
            if is_wrapped {
                Arc::new(Wrapped(chat(&client)))
            } else {
                Arc::new(chat(&client))
            }
        });
        for site in sites {
            let answer = site.respond(request(true)).await;
            assert_eq!(answer["tools"][0]["name"], "client_function");
        }
        for request in client.requests() {
            let [tool] = request.options.tools.as_slice() else {
                panic!("one tool");
            };
            assert_eq!(tool.name(), "client_function");
            // The caller runs it.
            assert!(matches!(tool.runner(), ToolRunner::Host));
        }
    }
}

#[tokio::test]
async fn default_mapping_agent_ignoring_chat_options_can_respond_async() {
    let words = "Response without function support.";
    let make = || {
        let agent = ActingAgent::saying(words);
        Arc::new(agent.with_info(|info| info.name = Some("test-agent".into()))) as _
    };
    for site in sites(make) {
        assert_eq!(text(&site.respond(request(true)).await), words);
    }
}

#[tokio::test]
async fn default_mapping_without_client_functions_does_not_require_chat_client_agent_async() {
    let client = FakeClient::new([say("One"), say("Two")]);
    for site in sites(|| Arc::new(Wrapped(chat(&client)))) {
        assert_eq!(site.respond(request(false)).await["status"], "completed");
    }
    assert!(
        client
            .requests()
            .iter()
            .all(|request| request.options.tools.is_empty())
    );
}
