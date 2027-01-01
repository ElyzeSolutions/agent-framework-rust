//! Evaluations: stop, drop, problems of the service, hostile answers, and what the log and `Debug` show.

use std::sync::Arc;
use std::time::Duration;

use agent_framework_agent::ChatAgent;
use agent_framework_core::StopToken;
use agent_framework_core::telemetry::FreshProcess;
use agent_framework_core::types::{Content, ErrorKind, Message, Role};
use agent_framework_evaluation::{EvalContext, EvalItem, Evaluator as _, Gate, RunStatus};
use agent_framework_foundry::{FoundryEvals, FoundryProject};
use agent_framework_testkit::{FakeClient, Logs, say};
use agent_framework_transport::{
    Body, BoxFuture, Transport, TransportError, TransportRequest, TransportResponse,
};
use agent_framework_workflows::evaluation::WorkflowEvaluation;
use agent_framework_workflows::{AgentExecutor, WorkflowBuilder};
use http::{HeaderMap, StatusCode};
use serde_json::{Value, json};
use tokio::time::timeout;

use crate::foundry::{ENDPOINT, Tokens};
use crate::requests::run;
use crate::runs::{Runs, asked, completed, converted, evaluate, item, results_of};

fn running() -> Value {
    json!({"status": "in_progress"})
}

#[test]
fn a_stop_before_the_start_sends_nothing() {
    let runs = Runs::good();
    let evals = runs.evals().build().unwrap();
    let stop = StopToken::new();
    stop.stop("enough");
    let context = EvalContext::default().with_stop(&stop);
    let error = run(evals.evaluate(&[item()], &context)).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Cancelled);
    assert_eq!(runs.requests().len(), 0);
}

#[test]
fn a_stop_ends_the_wait_for_a_run() {
    let runs = Runs::new([running()], []);
    let evals = runs.evals().poll_interval(Duration::from_secs(60));
    let evals = evals.build().unwrap();
    let stop = StopToken::new();
    let context = EvalContext::default().with_stop(&stop);
    let items = [item()];
    let error = run(async {
        let wait = async {
            tokio::time::sleep(Duration::from_millis(30)).await;
            stop.stop("enough");
        };
        let (results, ()) = tokio::join!(evals.evaluate(&items, &context), wait);
        results.unwrap_err()
    });
    assert_eq!(error.kind(), ErrorKind::Cancelled);
    assert!(error.message().contains("enough"));
}

#[test]
fn a_dropped_evaluation_asks_no_more() {
    let runs = Runs::new([running()], []);
    let evals = runs.evals().build().unwrap();
    run(async {
        let items = [item()];
        let context = EvalContext::default();
        let evaluation = evals.evaluate(&items, &context);
        let end = timeout(Duration::from_millis(30), evaluation).await;
        assert!(end.is_err());
        let asked = runs.requests().len();
        tokio::time::sleep(Duration::from_millis(30)).await;
        assert_eq!(runs.requests().len(), asked);
    });
}

#[test]
fn two_evaluations_at_the_same_time_do_not_mix() {
    let (one, two) = (Runs::good(), Runs::new([running(), completed(7)], []));
    let both = (one.evals().build().unwrap(), two.evals().build().unwrap());
    let context = EvalContext::default();
    let (first, second) = ([asked("One?", "1")], [asked("Two?", "2")]);
    let results = run(async {
        tokio::join!(
            both.0.evaluate(&first, &context),
            both.1.evaluate(&second, &context),
            // The same object again.
            both.1.evaluate(&second, &context),
        )
    });
    assert_eq!(results.0.unwrap().passed(), 1);
    assert_eq!(results.1.unwrap().passed(), 7);
    assert_eq!(results.2.unwrap().passed(), 7);
    assert_eq!(one.rows()[0]["query"], "One?");
}

#[test]
fn a_short_problem_does_not_end_a_run() {
    for status in [StatusCode::BAD_GATEWAY, StatusCode::TOO_MANY_REQUESTS] {
        let runs = Runs::good().fail_first(status).fail_first(status);
        let results = evaluate(&runs.evals().build().unwrap(), &[item()]).unwrap();
        assert!(results.all_passed());
        // One definition, one run, three questions for the run, and the items.
        assert_eq!(runs.requests().len(), 6);
    }
}

