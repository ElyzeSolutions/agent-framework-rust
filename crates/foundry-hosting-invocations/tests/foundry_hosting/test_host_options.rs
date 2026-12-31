//! Settings and errors that are the same for the host of an agent and the host of a workflow.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use agent_framework_core::types::{Error, ErrorKind, Message, Result};
use agent_framework_core::{AgentSetup, StopToken};
use agent_framework_foundry_hosting::{
    AgentSource, FoundryServer, HostConfig, InvalidHostedRequest, MemoryStateStores,
    ParsedAgentRequest, WorkflowSource, WorkflowTurn,
};
use agent_framework_foundry_hosting_invocations::{
    InvocationRequest, InvocationsHost, InvocationsWorkflowHost,
};
use agent_framework_testkit::{Act, ActingAgent, in_time, text_updates};
use agent_framework_workflows::{AgentExecutor, Workflow, WorkflowBuilder};
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio::sync::Semaphore;

use crate::support::states::States;
use crate::support::{Caller, Reader, Reply, local, until};

const SECRET: &str = "library detail that the caller must not see";

#[derive(Debug, Clone, Copy, PartialEq)]
enum Kind {
    Agent,
    Workflow,
}

const KINDS: [Kind; 2] = [Kind::Agent, Kind::Workflow];

/// Fails or lets a request through.
type Check = fn(&InvocationRequest) -> Result<()>;

/// What a test changes at a host.
struct Setup {
    agent: ActingAgent,
    factory: Check,
    parser: Check,
}

impl Setup {
    fn new(agent: &ActingAgent) -> Self {
        Self {
            agent: agent.clone(),
            factory: |_| Ok(()),
            parser: |_| Ok(()),
        }
    }

    fn caller(self, kind: Kind) -> Caller {
        self.with(kind, local())
    }

    /// Both hosts run the same agent, and read the same request.
    fn with(self, kind: Kind, config: HostConfig) -> Caller {
        let Self {
            agent,
            factory,
            parser,
        } = self;
        let state = Arc::new(MemoryStateStores::new());
        match kind {
            Kind::Agent => {
                let source = AgentSource::from_factory(move |request: Arc<InvocationRequest>| {
                    let agent = factory(&request).map(|()| agent.clone());
                    async move { agent }
                });
                let host = InvocationsHost::new(source).parse_input(move |request| async move {
                    parser(&request)?;
                    let body: Value = request.json()?;
                    let text = body["messages"].as_str().unwrap_or_default().to_owned();
                    let parsed = ParsedAgentRequest::new(vec![Message::user(text)]);
                    Ok(parsed.with_stream(body["stream"] == true))
                });
                Caller::new(host.state(state), config)
            }
            Kind::Workflow => {
                let source = WorkflowSource::new(move |request: Arc<InvocationRequest>| {
                    let workflow = factory(&request).and_then(|()| flow(&agent));
                    async move { workflow }
                });
                let host = InvocationsWorkflowHost::new(source, move |request| async move {
                    parser(&request)?;
                    let body: Value = request.json()?;
                    let text = body["messages"].as_str().unwrap_or_default().to_owned();
                    let turn = WorkflowTurn::input(vec![Message::user(text)]);
                    Ok(turn.with_stream(body["stream"] == true))
                });
                Caller::new(host.state(state), config)
            }
        }
    }
}

fn flow(agent: &ActingAgent) -> Result<Workflow> {
    // The host of a workflow must know who keeps the messages of an agent.
    let agent = agent.clone().with_setup(AgentSetup::default());
    let agent = AgentExecutor::new(Arc::new(agent)).id("agent").build()?;
    WorkflowBuilder::new(&agent).name("minimal").build()
}

fn workflow_host(states: &States, agent: &ActingAgent) -> InvocationsWorkflowHost {
    let agent = agent.clone();
    let source = WorkflowSource::new(move |_: Arc<InvocationRequest>| {
        let workflow = flow(&agent);
        async move { workflow }
    });
    let parse = |_| async { Ok(WorkflowTurn::input(vec![Message::user("hello")])) };
    InvocationsWorkflowHost::new(source, parse).state(Arc::new(states.clone()))
}

