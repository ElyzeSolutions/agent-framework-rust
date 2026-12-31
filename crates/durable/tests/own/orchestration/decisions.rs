//! Which decision counts, and what happens without one.

use agent_framework_durable::RemoteAgent;
use agent_framework_durable::orchestration::AfterWait;
use agent_framework_durable::{AgentSessionId, DurableClient};

use super::*;

const DAY: Duration = Duration::from_hours(24);

#[tokio::test]
async fn a_person_decides_after_a_month_and_the_worker_changed_in_between() {
    let decisions = Decisions {
        wait: DAY * 60,
        ..Decisions::default()
    };
    let mut desk = Desk::open(1, decisions).await;
    let request = desk.request(0).await;
    assert_eq!(request.tool, "send");
    assert_ne!(request.content_id, "");
    assert_eq!(request.kind, "function_approval_request");
    desk.restart();
    desk.clock.advance(DAY * 30);
    desk.restart();
    desk.decide(&Decision::approval(request.request_id, true))
        .await;
    assert_eq!(desk.end().await, json!(["answered", "done: sent"]));
    assert_eq!(desk.sent(), [json!({"to": "person 0"})]);
    assert_eq!(desk.model.calls(), 2);
}

#[tokio::test]
async fn a_no_with_a_reason_goes_to_the_agent_and_the_tool_does_not_run() {
    let desk = Desk::open(1, Decisions::default()).await;
    let request = desk.request(0).await;
    let decision = Decision {
        reason: Some("the wrong person".to_owned()),
        ..Decision::approval(request.request_id, false)
    };
    desk.decide(&decision).await;
    let end = desk.end().await;
    assert_eq!(end[0], "answered");
    assert_eq!(desk.sent(), Vec::<Value>::new());
}

/// None of them may run the tool, and none of them may end the run. The last decision shows it: a yes and a no have other ends.
#[tokio::test]
async fn what_is_no_decision_about_the_open_request_does_not_count() {
    for is_allowed in [true, false] {
        let desk = Desk::open(1, Decisions::default()).await;
        let request = desk.request(0).await;
        let id = request.request_id.as_str();
        let about = |arguments: Value, is_allowed: bool| Decision {
            arguments: Some(arguments),
            ..Decision::approval(id, is_allowed)
        };
        for event in [
            json!(null),
            json!("yes"),
            json!({"approved": true}),
            json!({"decision_id": "d", "request_id": 7, "approved": true}),
            json!({"decision_id": "d", "request_id": id, "approved": "true"}),
            json!(Decision::approval("another", true)),
            json!(Decision::approval(request.content_id.as_str(), true)),
            json!(about(json!({"to": "another person"}), !is_allowed)),
            // The person saw a call without arguments.
            json!(about(Value::Null, !is_allowed)),
        ] {
            desk.raise(DECISION, event).await;
        }
        desk.raise("other", json!(Decision::approval(id, !is_allowed)))
            .await;
        desk.decide(&about(json!({"to": "person 0"}), is_allowed))
            .await;
        assert_eq!(desk.end().await[0], "answered");
        assert_eq!(desk.sent().len(), usize::from(is_allowed));
    }
}

/// A `null` is an answer. A field that is not there is none.
#[test]
fn a_null_stays_in_the_json_of_a_decision() {
    let decision = Decision {
        arguments: Some(Value::Null),
        ..Decision::answer("turn-1/call_0", Value::Null)
    };
    let sent = json!(decision);
    assert_eq!(sent.get("answer"), Some(&Value::Null));
    assert_eq!(Decision::deserialize(sent).unwrap(), decision);
    let without = Decision::approval("turn-1/call_0", true);
    let sent = json!(without);
    assert_eq!((sent.get("answer"), sent.get("arguments")), (None, None));
    assert_eq!(Decision::deserialize(sent).unwrap(), without);
}

/// The tool is a question to a person, for example for an optional date.
#[tokio::test]
async fn a_person_can_answer_a_question_with_null() {
    let schema = json!({"type": "object", "properties": {"to": {"type": "string"}}});
    let question = Tool::declaration("send", "", schema);
    let desk = Desk::with(model(1), question, Arc::default(), Decisions::default()).await;
    let request = desk.request(0).await;
    assert_eq!(request.kind, "function_call");
    // This one has no answer, so the question stays open.
    desk.decide(&Decision::approval(request.request_id.as_str(), true))
        .await;
    desk.decide(&Decision::answer(request.request_id, Value::Null))
        .await;
    assert_eq!(desk.end().await, json!(["answered", "done: null"]));
}