#[test]
fn a_problem_that_stays_ends_the_run() {
    let runs = Runs::good();
    let runs = (0..9).fold(runs, |runs, _| runs.fail_first(StatusCode::BAD_GATEWAY));
    assert!(evaluate(&runs.evals().build().unwrap(), &[item()]).is_err());
    assert_eq!(runs.requests().len(), 5);
    let runs = Runs::good().fail_first(StatusCode::FORBIDDEN);
    let error = evaluate(&runs.evals().build().unwrap(), &[item()]).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Integration);
    assert_eq!(runs.requests().len(), 3);
}

/// Answers the first two questions and then never.
#[derive(Clone)]
struct Silent(Runs);

impl Transport for Silent {
    fn send(
        &self,
        request: TransportRequest,
    ) -> BoxFuture<'_, Result<TransportResponse, TransportError>> {
        if self.0.requests().len() < 2 {
            return self.0.send(request);
        }
        Box::pin(std::future::pending())
    }
}

#[test]
fn a_service_that_does_not_answer_holds_the_program_only_for_the_limit() {
    let project = FoundryProject::from_transport(Silent(Runs::good()));
    let evals = FoundryEvals::builder().project(project).model("gpt-4o");
    let evals = evals.poll_interval(Duration::from_millis(1));
    let evals = evals.timeout(Duration::from_millis(40)).build().unwrap();
    let results = evaluate(&evals, &[item()]).unwrap();
    assert_eq!(results.status, RunStatus::TIMEOUT);
    assert_eq!(results.run_id, "run_1");
}

#[test]
fn pages_without_an_end_are_read_once() {
    let page = |cursor: Value| json!({"has_more": true, "last_id": cursor, "data": [{"id": "", "status": "pass"}]});
    // The same place again, two places in turns, and no place at all.
    let turns = [page("a".into()), page("b".into())];
    for pages in [
        vec![page("a".into()); 9],
        turns.iter().cycle().take(9).cloned().collect(),
        vec![page(Value::Null); 9],
    ] {
        let runs = Runs::new([completed(1)], pages);
        let results = evaluate(&runs.evals().build().unwrap(), &[item()]).unwrap();
        assert!(results.error.is_some());
        assert!(results.items.len() <= 3, "{}", results.items.len());
        assert!(results.all_passed());
    }
}

/// The service always has a new place for the next page.
#[test]
fn the_number_of_pages_has_a_limit() {
    let page = |place: u32| json!({"has_more": true, "last_id": place.to_string(), "data": [{"id": "", "status": "pass"}]});
    let runs = Runs::new([completed(1)], (0..1200).map(page));
    let results = evaluate(&runs.evals().build().unwrap(), &[item()]).unwrap();
    assert_eq!(results.items.len(), 1000);
    let error = results.error.unwrap();
    assert!(error.contains("more pages than the limit"), "{error}");
}

#[test]
fn an_id_of_the_service_cannot_change_the_path() {
    let page = json!({"has_more": true, "last_id": "../x?y=1&z#", "data": []});
    let runs = Runs::new([completed(1)], [page]);
    evaluate(&runs.evals().build().unwrap(), &[item()]).unwrap();
    let path = runs.requests().pop().unwrap().path;
    let query = path.split_once('?').unwrap().1;
    assert_eq!(query, "after=..%2Fx%3Fy%3D1%26z%23");
}

#[test]
fn an_answer_with_wrong_types_is_no_crash() {
    let results = results_of(json!([
        null,
        3,
        {"id": 1, "status": [], "results": {}, "sample": "x", "datasource_item": 3},
        {"results": [null, {"name": 1, "score": "5", "passed": "yes", "sample": []}]},
        {"sample": {"usage": {"total_tokens": -5}, "input": "x", "output": [1], "error": 4}},
    ]));
    assert_eq!(results.items.len(), 5);
    let score = &results.items[3].scores[1];
    assert_eq!((&*score.name, score.passed), ("unknown", None));
    // An evaluator without a number does not pass a gate for a number.
    assert!(score.score.is_nan());
    assert!(results.ensure(&Gate::score(0.0)).is_err());
}

