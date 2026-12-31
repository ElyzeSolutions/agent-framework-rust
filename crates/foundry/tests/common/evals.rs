//! A project that runs evaluations without a model.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use agent_framework_core::Tool;
use agent_framework_core::types::{Message, Result};
use agent_framework_evaluation::{EvalContext, EvalItem, EvalResults, Evaluator};
use agent_framework_foundry::evals::EvaluatorSpec;
use agent_framework_foundry::{FoundryEvals, FoundryEvalsBuilder, FoundryProject};
use agent_framework_transport::{
    Body, BoxFuture, Transport, TransportError, TransportRequest, TransportResponse,
};
use http::{HeaderMap, Method, StatusCode};
use serde_json::{Value, json};

use crate::requests::run;

/// Makes the definition `eval_1` and the run `run_1`, and gives these answers for the run and for its pages. The last answer for the run
/// comes again and again.
#[derive(Clone)]
pub struct Runs {
    seen: Arc<Mutex<Vec<TransportRequest>>>,
    states: Arc<Mutex<VecDeque<(StatusCode, Value)>>>,
    pages: Arc<Mutex<VecDeque<Value>>>,
}

impl Runs {
    pub fn new(
        states: impl IntoIterator<Item = Value>,
        pages: impl IntoIterator<Item = Value>,
    ) -> Self {
        let states = states.into_iter().map(|state| (StatusCode::OK, state));
        Self {
            seen: Arc::default(),
            states: Arc::new(Mutex::new(states.collect())),
            pages: Arc::new(Mutex::new(pages.into_iter().collect())),
        }
    }

    /// A run that is complete at once, with one good item and no details.
    pub fn good() -> Self {
        Self::new([completed(1)], [])
    }

    /// This status comes before the answers for the run.
    pub fn fail_first(self, status: StatusCode) -> Self {
        self.states.lock().unwrap().push_front((status, json!({})));
        self
    }

    pub fn project(&self) -> FoundryProject {
        FoundryProject::from_transport(self.clone())
    }

    /// Evaluators with the model `gpt-4o` and without a long wait.
    pub fn evals(&self) -> FoundryEvalsBuilder {
        FoundryEvals::builder()
            .project(self.project())
            .model("gpt-4o")
            .poll_interval(Duration::from_millis(1))
    }

    pub fn requests(&self) -> Vec<TransportRequest> {
        self.seen.lock().unwrap().clone()
    }

    fn body(&self, end: &str, place: usize) -> Value {
        let requests = self.requests();
        let mut made = requests
            .iter()
            .filter(|it| it.method == Method::POST && it.path.ends_with(end));
        serde_json::from_slice(&made.nth(place).unwrap().body).unwrap()
    }

    /// The body of the first definition.
    pub fn definition(&self) -> Value {
        self.body("evals", 0)
    }

    /// The names of the evaluators in the definition with this number.
    pub fn names(&self, place: usize) -> Vec<String> {
        let criteria = self.body("evals", place)["testing_criteria"].take();
        let names = criteria.as_array().unwrap().iter();
        let names = names.map(|it| it["evaluator_name"].as_str().unwrap().to_owned());
        names.collect()
    }

    /// The data of the first run.
    pub fn source(&self) -> Value {
        self.body("runs", 0)["data_source"].take()
    }

    /// The items of the first run.
    pub fn rows(&self) -> Vec<Value> {
        let rows = self.source()["source"]["content"].take();
        let rows = rows.as_array().unwrap().iter();
        rows.map(|row| row["item"].clone()).collect()
    }
}

impl Transport for Runs {
    fn send(
        &self,
        request: TransportRequest,
    ) -> BoxFuture<'_, Result<TransportResponse, TransportError>> {
        let is_start = request.method == Method::POST;
        let (status, answer) = if is_start && request.path.ends_with("evals") {
            (StatusCode::CREATED, json!({"id": "eval_1"}))
        } else if is_start {
            (StatusCode::CREATED, json!({"id": "run_1"}))
        } else if request.path.contains("output_items") {
            let page = self.pages.lock().unwrap().pop_front();
            (StatusCode::OK, page.unwrap_or_else(|| json!({"data": []})))
        } else {
            let mut states = self.states.lock().unwrap();
            let state = states.front().cloned().unwrap();
            if states.len() > 1 {
                states.pop_front();
            }
            state
        };
        self.seen.lock().unwrap().push(request);
        let body = Body::full(answer.to_string());
        Box::pin(async move { Ok(TransportResponse::new(status, HeaderMap::new(), body)) })
    }
}

/// A complete run in which this many items passed.
pub fn completed(passed: u64) -> Value {
    let counts = json!({"passed": passed, "failed": 0, "errored": 0, "total": passed});
    json!({"status": "completed", "result_counts": counts, "report_url": "https://ai.azure.com/run_1"})
}

/// A question with its answer.
pub fn asked(question: &str, answer: &str) -> EvalItem {
    EvalItem::new(vec![Message::user(question), Message::assistant(answer)])
}

pub fn item() -> EvalItem {
    asked("Hi", "Hello")
}

pub fn tool(name: &str) -> Tool {
    let schema = json!({"type": "object", "properties": {"city": {"type": "string"}}});
    Tool::declaration(name, format!("{name} tool"), schema)
}

pub fn evaluate(evals: &FoundryEvals, items: &[EvalItem]) -> Result<EvalResults> {
    run(evals.evaluate(items, &EvalContext::default()))
}

/// What the service gets for these evaluators and this item.
pub fn criteria_for(evaluators: Vec<EvaluatorSpec>, item: EvalItem) -> Vec<Value> {
    let runs = Runs::good();
    let evals = runs.evals().evaluators(evaluators).build().unwrap();
    evaluate(&evals, &[item]).unwrap();
    crate::requests::list(&runs.definition()["testing_criteria"])
}

/// The messages of a question in the form of the service.
pub fn converted(messages: Vec<Message>) -> Vec<Value> {
    let runs = Runs::good();
    let evals = runs.evals().split(|all: &[Message]| all.len()).build();
    evaluate(&evals.unwrap(), &[EvalItem::new(messages)]).unwrap();
    crate::requests::list(&runs.rows()[0]["query_messages"])
}

/// The results of a run whose items are these ones.
pub fn results_of(items: Value) -> EvalResults {
    let runs = Runs::new([completed(1)], [json!({ "data": items })]);
    evaluate(&runs.evals().build().unwrap(), &[item()]).unwrap()
}
