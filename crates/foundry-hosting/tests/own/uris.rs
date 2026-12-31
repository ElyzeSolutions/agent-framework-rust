//! Addresses that a caller attaches to a message.

use agent_framework_core::types::Content;
use agent_framework_foundry_hosting::{Disallowed, UriPolicy};
use agent_framework_testkit::Logs;
use serde_json::{Value, json};

fn image(address: impl Into<Value>) -> Value {
    json!({"type": "input_image", "image_url": address.into()})
}

fn message(parts: &[Value]) -> Value {
    json!({"type": "message", "role": "user", "content": parts})
}

fn allows(policy: &UriPolicy, part: Value) -> bool {
    let checked = policy.check_items(vec![message(&[part])], Disallowed::Refuse);
    checked.is_ok()
}

#[test]
fn only_clear_addresses_go_through() {
    let policy = UriPolicy::default();
    let long = format!("https://a.example/{}", "x".repeat(9000));
    for good in [
        "https://a.example/x.png",
        "HTTPS://a.example:8443/x",
        "https://[2001:db8::1]/x",
        "file:///tmp/x.png",
        "data:image/png;base64,AAAA",
    ] {
        assert!(allows(&policy, image(good)), "{good}");
    }
    for bad in [
        "",
        "http://a.example/x",
        "javascript:alert(1)",
        "https:/a.example/x",
        "https://",
        "https://a.example:99999/",
        "https://a.example:x/",
        "https://[::1/x",
        "https://a.example/\u{a0}x",
        "ht\ntps://a.example",
        "DATA:image/png;base64,AAAA",
        "a.example/x.png",
        ":x",
        long.as_str(),
    ] {
        assert!(!allows(&policy, image(bad)), "{bad}");
    }
    assert!(!allows(&policy, image(5)));
    assert!(allows(
        &policy,
        json!({"type": "input_text", "text": "http://a.example"})
    ));
    let file = |field: &str, address: &str| json!({"type": "input_file", field: address});
    assert!(allows(&policy, file("file_url", "https://a.example/x")));
    assert!(!allows(&policy, file("file_data", "https://a.example/x")));
    assert!(allows(&UriPolicy::unchecked(), image("http://a.example")));
    let http = UriPolicy::only(["HTTP"]).unwrap();
    assert!(allows(&http, image("http://a.example")));
    assert!(!allows(&http, image("data:image/png;base64,AAAA")));
    for name in ["", "1http", "ht tp", "http:"] {
        assert!(UriPolicy::only([name]).is_err());
    }
}

#[test]
fn old_input_loses_only_the_wrong_parts() {
    let logs = Logs::start();
    let bad = image("http://private.example/x");
    let text = json!({"type": "input_text", "text": "hi"});
    let shot = json!({"type": "computer_screenshot", "image_url": "http://private.example"});
    let items = vec![
        message(&[text.clone(), bad.clone()]),
        message(&[bad]),
        json!({"type": "computer_call_output", "output": shot}),
        json!({"type": "function_call_output", "output": "http://a.example"}),
    ];
    let policy = UriPolicy::default();
    let refused = policy.check_items(items.clone(), Disallowed::Refuse);
    let error = refused.unwrap_err();
    assert!(error.message().contains("`image_url`"));
    let (kept, removed) = policy
        .check_items(items.clone(), Disallowed::Remove)
        .unwrap();
    assert_eq!(kept, [message(&[text]), items[3].clone()]);
    assert_eq!(removed, 3);
    let lines = logs.texts().join("\n");
    assert!(lines.contains("messages=1, content_items=3") && !lines.contains("private"));
}

#[test]
fn contents_in_contents_are_checked_too() {
    let policy = UriPolicy::default();
    let read = |json: Value| serde_json::from_value::<Content>(json).unwrap();
    let uri = |address: &str| json!({"type": "uri", "uri": address, "media_type": "image/png"});
    let result = |item: Value| {
        read(
            json!({"type": "function_result", "call_id": "c", "result": "http://a.example",
            "items": [item]}),
        )
    };
    policy
        .check_contents(&[result(uri("https://a.example/x"))])
        .unwrap();
    let wrong = policy.check_contents(&[result(uri("http://a.example/x"))]);
    assert!(wrong.unwrap_err().message().contains("typed content"));
}