#[test]
fn a_definition_without_an_id_is_an_error() {
    #[derive(Clone)]
    struct Nameless;
    impl Transport for Nameless {
        fn send(
            &self,
            _request: TransportRequest,
        ) -> BoxFuture<'_, Result<TransportResponse, TransportError>> {
            let body = Body::full("{}");
            let answer = TransportResponse::new(StatusCode::OK, HeaderMap::new(), body);
            Box::pin(async move { Ok(answer) })
        }
    }
    let evals = FoundryEvals::builder().project(FoundryProject::from_transport(Nameless));
    let error = evaluate(&evals.model("m").build().unwrap(), &[item()]).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::IntegrationInvalidResponse);
}

#[test]
fn a_run_needs_an_item() {
    let runs = Runs::good();
    let error = evaluate(&runs.evals().build().unwrap(), &[]).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    assert_eq!(runs.requests().len(), 0);
}

#[test]
fn arguments_that_are_no_json_are_marked() {
    let call = Content::function_call("c1", "find", "{broken".to_owned());
    let found = converted(vec![Message::new(Role::ASSISTANT, vec![call])]);
    let expected = json!({"_raw_arguments": "[unparseable]"});
    assert_eq!(found[0]["content"][0]["arguments"], expected);
}

#[test]
fn the_split_of_an_item_goes_before_the_one_of_the_evaluator() {
    let messages = || {
        vec![
            Message::user("One?"),
            Message::assistant("1"),
            Message::user("Two?"),
            Message::assistant("2"),
        ]
    };
    let runs = Runs::good();
    let evals = runs.evals().split(|_: &[Message]| 1).build().unwrap();
    let own = EvalItem::new(messages()).with_split(|_: &[Message]| 3);
    evaluate(&evals, &[EvalItem::new(messages()), own]).unwrap();
    let rows = runs.rows();
    let questions: Vec<_> = rows.iter().map(|row| &row["query"]).collect();
    assert_eq!(questions, ["One?", "One? Two?"]);
}

#[test]
fn the_texts_of_an_item_are_never_in_the_log_or_in_debug() {
    let logs = Logs::start();
    let runs = Runs::new(
        [running(), completed(1)],
        [json!({"data": "private-answer"})],
    );
    let evals = runs.evals().evaluator("similarity").build().unwrap();
    let file = Content::uri("https://example.com/private-file", Some("text/plain")).unwrap();
    let question = Message::new(Role::USER, vec![Content::text("private-question"), file]);
    let items = [EvalItem::new(vec![
        question,
        Message::assistant("private-text"),
    ])];
    evaluate(&evals, &items).unwrap();
    let texts = logs.texts();
    assert_ne!(texts.len(), 0);
    let shown = format!("{texts:?} {evals:?}");
    assert!(!shown.contains("private"), "{shown}");
}

#[test]
fn a_run_counts_as_used_at_its_first_poll() {
    let process = FreshProcess::start();
    let runs = Runs::good();
    let service = runs.clone();
    let project = FoundryProject::builder().endpoint(ENDPOINT);
    let project = project.credential(Tokens::default());
    let project = project
        .connect_with(move |_| Ok(service.clone()))
        .build()
        .unwrap();
    let evals = FoundryEvals::builder().project(project).model("m");
    let evals = evals.build().unwrap();
    let (items, context) = ([item()], EvalContext::default());
    let evaluation = evals.evaluate(&items, &context);
    assert_eq!(process.token(), None);
    run(evaluation).unwrap();
    assert_eq!(process.token().as_deref(), Some("v1.10000000000000"));
}