fn is_complete(reply: &Reply) -> bool {
    reply.status == 200 && !reply.body.contains("\"error\"")
}

/// Works until the test adds a permit, and says something then. All later runs answer at once.
fn gated() -> (ActingAgent, Arc<Semaphore>) {
    let gate = Arc::new(Semaphore::new(0));
    let act = Act::Gate(Vec::new(), Arc::clone(&gate), Box::new(Act::say("first")));
    (ActingAgent::new(act).then(Act::say("next")), gate)
}

/// A function that makes an agent or a workflow has one form in Rust.
#[tokio::test]
async fn test_every_host_passes_the_request_to_each_accepted_factory_form() {
    static SEEN: Mutex<Vec<Value>> = Mutex::new(Vec::new());
    for kind in KINDS {
        let mut setup = Setup::new(&ActingAgent::saying("ok"));
        setup.factory = |request| {
            SEEN.lock().unwrap().push(request.json()?);
            Ok(())
        };
        assert!(is_complete(&setup.caller(kind).say("hello", false).await));
        let expected = json!({"messages": "hello", "stream": false});
        assert_eq!(SEEN.lock().unwrap().split_off(0), [expected], "{kind:?}");
    }
}

/// The setting belongs to the server, and each server has its own.
#[tokio::test]
async fn test_invocations_heartbeat_configuration_is_per_host() {
    let variables = |interval: Option<&str>| {
        let empty = agent_framework_core::Environment::empty();
        interval.map_or(empty.clone(), |text| {
            empty.with("SSE_KEEPALIVE_INTERVAL", text)
        })
    };
    let seconds = |count| Some(Duration::from_secs(count));
    let cases = [
        (None, seconds(15)),
        (Some("0"), None),
        (Some("3"), seconds(3)),
    ];
    for (interval, expected) in cases {
        let config = HostConfig::read(&variables(interval)).unwrap();
        assert_eq!(config.silence, expected);
    }
    for kind in KINDS {
        // Zero means "off", also when the program writes it.
        for (silence, has_comments) in [(Duration::from_millis(10), true), (Duration::ZERO, false)]
        {
            let (agent, gate) = gated();
            let config = HostConfig {
                silence: Some(silence),
                ..local()
            };
            let caller = Setup::new(&agent).with(kind, config);
            let sending = tokio::spawn(async move { caller.say("hello", true).await });
            agent.until_open(1).await;
            tokio::time::sleep(Duration::from_millis(50)).await;
            gate.add_permits(1);
            let reply = in_time(sending).await.unwrap();
            assert!(is_complete(&reply));
            let comments = reply.body.lines().filter(|line| line.starts_with(':'));
            assert_eq!(comments.count() > 0, has_comments, "{kind:?} {silence:?}");
        }
    }
}

#[tokio::test]
async fn test_shutdown_handlers_chain_after_on_shutdown_on_every_host() {
    for kind in KINDS {
        let calls: Arc<Mutex<Vec<&str>>> = Arc::default();
        let agent = ActingAgent::saying("ok");
        let server = FoundryServer::from(local());
        let server = match kind {
            Kind::Agent => server.with(InvocationsHost::new(AgentSource::new(agent).unwrap())),
            Kind::Workflow => server.with(workflow_host(&States::default(), &agent)),
        };
        let server =
            ["on_shutdown", "first", "second"]
                .into_iter()
                .fold(server.unwrap(), |server, name| {
                    let calls = Arc::clone(&calls);
                    server.on_shutdown(move || async move {
                        calls.lock().unwrap().push(name);
                        Ok(())
                    })
                });
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let stop = StopToken::new();
        stop.stop("the container ends");
        in_time(server.serve(listener, &stop)).await.unwrap();
        let calls = calls.lock().unwrap().clone();
        assert_eq!(calls, ["on_shutdown", "first", "second"], "{kind:?}");
    }
}

