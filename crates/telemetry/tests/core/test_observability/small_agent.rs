//! An agent that is not a [`ChatAgent`]: it has its own answers and no model.
//!
//! [`ChatAgent`]: https://docs.rs/agent-framework-rust-agent

use std::sync::Arc;

use agent_framework_core::types::{
    AgentResponse, AgentResponseUpdate, Content, Error, Message, Role, UsageDetails,
};
use agent_framework_core::{
    Agent, AgentInfo, AgentStream, ChatOptions, Delivery, RunRequest, Session,
};
use agent_framework_telemetry::{RunFacts, RunSpan};

/// What the agent does in a run.
type Play = Arc<dyn Fn(&RunRequest) -> AgentStream + Send + Sync>;

/// The agent of the Python tests.
#[derive(Clone)]
pub struct SmallAgent {
    info: AgentInfo,
    pub options: ChatOptions,
    play: Play,
}

impl SmallAgent {
    /// An agent that answers "Agent response", or "Hello from agent" in two parts.
    pub fn new() -> Self {
        Self::with(|request| match request.delivery {
            Delivery::Whole => AgentStream::from_response(whole()),
            Delivery::Streamed => parts(["Hello", " from agent"], None),
        })
    }

    /// An agent with its own stream.
    pub fn with(play: impl Fn(&RunRequest) -> AgentStream + Send + Sync + 'static) -> Self {
        Self {
            info: AgentInfo {
                id: "test_agent_id".into(),
                name: Some("test_agent".into()),
                description: Some("Test agent description".into()),
            },
            options: ChatOptions {
                model: Some("TestModel".to_owned()),
                ..ChatOptions::default()
            },
            play: Arc::new(play),
        }
    }
}

impl Agent for SmallAgent {
    fn info(&self) -> &AgentInfo {
        &self.info
    }

    fn respond(&self, mut request: RunRequest) -> AgentStream {
        let RunRequest {
            input,
            session,
            options,
            values,
            stop,
            ..
        } = &mut request;
        let span = RunSpan::open(values, || {
            let mut facts = RunFacts::new(&self.info, input);
            facts.provider = "test_agent_system";
            facts.options = self.options.merge(options);
            let id = session.as_ref().and_then(Session::service_id);
            facts.conversation = id.and_then(|id| id.as_str().map(str::to_owned));
            facts.stop = stop.clone();
            facts
        });
        span.around(|| (self.play)(&request))
    }
}

fn whole() -> AgentResponse {
    let mut response = AgentResponse::new(vec![Message::assistant("Agent response")]);
    response.response_id = Some("test_response_id".to_owned());
    let usage = UsageDetails::new()
        .with(UsageDetails::INPUT, 15)
        .with(UsageDetails::OUTPUT, 25);
    response.usage_details = Some(usage);
    response
}

/// Gives these texts, one after the other, and fails then with this error.
pub fn parts<const N: usize>(texts: [&'static str; N], error: Option<Error>) -> AgentStream {
    AgentStream::generate(move |out| async move {
        for text in texts {
            out.send(said(text)).await;
        }
        match error {
            Some(error) => Err(error),
            None => Ok(AgentResponse::new(vec![Message::assistant(texts.concat())])),
        }
    })
}

fn said(text: &str) -> AgentResponseUpdate {
    AgentResponseUpdate {
        contents: vec![Content::text(text)],
        role: Some(Role::ASSISTANT),
        ..AgentResponseUpdate::default()
    }
}
