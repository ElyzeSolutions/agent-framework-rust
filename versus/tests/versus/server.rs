//! The model server follows its script and says where a program does not.

use std::collections::BTreeMap;
use std::io::Read;

use serde_json::{Value, from_value, json};
use versus::{ModelServer, Script};

use crate::client;

fn server(turns: &Value) -> ModelServer {
    let scenario = from_value(json!({"why": "a test", "turns": turns})).unwrap();
    ModelServer::start(Script::of(&scenario)).unwrap()
}

fn ask(server: &ModelServer, stream: bool) -> std::net::TcpStream {
    let body = json!({"model": "test-model", "stream": stream});
    client::send(&server.url(), "/v1/responses", &BTreeMap::new(), &body)
}

#[test]
fn a_stream_and_a_whole_answer_have_the_same_content() {
    let answer = json!({"items": [
        {"reasoning": {"summary": ["Think."], "encrypted": "secret"}},
        {"text": ["Hel", "lo"]},
        {"call": {"name": "get_weather", "arguments": {"city": "Bern"}}},
    ]});
    let whole = server(&json!([{"input": "Hi", "model": [answer]}]));
    let (status, body) = client::read(ask(&whole, false));
    assert_eq!(status, 200);
    let body: Value = serde_json::from_str(&body).unwrap();

    let stream = server(&json!([{"input": "Hi", "model": [answer]}]));
    let (_, text) = client::read(ask(&stream, true));
    let events = client::events(&text);
    let last = events.last().unwrap();
    assert_eq!(last.get("type"), Some(&json!("response.completed")));
    assert_eq!(last.get("response"), Some(&body));
    let pieces: Vec<&str> = events
        .iter()
        .filter(|event| event["type"] == "response.output_text.delta")
        .filter_map(|event| event["delta"].as_str())
        .collect();
    assert_eq!(pieces, ["Hel", "lo"]);
}

#[test]
fn too_many_and_too_few_requests_are_reported() {
    let answer = json!({"items": [{"text": "Hello"}]});
    let server = server(&json!([
        {"input": "One", "model": [answer]},
        {"input": "Two", "model": [answer, answer]},
    ]));
    client::read(ask(&server, false));
    let (status, body) = client::read(ask(&server, false));
    assert_eq!(status, 400);
    assert!(
        body.contains("the script has no answer for this request"),
        "{body}"
    );
    client::begin_turn(&server.url(), 1);
    client::read(ask(&server, true));
    let (requests, problems) = server.finish();
    assert_eq!(requests.iter().map(Vec::len).collect::<Vec<_>>(), [2, 1]);
    assert_eq!(
        problems,
        [
            "turn 0 sent request 2, the script has 1 answers",
            "turn 1 sent 1 requests, the script has 2 answers",
        ]
    );
}

#[test]
fn a_connection_breaks_or_waits_at_the_exact_event() {
    let items = json!([{"text": "Hello"}]);
    let server = server(&json!([{"input": "Hi", "model": [
        {"items": items, "break_after_events": 3},
        {"items": items, "hold_after_events": 2},
    ]}]));
    let (_, broken) = client::read(ask(&server, true));
    assert_eq!(client::events(&broken).len(), 3);
    assert!(
        !broken.ends_with("0\r\n\r\n"),
        "the end of the stream is there"
    );

    let mut held = ask(&server, true);
    let mut start = String::new();
    while client::events(&start).len() < 2 || !start.ends_with("\r\n") {
        let mut piece = [0_u8; 4096];
        let length = held.read(&mut piece).unwrap();
        assert_ne!(length, 0, "the server closed the connection");
        start.push_str(std::str::from_utf8(&piece[..length]).unwrap());
    }
    drop(held);
    let (requests, problems) = server.finish();
    let closed: Vec<bool> = requests[0]
        .iter()
        .map(|request| request.client_closed)
        .collect();
    assert_eq!(closed, [false, true]);
    assert_eq!(problems, Vec::<String>::new());
}
