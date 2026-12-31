//! Several agents at the same time in one orchestration.

use agent_framework_core::types::Error;
use agent_framework_core::{BoxFuture, Tool, types::JsonMap};
use agent_framework_durable::DurableRunRequest;
use agent_framework_durable::orchestration::{AgentCall, ask_all};
use agent_framework_durable::worker::{EntityCall, EntityHandler, EntityReply, Fault};
use tokio::sync::Barrier;

use super::*;

/// An agent that cannot end its turn before `others` agents work, too.
fn meets(name: &str, others: &Arc<Barrier>) -> (DurableAgent, FakeClient) {
    let others = Arc::clone(others);
    let meet = Tool::with_schema(
        "meet",
        "",
        json!({"type": "object"}),
        move |_: JsonMap, _| {
            let others = Arc::clone(&others);
            async move {
                others.wait().await;
                "met".to_owned()
            }
        },
    );
    let from = format!("from {name}");
    let rule = move |request: &ChatRequest| -> ChatResponse {
        let last = request.messages.visible().last();
        if results(last).is_empty() {
            answer(vec![FunctionCall::new("call_1", "meet", "{}").into()])
        } else {
            say(from.as_str())
        }
    };
    let model = FakeClient::new(std::iter::repeat_n(Reply::decide(rule), 10));
    let agent = ChatAgent::builder(model.clone())
        .name(name)
        .tools(vec![meet]);
    let agent = DurableAgent::new(Arc::new(agent.build().unwrap())).unwrap();
    (agent, model)
}

/// An agent that refuses each request.
struct Broken;

impl EntityHandler for Broken {
    fn call(&self, _: EntityCall) -> BoxFuture<'_, Result<EntityReply, Fault>> {
        let refused = Error::new(ErrorKind::InvalidValue, "the state is broken");
        Box::pin(std::future::ready(Err(Fault::Failed(refused))))
    }
}

/// Asks these agents with an own session for each, and waits then for the event `go`.
fn code(
    names: &'static [&'static str],
) -> impl Fn(&mut Orchestration<'_, '_>, Value) -> anyhow::Result<Value> {
    move |context, _| {
        let mut calls = Vec::new();
        for name in names {
            let agent = OrchestratedAgent::new(*name)?;
            let session = agent.create_session(context)?;
            let mut request = DurableRunRequest::new("hi", format!("turn of {name}"))?;
            // It has no meaning here, because the caller always waits.
            request.wait_for_response = false;
            calls.push(AgentCall::new(agent, request, session));
        }
        let answers = ask_all(context, &calls)?;
        let texts: Vec<_> = answers.iter().map(|one| one.response.text()).collect();
        let event = context.context.wait_event("go")?;
        Ok(json!([texts, event]))
    }
}

async fn end(hub: &MemoryHub) -> OrchestrationInfo {
    in_time(async {
        loop {
            let state = hub.run(RUN).await.unwrap().unwrap();
            if state.phase.is_final() {
                return state;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
}

#[tokio::test]
async fn the_agents_work_at_the_same_time_and_the_answers_have_the_order_of_the_calls() {
    let together = Arc::new(Barrier::new(3));
    let mut tasks = Tasks::new();
    let mut models = Vec::new();
    for name in ["one", "two", "three"] {
        let (agent, model) = meets(name, &together);
        agent.register(&mut tasks).unwrap();
        models.push(model);
    }
    let all = code(&["one", "two", "three"]);
    tasks.orchestration("all", "", [], all).unwrap();
    let hub = MemoryHub::new();
    hub.start(RunStart::new(RUN, "all", None)).await.unwrap();
    // The event comes before the answers, and the code asks for it after them.
    hub.raise(RUN, "go", Some(json!("event"))).await.unwrap();
    let _worker = Worker::default().start_in_memory(&hub, Arc::new(tasks));
    let state = end(&hub).await;
    assert_eq!(state.phase, RunPhase::Completed, "{:?}", state.failure);
    let texts = ["from one", "from two", "from three"];
    assert_eq!(state.output, Some(json!([texts, "event"])));
    let calls: Vec<_> = models.iter().map(FakeClient::calls).collect();
    assert_eq!(calls, [2, 2, 2]);
}

/// The error comes after the others are done, so the orchestration does not go on while one of them still works.
#[tokio::test]
async fn an_agent_that_refuses_does_not_hide_the_work_of_the_others() {
    let together = Arc::new(Barrier::new(1));
    let mut tasks = Tasks::new();
    let (agent, model) = meets("one", &together);
    agent.register(&mut tasks).unwrap();
    tasks.entity("dafx-broken", Broken).unwrap();
    let both = |context: &mut Orchestration<'_, '_>, input: Value| {
        let failed = code(&["broken", "one"])(context, input);
        let error = failed.unwrap_err();
        // An orchestration can go on after the failure of a step, and not after another error.
        if durabletask::local_host::entity_call_failure(&error).is_none() {
            return Err(error);
        }
        Ok(json!("went on"))
    };
    tasks.orchestration("all", "", [], both).unwrap();
    let hub = MemoryHub::new();
    hub.start(RunStart::new(RUN, "all", None)).await.unwrap();
    let _worker = Worker::default().start_in_memory(&hub, Arc::new(tasks));
    let state = end(&hub).await;
    assert_eq!(state.output, Some(json!("went on")), "{:?}", state.failure);
    assert_eq!(model.calls(), 2);
}

/// Two questions in one conversation wait for each other.
#[tokio::test]
async fn two_calls_for_one_session_run_in_their_order() {
    let mut tasks = Tasks::new();
    let count = |request: &ChatRequest| say(request.messages.visible().count().to_string());
    let model = FakeClient::new(std::iter::repeat_n(Reply::decide(count), 2));
    let agent = ChatAgent::builder(model).name("one").build().unwrap();
    let agent = DurableAgent::new(Arc::new(agent)).unwrap();
    agent.register(&mut tasks).unwrap();
    let twice = |context: &mut Orchestration<'_, '_>, _: Value| {
        let agent = OrchestratedAgent::new("one")?;
        let session = agent.create_session(context)?;
        let call = |id: &str| {
            let request = DurableRunRequest::new("hi", id)?;
            anyhow::Ok(AgentCall::new(agent.clone(), request, session.clone()))
        };
        let answers = ask_all(context, &[call("a")?, call("b")?])?;
        assert_eq!(ask_all(context, &[])?.len(), 0);
        let texts: Vec<_> = answers.iter().map(|one| one.response.text()).collect();
        Ok(json!(texts))
    };
    tasks.orchestration("all", "", [], twice).unwrap();
    let hub = MemoryHub::new();
    hub.start(RunStart::new(RUN, "all", None)).await.unwrap();
    let _worker = Worker::default().start_in_memory(&hub, Arc::new(tasks));
    assert_eq!(end(&hub).await.output, Some(json!(["1", "3"])));
}