#[test]
fn test_invocations_shutdown_wait_reaches_the_sdk_only_when_supplied() {
    let name = "AGENTSERVER_GRACEFUL_SHUTDOWN_TIMEOUT_SECONDS";
    let empty = agent_framework_core::Environment::empty();
    let usual = HostConfig::read(&empty).unwrap();
    assert_eq!(usual.shutdown_timeout, Duration::from_secs(30));
    let given = HostConfig::read(&empty.with(name, "7")).unwrap();
    let host = || InvocationsHost::new(AgentSource::new(ActingAgent::saying("ok")).unwrap());
    let server = FoundryServer::from(given).with(host()).unwrap();
    assert_eq!(
        server.config().now().shutdown_timeout,
        Duration::from_secs(7)
    );
    let server = FoundryServer::from(usual).with(host()).unwrap();
    assert_eq!(
        server.config().now().shutdown_timeout,
        Duration::from_secs(30)
    );
}

#[tokio::test]
async fn test_workflow_hosts_keep_superseded_state_by_default() {
    // The turn before the last one always stays.
    for (deletes_old, kept) in [(None, 3), (Some(true), 2)] {
        let (states, agent) = (States::default(), ActingAgent::saying("ok"));
        let mut host = workflow_host(&states, &agent);
        if let Some(is_on) = deletes_old {
            host = host.delete_old(is_on);
        }
        let caller = Caller::local(host);
        for call in ["call-1", "call-2", "call-3"] {
            let caller = caller.with_header("x-agent-foundry-call-id", call);
            assert!(is_complete(&caller.say("hello", false).await));
        }
        assert_eq!(states.find("response-").await.len(), kept);
    }
}

#[test]
fn test_workflow_hosts_reject_an_invalid_stored_output_limit() {
    let host = workflow_host(&States::default(), &ActingAgent::saying("ok"));
    let error = FoundryServer::from(local()).with(host.stored_output(0));
    let error = error.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    assert!(error.message().contains("stored_output"), "{error}");
}

#[tokio::test]
async fn test_every_host_rejects_a_second_request_for_a_busy_key_at_once() {
    for kind in KINDS {
        for is_stream in [false, true] {
            let (agent, gate) = gated();
            let caller = Setup::new(&agent).caller(kind);
            let first = {
                let caller = caller.clone();
                tokio::spawn(async move { caller.say("first", false).await })
            };
            agent.until_open(1).await;
            caller.say("second", is_stream).await.assert_locked();
            assert_eq!(agent.inputs(), [["first"]]);
            gate.add_permits(1);
            assert!(is_complete(&in_time(first).await.unwrap()));
            // The key is free again, so the caller can send the refused request again.
            assert!(is_complete(&caller.say("second", is_stream).await));
            assert_eq!(agent.requests().len(), 2);
        }
    }
}

#[tokio::test]
async fn test_every_host_frees_the_key_after_a_failed_turn() {
    for kind in KINDS {
        let error = Error::new(ErrorKind::Agent, SECRET);
        let agent = ActingAgent::new(Act::Break(Vec::new(), error)).then(Act::say("ok"));
        let caller = Setup::new(&agent).caller(kind);
        let failed = caller.say("fail", false).await;
        assert!(!is_complete(&failed));
        assert!(!failed.body.contains(SECRET));
        // A failed turn blocks a workflow, but it never leaves the key busy.
        let next = caller.say("second", false).await;
        assert_ne!(next.status, 400);
        assert_eq!(is_complete(&next), kind == Kind::Agent, "{next:?}");
    }
}

