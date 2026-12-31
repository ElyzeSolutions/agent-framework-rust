//! Requests for a consent in other forms.

use agent_framework_core::ChatOptions;
use agent_framework_testkit::Logs;
use http::StatusCode;
use serde_json::{Value, json};

use crate::answers::{Read, added, body, done};
use crate::foundry::{client_of, consents, read};
use crate::requests::{Service, hello};

const LINK: &str = "https://login.example.com/start?code=once";

/// The requests for a consent that a reader of this stream sees.
fn seen(events: &[Value]) -> Vec<Value> {
    let mut events = events.to_vec();
    events.push(
        json!({"type": "response.completed", "response": {"id": "r", "status": "completed"}}),
    );
    let service = Service::with(StatusCode::OK, &json!(body(&events)));
    let client = client_of(&service);
    let first = read(&client, hello(ChatOptions::default()));
    let second = read(&client, hello(ChatOptions::default()));
    let all = |read: &Read| {
        let messages = &read.answer().messages;
        let contents: Vec<_> = messages.iter().flat_map(|it| it.contents.clone()).collect();
        consents(&contents)
    };
    // What one answer showed does not count for the next one.
    assert_eq!(all(&first), all(&second));
    all(&first)
}

fn item(id: Value) -> Value {
    json!({"type": "oauth_consent_request", "id": id, "consent_link": LINK, "server_label": "git"})
}

fn event(id: &str) -> Value {
    let mut event = item(json!(id));
    event["type"] = "response.oauth_consent_requested".into();
    event
}

#[test]
fn a_consent_is_shown_one_time_in_a_stream() {
    let one = item(json!("c1"));
    let events = [event("c1"), added(&one), done(&one)];
    let [consent] = <[_; 1]>::try_from(seen(&events)).unwrap();
    assert_eq!(consent["id"], "c1");
    let labels = json!({"server_label": "git", "openai": {"server_label": "git"}});
    assert_eq!(consent["additional_properties"], labels);
    let nameless = item(json!(null));
    let consents = seen(&[added(&nameless), done(&nameless), event("c2")]);
    let ids: Vec<_> = consents.iter().map(|it| it.get("id").cloned()).collect();
    assert_eq!(ids, [None, Some(json!("c2"))]);
}

#[test]
fn a_consent_that_is_only_at_the_end_is_shown() {
    assert_eq!(seen(&[done(&item(json!("c1")))]).len(), 1);
}

#[test]
fn a_link_that_hides_its_host_is_refused_and_not_logged() {
    let logs = Logs::start();
    for link in [
        "https://good.example@evil.example/",
        "https://evil.example\\@good.example/",
        "https://good.example/a b",
        "https://good.example/\u{202e}\n",
        "https://",
        "https:///path",
        "javascript:alert(1)//https://good.example",
        "ftp://good.example/",
    ] {
        let mut bad = item(json!("c9"));
        bad["consent_link"] = link.into();
        assert!(seen(&[added(&bad)]).is_empty(), "{link}");
    }
    let warnings = logs.warnings().join("\n");
    assert!(warnings.contains("non-HTTPS"), "{warnings}");
    assert!(!warnings.contains("example"), "{warnings}");
    let mut good = item(json!("c9"));
    good["consent_link"] = "HTTPS://good.example:444?x=1".into();
    assert_eq!(seen(&[added(&good)]).len(), 1);
}