#[test]
fn the_agents_of_a_workflow_and_its_output_get_a_run_each() {
    let agent = |id: &str, text: &str| {
        let agent = ChatAgent::builder(FakeClient::new([say(text)])).name(id);
        let agent = AgentExecutor::new(Arc::new(agent.build().unwrap())).id(id);
        agent.build().unwrap()
    };
    let (planner, writer) = (agent("planner", "A plan"), agent("writer", "A trip"));
    let workflow = WorkflowBuilder::new(&planner).edge(&planner, &writer);
    let workflow = workflow.build().unwrap();
    let runs = Runs::good();
    let evals = runs.evals().evaluator("relevance").build().unwrap();
    let evaluation = WorkflowEvaluation::new(&workflow, ["Plan a trip"]).evaluator(evals);
    let results = run(evaluation.run()).unwrap();
    assert_eq!((results.len(), results[0].passed()), (1, 1));
    let agents: Vec<_> = results[0].sub_results.keys().collect();
    assert_eq!(agents, ["planner", "writer"]);
    let requests = runs.requests();
    let starts = requests.iter().filter(|it| it.path.ends_with("runs"));
    let answers = starts.map(|it| {
        let body: Value = serde_json::from_slice(&it.body).unwrap();
        body["data_source"]["source"]["content"][0]["item"]["response"].clone()
    });
    assert_eq!(answers.collect::<Vec<_>>(), ["A plan", "A trip", "A trip"]);
}

/// The largest 32 bit number would be a wrong score. A part without a weight does not count at all.
#[test]
fn a_score_that_is_too_large_is_none() {
    let part = |score: Value, weight: Value| json!({"id": "a", "score": score, "applicable": true, "weight": weight});
    let parts = [part(json!(1e300), json!(2.5)), part(json!(3), json!(-1e10))];
    let sample = json!({"properties": {"rubric_scores": parts}});
    let score = json!({"name": "my-rubric", "score": 0.5, "passed": true, "sample": sample});
    let mut results = results_of(json!([{"id": "1", "status": "pass", "results": [score]}]));
    let found = results.items.remove(0).scores.remove(0).dimensions;
    assert_eq!(found.len(), 1);
    assert_eq!((found[0].score, found[0].weight), (None, 2));
}

/// Gives the run and its first page, and then refuses each request.
#[derive(Clone)]
struct NoMorePages(Runs, &'static str);

impl Transport for NoMorePages {
    fn send(
        &self,
        request: TransportRequest,
    ) -> BoxFuture<'_, Result<TransportResponse, TransportError>> {
        if !request.path.contains("after=") {
            return self.0.send(request);
        }
        let status = StatusCode::FORBIDDEN;
        let status = if self.1.is_empty() {
            status
        } else {
            StatusCode::OK
        };
        let body = Body::full(self.1);
        Box::pin(async move { Ok(TransportResponse::new(status, HeaderMap::new(), body)) })
    }
}

/// The run is complete and paid. A page that does not come must not lose the others.
#[test]
fn a_page_that_fails_keeps_the_results_so_far() {
    for answer in ["", "<html>"] {
        let page =
            json!({"has_more": true, "last_id": "a", "data": [{"id": "a", "status": "pass"}]});
        let runs = NoMorePages(Runs::new([completed(1)], [page]), answer);
        let evals = FoundryEvals::builder().project(FoundryProject::from_transport(runs));
        let evals = evals
            .model("gpt-4o")
            .poll_interval(Duration::from_millis(1));
        let results = evaluate(&evals.build().unwrap(), &[item()]).unwrap();
        assert_eq!(results.status, RunStatus::COMPLETED);
        assert_eq!(results.items.len(), 1);
        assert_eq!(results.passed(), 1);
        let error = results.error.unwrap();
        assert!(error.contains("results of all items"), "{error}");
    }
}

/// A long pause between two questions does not make the limit longer.
#[test]
fn the_limit_counts_also_for_a_question_that_waits() {
    let project = FoundryProject::from_transport(Silent(Runs::good()));
    let evals = FoundryEvals::builder().project(project).model("gpt-4o");
    let evals = evals.poll_interval(Duration::from_secs(600));
    let evals = evals.timeout(Duration::from_millis(40)).build().unwrap();
    let results = evaluate(&evals, &[item()]).unwrap();
    assert_eq!(results.status, RunStatus::TIMEOUT);
}

/// The pause takes all of the time. No question follows it.
#[test]
fn no_question_comes_after_the_limit() {
    let runs = Runs::new([running(), completed(1)], []);
    let evals = runs.evals().poll_interval(Duration::from_secs(600));
    let evals = evals.timeout(Duration::from_millis(40)).build().unwrap();
    let results = evaluate(&evals, &[item()]).unwrap();
    assert_eq!(results.status, RunStatus::TIMEOUT);
    assert_eq!(runs.requests().len(), 3);
}
