mod compose;

use agent_framework_durable::{DurableRunRequest, DurableSession, SessionState};
use chrono::{TimeZone, Utc};
use serde_json::{Value, json};

fn request() -> DurableRunRequest {
    DurableRunRequest::new("private text", "id").unwrap()
}

fn refused(change: &Value) -> String {
    let mut wire = json!({"correlationId": "id"});
    wire.as_object_mut()
        .unwrap()
        .extend(change.as_object().unwrap().clone());
    DurableRunRequest::from_json(wire).unwrap_err().to_string()
}

#[test]
fn debug_shows_no_text() {
    let request = DurableRunRequest {
        context_messages: Some(vec![
            json!({"role": "user", "contents": "private context"})
                .as_object()
                .unwrap()
                .clone(),
        ]),
        options: json!({"key": "private option"})
            .as_object()
            .unwrap()
            .clone(),
        ..request()
    };
    assert!(!format!("{request:?}").contains("private"));
}

#[test]
fn the_context_is_checked_on_both_ways() {
    for messages in [json!({}), json!("x"), json!([1]), json!(["x"])] {
        assert!(
            refused(&json!({"contextMessages": messages}))
                .contains("must be a list of message objects")
        );
    }
    assert!(
        refused(&json!({"contextMessages": [{"message_id": 1}]}))
            .contains("message_id must be a string")
    );
    for ids in [json!([]), json!([" "]), json!(["a", "b"])] {
        let error = refused(&json!({"contextMessages": [{}], "contextMessageIds": ids}));
        assert!(
            error.contains("one non-empty, nonblank occurrence ID"),
            "{error}"
        );
    }
    assert!(refused(&json!({"contextMessageIds": ["a"]})).contains("occurrence ID"));

    let request = DurableRunRequest {
        context_message_ids: Some(vec!["a".to_owned()]),
        ..request()
    };
    assert!(request.to_json().is_err());
    assert!(DurableRunRequest::new("x", " ").is_err());
}

#[test]
fn an_answer_form_that_nobody_can_follow_is_an_error() {
    let python =
        json!({"__response_schema_type__": "pydantic_model", "module": "m", "qualname": "Q"});
    assert!(refused(&json!({"response_format": python})).contains("Python class"));
    for format in [
        json!("json"),
        json!({}),
        json!({"__response_schema_type__": "json_schema"}),
    ] {
        assert!(refused(&json!({"response_format": format})).contains("response_format"));
    }
}

#[test]
fn a_time_is_read_with_and_without_a_zone() {
    let expected = Utc.with_ymd_and_hms(2026, 1, 2, 3, 4, 5).unwrap();
    for text in [
        "2026-01-02T03:04:05Z",
        "2026-01-02T05:04:05+02:00",
        "2026-01-02T03:04:05",
    ] {
        let read = DurableRunRequest::from_json(json!({"correlationId": "id", "created_at": text}))
            .unwrap();
        assert_eq!(read.created_at, Some(expected), "{text}");
        assert_eq!(
            read.to_json().unwrap()["created_at"],
            "2026-01-02T03:04:05+00:00"
        );
    }
    for wrong in [json!("yesterday"), json!(5), json!(null)] {
        let read =
            DurableRunRequest::from_json(json!({"correlationId": "id", "created_at": wrong}))
                .unwrap();
        assert_eq!(read.created_at, None);
    }
}

/// The error goes to logs and to other programs, with all that is behind it.
#[test]
fn an_error_does_not_show_the_request() {
    let request = json!({"correlationId": "id", "wait_for_response": "private"});
    let request = DurableRunRequest::from_json(request).map(drop);
    let session = json!({"type": "session", "session_id": "s", "state": "private"});
    let session = serde_json::from_value::<DurableSession>(session).map(drop);
    let mut message = DurableRunRequest::new("", "id").unwrap();
    let context = json!({"role": "user", "contents": [{"type": "text", "text": ["private"]}]});
    message.context_messages = Some(vec![context.as_object().unwrap().clone()]);
    let message = SessionState::new().new_messages(&message).unwrap();
    let errors: [Box<dyn std::error::Error>; 3] = [
        Box::new(request.unwrap_err()),
        Box::new(session.unwrap_err()),
        Box::new(message.messages().unwrap_err()),
    ];
    for error in &errors {
        let mut next = Some(error.as_ref());
        while let Some(error) = next {
            let text = format!("{error} {error:?}");
            assert!(!text.contains("private"), "{text}");
            next = error.source();
        }
    }
}
