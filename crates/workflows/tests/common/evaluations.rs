//! Agents, events and an evaluator for the tests with workflows.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use agent_framework_core::types::{AgentResponse, Message, Result};
use agent_framework_core::{
    Agent, AgentInfo, AgentStream, BoxFuture, ResponseStream, RunRequest, Tool,
};
use agent_framework_evaluation::{
    EvalContext, EvalItem, EvalItemResult, EvalResults, Evaluator, ItemStatus,
};
use agent_framework_workflows::{
    AgentExecutorResponse, DataValue, Workflow, WorkflowBuilder, WorkflowData, WorkflowEvent,
};

/// An agent that always says the same.
pub struct Speaker {
    info: AgentInfo,
    text: &'static str,
    tools: Vec<Tool>,
    pub runs: AtomicUsize,
}

impl Speaker {
    pub fn new(name: &str, text: &'static str, tools: Vec<Tool>) -> Arc<Self> {
        let info = AgentInfo {
            id: name.into(),
            name: Some(name.into()),
            ..AgentInfo::default()
        };
        Arc::new(Self {
            info,
            text,
            tools,
            runs: AtomicUsize::new(0),
        })
    }
}

impl Agent for Speaker {
    fn info(&self) -> &AgentInfo {
        &self.info
    }

    fn tools(&self) -> Vec<Tool> {
        self.tools.clone()
    }

    fn respond(&self, _: RunRequest) -> AgentStream {
        self.runs.fetch_add(1, Ordering::SeqCst);
        let answer = AgentResponse::new(vec![Message::assistant(self.text)]);
        ResponseStream::generate(async move |_| Ok(answer))
    }
}

/// A workflow with these agents, one after another.
pub fn chain(agents: &[&Arc<Speaker>]) -> Workflow {
    let mut build = WorkflowBuilder::new(agents[0]);
    for pair in agents.windows(2) {
        build = build.edge(pair[0], pair[1]);
    }
    build.build().unwrap()
}

pub fn invoked(id: &str, data: impl WorkflowData) -> WorkflowEvent {
    WorkflowEvent::ExecutorInvoked {
        executor_id: id.into(),
        data: DataValue::new(data),
    }
}

pub fn completed(id: &str, data: Vec<DataValue>) -> WorkflowEvent {
    WorkflowEvent::ExecutorCompleted {
        executor_id: id.into(),
        data,
    }
}

pub fn output(data: impl WorkflowData) -> WorkflowEvent {
    WorkflowEvent::Output {
        executor_id: "end".into(),
        data: DataValue::new(data),
    }
}

/// What an agent sends: its answer after these messages of a person.
pub fn done(id: &str, answer: Vec<Message>, asked: &[&str]) -> Vec<DataValue> {
    let mut full_conversation: Vec<_> = asked.iter().map(|text| Message::user(*text)).collect();
    if !asked.is_empty() {
        full_conversation.extend(answer.iter().cloned());
    }
    vec![DataValue::new(AgentExecutorResponse {
        executor_id: id.to_owned(),
        agent_response: AgentResponse::new(answer),
        full_conversation,
    })]
}

/// Lets each item pass, and remembers the names of the runs and their items.
#[derive(Clone, Default)]
pub struct Recorder(Arc<Mutex<Vec<Recorded>>>);

/// The name of a run and its items.
pub type Recorded = (String, Vec<EvalItem>);

impl Recorder {
    pub fn runs(&self) -> Vec<Recorded> {
        self.0.lock().unwrap().clone()
    }
}

impl Evaluator for Recorder {
    fn name(&self) -> &'static str {
        "recorder"
    }

    fn evaluate<'a>(
        &'a self,
        items: &'a [EvalItem],
        context: &'a EvalContext,
    ) -> BoxFuture<'a, Result<EvalResults>> {
        let run = (context.name.clone(), items.to_vec());
        self.0.lock().unwrap().push(run);
        let passed = |place: usize| EvalItemResult::new(place.to_string(), ItemStatus::PASS);
        let results = (0..items.len()).map(passed).collect();
        Box::pin(async move { Ok(EvalResults::from_items("recorder", results)) })
    }
}
