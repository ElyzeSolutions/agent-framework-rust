//! Which agent answers a request, and how long it lives.

use std::sync::{Arc, Mutex, Weak};

use agent_framework_core::types::{Error, ErrorKind, Message, Result};
use agent_framework_core::{Agent, AgentInfo, AgentSetup, AgentStream, ChatOptions, RunRequest};
use agent_framework_foundry_hosting::{AgentSource, ParsedAgentRequest};
use agent_framework_foundry_hosting_responses::ResponsesRequest;
use agent_framework_testkit::ActingAgent;
use serde_json::json;

use crate::support::flows::Notes;
use crate::support::graphs::as_agent;
use crate::support::{Caller, host_of, says};

/// An agent that a test can miss.
struct Watched {
    agent: ActingAgent,
    _life: Arc<()>,
}

impl Agent for Watched {
    fn info(&self) -> &AgentInfo {
        self.agent.info()
    }

    fn setup(&self) -> Option<AgentSetup> {
        self.agent.setup()
    }

    fn respond(&self, request: RunRequest) -> AgentStream {
        self.agent.respond(request)
    }
}

#[derive(Default)]
struct Made {
    requests: Mutex<Vec<Arc<ResponsesRequest>>>,
    agents: Mutex<Vec<ActingAgent>>,
    lives: Mutex<Vec<Weak<()>>>,
}

/// Makes an agent for each request that says the input again.
fn factory(made: &Arc<Made>) -> AgentSource<ResponsesRequest> {
    let made = Arc::clone(made);
    AgentSource::from_factory(move |request: Arc<ResponsesRequest>| {
        let life = Arc::new(());
        let agent = says(&request.input_text());
        made.requests.lock().unwrap().push(request);
        made.agents.lock().unwrap().push(agent.clone());
        made.lives.lock().unwrap().push(Arc::downgrade(&life));
        async { Ok(Watched { agent, _life: life }) }
    })
}

#[tokio::test]
async fn test_factory_receives_current_request_input_scope_and_parsed_options() {
    for is_stream in [false, true] {
        let made = Arc::new(Made::default());
        let host = host_of(factory(&made)).parse_input(|request| async move {
            let options = ChatOptions {
                temperature: Some(0.2),
                ..ChatOptions::default()
            };
            let input = Message::user(request.input_text());
            Ok(ParsedAgentRequest::new(input).with_options(options))
        });
        let caller = Caller::local(host);
        for text in ["first", "second"] {
            let more = json!({"temperature": 0.7, "max_output_tokens": 17});
            let reply = caller.say_with(text, is_stream, more).await;
            reply.complete();
            assert_eq!(reply.text(), text);
        }
        let requests = made.requests.lock().unwrap();
        let inputs: Vec<_> = requests
            .iter()
            .map(|it| it.raw_request["input"].clone())
            .collect();
        assert_eq!(inputs, ["first", "second"]);
        for request in requests.iter() {
            assert!(!request.response_id.is_empty());
            assert_eq!(request.options().unwrap().max_tokens, Some(17));
        }
        assert_ne!(requests[0].response_id, requests[1].response_id);
        for agent in made.agents.lock().unwrap().iter() {
            assert_eq!(agent.requests()[0].options.temperature, Some(0.2));
        }
    }
}

/// An agent has no steps for its start and its end. The host drops it, and that is its end.
#[tokio::test]
async fn test_factory_agent_is_entered_and_exited_for_each_request() {
    let made = Arc::new(Made::default());
    let caller = Caller::local(host_of(factory(&made)));
    for text in ["first", "second"] {
        caller.say(text, false).await.complete();
    }
    let lives = made.lives.lock().unwrap();
    assert_eq!(lives.len(), 2);
    assert!(lives.iter().all(|life| life.upgrade().is_none()));
}

#[tokio::test]
async fn test_request_factory_type_error_is_not_retried_without_request() {
    for is_stream in [false, true] {
        let count = Arc::new(Mutex::new(0));
        let calls = Arc::clone(&count);
        let source = AgentSource::from_factory(move |_: Arc<ResponsesRequest>| {
            *calls.lock().unwrap() += 1;
            let error = Error::new(ErrorKind::Other, "factory construction failed");
            std::future::ready(Result::<ActingAgent>::Err(error))
        });
        let reply = Caller::local(host_of(source)).say("Hello", is_stream).await;
        reply.assert_broken();
        assert!(!reply.body.contains("construction"));
        assert_eq!(*count.lock().unwrap(), 1);
    }
}

#[tokio::test]
async fn test_rejects_factory_workflow_agent_before_dispatch() {
    for stream in [false, true] {
        let heard = Notes::default();
        let own = heard.clone();
        let source = AgentSource::from_factory(move |_: Arc<ResponsesRequest>| {
            std::future::ready(Ok(as_agent(&own)))
        });
        let reply = Caller::local(host_of(source)).say("hello", stream).await;
        assert_eq!(reply.answer()["status"], "failed");
        assert_eq!(reply.answer()["output"], json!([]));
        assert_eq!(heard.len(), 0);
    }
}
