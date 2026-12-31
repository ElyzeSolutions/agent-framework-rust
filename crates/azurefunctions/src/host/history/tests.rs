use agent_framework_durable::durabletask::wire::HistoryEvent;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use prost::Message as _;

use super::*;
use crate::host::Invocation;

/// The history of a real host: two signals, a call that fails, a call without a result, a lock, its release, and one more call.
const MESSAGES: &str = include_str!("../../../tests/own/recorded/entity_messages.json");
const ENTITY: &str = "@dafx-counter@k9";

fn id(digit: &str) -> String {
    let part = |length| digit.repeat(length);
    format!(
        "{}-{}-4{}-8{}-{}",
        part(8),
        part(4),
        part(3),
        part(3),
        part(12)
    )
}

/// The messages to and from entities, with the ids of their actions.
fn messages(request: &OrchestratorRequest) -> Vec<(i32, EventType)> {
    let events = request.past_events.iter().chain(&request.new_events);
    let events = events.filter_map(|event| Some((event.event_id, event.event_type.clone()?)));
    let is_frame = |kind: &EventType| {
        matches!(
            kind,
            EventType::OrchestratorStarted(_)
                | EventType::OrchestratorCompleted(_)
                | EventType::ExecutionStarted(_)
        )
    };
    events.filter(|(_, kind)| !is_frame(kind)).collect()
}

fn called(digit: &str, operation: &str, input: Option<&str>) -> EventType {
    EventType::EntityOperationCalled(EntityOperationCalledEvent {
        request_id: id(digit),
        operation: operation.to_owned(),
        input: input.map(str::to_owned),
        target_instance_id: Some(ENTITY.to_owned()),
        ..EntityOperationCalledEvent::default()
    })
}

fn signaled(digit: &str, operation: &str, input: Option<&str>, at: Option<i64>) -> EventType {
    EventType::EntityOperationSignaled(EntityOperationSignaledEvent {
        request_id: id(digit),
        operation: operation.to_owned(),
        input: input.map(str::to_owned),
        scheduled_time: at.map(|seconds| prost_types::Timestamp { seconds, nanos: 0 }),
        target_instance_id: Some(ENTITY.to_owned()),
        ..EntityOperationSignaledEvent::default()
    })
}

fn completed(digit: &str) -> EventType {
    EventType::EntityOperationCompleted(EntityOperationCompletedEvent {
        request_id: id(digit),
        output: None,
    })
}

fn unlocked(target: &str) -> EventType {
    EventType::EntityUnlockSent(EntityUnlockSentEvent {
        critical_section_id: id("4"),
        target_instance_id: Some(target.to_owned()),
        ..EntityUnlockSentEvent::default()
    })
}

#[test]
fn the_messages_of_a_real_host_get_the_form_of_the_scheduler() {
    let call = Invocation::read(MESSAGES.as_bytes()).unwrap();
    let bytes = STANDARD.decode(call.text("context").unwrap()).unwrap();
    let mut request = OrchestratorRequest::decode(bytes.as_slice()).unwrap();

    restore(&mut request);

    let failed = EventType::EntityOperationFailed(EntityOperationFailedEvent {
        request_id: id("3"),
        failure_details: Some(TaskFailureDetails {
            stack_trace: Some("line 1".to_owned()),
            inner_failure: Some(failure("Inner", "deep")),
            is_non_retriable: true,
            ..*failure("ValueError", "the \"text\" ä")
        }),
    });
    let locked = EventType::EntityLockRequested(EntityLockRequestedEvent {
        critical_section_id: id("4"),
        lock_set: vec![ENTITY.to_owned(), "@dafx-counter@k10".to_owned()],
        ..EntityLockRequestedEvent::default()
    });
    let granted = EventType::EntityLockGranted(EntityLockGrantedEvent {
        critical_section_id: id("4"),
    });
    let expected = [
        (0, signaled("1", "sig", Some(r#"{"x":1}"#), None)),
        (1, signaled("2", "later", None, Some(1_893_456_000))),
        (2, called("3", "bad", Some("\"q\""))),
        (3, called("6", "nothing", None)),
        (4, locked),
        (-1, failed),
        (-1, completed("6")),
        (5, unlocked(ENTITY)),
        (6, unlocked("@dafx-counter@k10")),
        (7, called("5", "nothing", None)),
        (0, granted),
        (-1, completed("5")),
    ];
    assert_eq!(messages(&request), expected);
}

fn sent(target: &str, name: &str, input: &str) -> EventType {
    EventType::EventSent(EventSentEvent {
        instance_id: target.to_owned(),
        name: name.to_owned(),
        input: Some(input.to_owned()),
    })
}

fn raised(name: &str, input: Option<&str>) -> EventType {
    EventType::EventRaised(EventRaisedEvent {
        name: name.to_owned(),
        input: input.map(str::to_owned),
    })
}

fn restored(events: impl IntoIterator<Item = EventType>) -> Vec<EventType> {
    let events = events.into_iter().map(|kind| HistoryEvent {
        event_type: Some(kind),
        ..HistoryEvent::default()
    });
    let mut request = OrchestratorRequest {
        new_events: events.collect(),
        ..OrchestratorRequest::default()
    };
    restore(&mut request);
    let messages = messages(&request).into_iter();
    messages.map(|(_, kind)| kind).collect()
}

/// A person can send an event with each name to an orchestration. It is an answer only when a call has this id, and only one time.
#[test]
fn an_event_of_the_program_stays_an_event() {
    let text = format!(r#"{{"op":"run","id":"{}"}}"#, id("1"));
    let events = [
        sent("another-orchestration", "op", &text),
        sent(ENTITY, "another-name", &text),
        sent(ENTITY, "op", "no message"),
        raised(&id("1"), Some(r#"{"result":"1"}"#)),
        raised("decision", Some(r#"{"result":"1"}"#)),
    ];
    assert_eq!(restored(events.clone()), events);

    let answer = raised(&id("1"), Some(r#"{"result":null}"#));
    let twice = restored([sent(ENTITY, "op", &text), answer.clone(), answer.clone()]);
    assert_eq!(twice, [called("1", "run", None), completed("1"), answer]);
}

#[test]
fn each_answer_ends_the_call() {
    let of = |answer: Option<&str>| {
        let text = format!(r#"{{"op":"run","id":"{}"}}"#, id("1"));
        let mut events = restored([sent(ENTITY, "op", &text), raised(&id("1"), answer)]);
        match events.pop() {
            Some(EventType::EntityOperationCompleted(done)) => Ok(done.output),
            Some(EventType::EntityOperationFailed(failed)) => {
                let details = failed.failure_details.unwrap();
                Err((details.error_type, details.error_message))
            }
            other => panic!("{other:?}"),
        }
    };
    let failed = |kind: &str, text: &str| Err((kind.to_owned(), text.to_owned()));

    assert_eq!(of(None), Ok(None));
    assert_eq!(of(Some("{}")), Ok(None));
    assert_eq!(of(Some(r#"{"result":"[1]"}"#)), Ok(Some("[1]".to_owned())));
    // The form of an older extension: only a type, and the text as the result.
    let old = of(Some(r#"{"result":"\"why\"","exceptionType":"ValueError"}"#));
    assert_eq!(old, failed("ValueError", "why"));
    let unreadable = failed("InvalidAnswer", "The answer of the entity cannot be read.");
    assert_eq!(of(Some("secret")), unreadable);
}