/// A double click.
#[tokio::test]
async fn a_decision_that_comes_twice_does_not_count_for_the_next_request() {
    let desk = Desk::open(2, Decisions::default()).await;
    let first = desk.request(0).await;
    let yes = Decision::approval(first.request_id.as_str(), true);
    desk.decide(&yes).await;
    desk.decide(&yes).await;
    let second = desk.request(1).await;
    assert_ne!(second.request_id, first.request_id);
    desk.decide(&yes).await;
    desk.decide(&Decision::approval(second.request_id, false))
        .await;
    assert_eq!(desk.end().await[0], "answered");
    assert_eq!(desk.sent(), [json!({"to": "person 0"})]);
}

#[tokio::test]
async fn without_a_decision_the_answer_is_no() {
    let desk = Desk::open(1, Decisions::default()).await;
    desk.request(0).await;
    desk.clock.advance(DAY * 7 + Duration::from_secs(1));
    assert_eq!(desk.end().await[0], "answered");
    assert_eq!((desk.sent().len(), desk.model.calls()), (0, 2));
}

#[tokio::test]
async fn without_a_decision_the_run_can_end() {
    let decisions = Decisions {
        wait: DAY,
        after: AfterWait::End,
    };
    let desk = Desk::open(1, decisions).await;
    desk.request(0).await;
    desk.clock.advance(DAY + Duration::from_secs(1));
    assert_eq!(desk.end().await[0], "expired");
    assert_eq!((desk.sent().len(), desk.model.calls()), (0, 1));
}

/// Useless events do not make the time longer.
#[tokio::test]
async fn the_time_counts_from_the_question() {
    let decisions = Decisions {
        wait: DAY,
        after: AfterWait::End,
    };
    let desk = Desk::open(1, decisions).await;
    let state = desk.until(|_, status| status.phase == "waiting").await;
    for _ in 0..3 {
        desk.clock.advance(DAY / 4);
        desk.raise(DECISION, json!("no decision")).await;
    }
    let now = desk.until(|_, status| status.phase == "waiting").await;
    assert_eq!(now.status, state.status);
    desk.clock.advance(DAY / 4 + Duration::from_secs(1));
    assert_eq!(desk.end().await[0], "expired");
}

#[tokio::test]
async fn a_cancel_ends_the_run_and_the_tool_does_not_run() {
    let desk = Desk::open(1, Decisions::default()).await;
    desk.request(0).await;
    desk.raise(CANCEL, json!(null)).await;
    assert_eq!(desk.end().await[0], "cancelled");
    assert_eq!((desk.sent().len(), desk.model.calls()), (0, 1));
}

/// The status is visible in the dashboard of the scheduler, so it has only ids. With them a program reads the arguments.
#[tokio::test]
async fn the_status_leads_to_the_arguments_and_does_not_show_them() {
    let desk = Desk::open(1, Decisions::default()).await;
    let state = desk.until(|_, status| status.phase == "waiting").await;
    let status = state.status.unwrap();
    assert!(!status.to_string().contains("person 0"));
    let status = RunStatus::deserialize(status).unwrap();
    let address = AgentSessionId::parse(&status.session, None, None).unwrap();
    let agent: RemoteAgent = DurableClient::new(desk.hub.clone()).agent("clerk").unwrap();
    let handle = agent.handle(address, status.turn).unwrap();
    let answer = in_time(handle.answer()).await;
    let requests = answer.response.user_input_requests();
    let request: Vec<&Content> = requests.into_iter().collect();
    let text = json!(request).to_string();
    assert!(text.contains("person 0"), "{text}");
}

#[tokio::test]
async fn a_session_of_another_agent_ends_the_run_with_an_error() {
    let mut tasks = Tasks::new();
    let code = |context: &mut Orchestration<'_, '_>, _: Value| {
        let session = OrchestratedAgent::new("other")?.create_session(context)?;
        let agent = OrchestratedAgent::new("clerk")?;
        let answer = agent.run(context, &[Message::user("hi")], &session)?;
        Ok(json!(answer.text()))
    };
    tasks.orchestration("send", "", [], code).unwrap();
    let hub = MemoryHub::new();
    let _worker = Worker::default().start_in_memory(&hub, Arc::new(tasks));
    hub.start(RunStart::new(RUN, "send", None)).await.unwrap();
    let state = in_time(async {
        loop {
            let state = hub.run(RUN).await.unwrap();
            if let Some(state) = state.filter(|state| state.phase.is_final()) {
                break state;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    });
    assert_eq!(state.await.phase, RunPhase::Failed);
    let missing = hub.raise("nobody", DECISION, None).await.unwrap_err();
    assert_eq!(missing.kind(), ErrorKind::InvalidValue);
}