#[tokio::test]
async fn test_every_host_frees_the_key_when_a_streaming_caller_disconnects() {
    for kind in KINDS {
        for has_started in [false, true] {
            let partial = text_updates("msg-1", &["partial"]);
            // Without a first read nothing runs, so the next request is the first run.
            let agent = if has_started {
                ActingAgent::new(Act::Wait(partial)).then(Act::say("ok"))
            } else {
                ActingAgent::saying("ok")
            };
            let caller = Setup::new(&agent).caller(kind);
            let body = json!({"messages": "first", "stream": true});
            let mut reader = Reader::new(caller.open(&body).await);
            if has_started {
                reader.next().await.unwrap();
            }
            drop(reader);
            until(|| agent.open_runs() == 0).await;
            in_time(async {
                // The turn ends in a task of the server, shortly after the caller left.
                while caller.say("second", false).await.status == 400 {
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
            })
            .await;
        }
    }
}

#[tokio::test]
async fn test_every_host_reports_input_that_the_parser_rejects_with_its_reason() {
    for kind in KINDS {
        for is_stream in [false, true] {
            let mut setup = Setup::new(&ActingAgent::saying("unused"));
            setup.parser = |_| Err(InvalidHostedRequest::new("The ticket ID is missing.").into());
            let reply = setup.caller(kind).say("hello", is_stream).await;
            // The parser decides the form of the answer, so a refused request always gets JSON.
            assert_eq!(reply.status, 400);
            reply.assert_failure(400, "invalid_request", "The ticket ID is missing.");
        }
    }
}

const KINDS_OF_ERRORS: [Check; 3] = [
    |_| Err(Error::new(ErrorKind::InvalidValue, SECRET)),
    |_| Err(Error::new(ErrorKind::InvalidType, SECRET)),
    |_| Err(Error::new(ErrorKind::Workflow, SECRET)),
];

#[tokio::test]
async fn test_every_host_hides_an_exception_that_the_parser_raises() {
    for kind in KINDS {
        for parser in KINDS_OF_ERRORS {
            for is_stream in [false, true] {
                let mut setup = Setup::new(&ActingAgent::saying("unused"));
                setup.parser = parser;
                let reply = setup.caller(kind).say("hello", is_stream).await;
                assert!(!reply.body.contains(SECRET));
                assert_eq!(reply.status, 500);
                reply.assert_unprepared();
            }
        }
    }
}

/// The host of an agent asks the parser first, so its answer can be a stream already. The host of a workflow builds the workflow first.
fn factory_status(kind: Kind, is_stream: bool, status: u16) -> u16 {
    if is_stream && kind == Kind::Agent {
        200
    } else {
        status
    }
}

#[tokio::test]
async fn test_every_host_reports_a_request_that_the_factory_rejects_with_its_reason() {
    for kind in KINDS {
        for is_stream in [false, true] {
            let mut setup = Setup::new(&ActingAgent::saying("unused"));
            setup.factory = |_| Err(InvalidHostedRequest::new("This tenant has no agent.").into());
            let reply = setup.caller(kind).say("hello", is_stream).await;
            assert_eq!(reply.status, factory_status(kind, is_stream, 400));
            reply.assert_failure(400, "invalid_request", "This tenant has no agent.");
        }
    }
}

#[tokio::test]
async fn test_every_host_hides_an_exception_that_the_factory_raises() {
    for kind in KINDS {
        for factory in KINDS_OF_ERRORS {
            for is_stream in [false, true] {
                let mut setup = Setup::new(&ActingAgent::saying("unused"));
                setup.factory = factory;
                let reply = setup.caller(kind).say("hello", is_stream).await;
                assert!(!reply.body.contains(SECRET));
                assert_eq!(reply.status, factory_status(kind, is_stream, 500));
                reply.assert_unprepared();
            }
        }
    }
}

#[tokio::test]
async fn test_invocations_hosts_report_a_body_that_is_not_json() {
    let agent = ActingAgent::saying("unused");
    let usual = InvocationsHost::new(AgentSource::new(agent.clone()).unwrap());
    let callers = [
        Caller::local(usual),
        Setup::new(&agent).caller(Kind::Agent),
        Setup::new(&agent).caller(Kind::Workflow),
    ];
    for caller in callers {
        let path = "/invocations?agent_session_id=session";
        let reply = caller.ask("POST", path, r#"{"messages": "hello", "#).await;
        let reply = crate::support::read(reply).await;
        assert_eq!(reply.status, 400);
        let text = "The request body is not valid JSON.";
        reply.assert_failure(400, "invalid_request", text);
    }
    assert_eq!(agent.requests().len(), 0);
}

#[tokio::test]
async fn test_successful_turn_has_no_error_member() {
    for kind in KINDS {
        for is_stream in [false, true] {
            let caller = Setup::new(&ActingAgent::saying("ok")).caller(kind);
            let reply = caller.say("hello", is_stream).await;
            assert!(is_complete(&reply), "{reply:?}");
            assert!(!reply.body.contains("event: error"));
        }
    }
}
