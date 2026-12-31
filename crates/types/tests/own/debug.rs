//! `Debug` shows no secret, because a program writes it into its log.

use agent_framework_types::{
    Annotation, ConsentRequest, Content, FunctionCall, FunctionResult, ShownUri,
};
use serde_json::json;

const SECRET: &str = "private-value";

#[test]
fn the_error_of_a_tool_is_not_shown() {
    let exception = || Some(format!("no connection with {SECRET}"));
    let mut call = FunctionCall::new("c", "lookup", "{}");
    call.exception = exception();
    let mut result = FunctionResult::new("c", vec![Content::text("It failed.")]);
    result.exception = exception();
    // Fields that no type of this version uses can have it too, also in the parts of a result.
    let inner = json!({"type": "text", "text": "a", "exception": SECRET});
    let unknown = json!({"type": "tomorrow", "exception": SECRET, "items": [inner]});
    let unknown = [unknown, inner].map(|json| serde_json::from_value(json).unwrap());
    for content in [Content::from(call), Content::from(result)]
        .into_iter()
        .chain(unknown)
    {
        let request = Content::approval_request("r", content.clone());
        for text in [format!("{content:?}"), format!("{request:#?}")] {
            assert!(!text.contains(SECRET), "{text}");
            assert!(text.contains("FunctionInvocationError"), "{text}");
        }
    }
    let fine = format!("{:?}", FunctionCall::new("c", "lookup", "{}"));
    assert!(fine.contains("exception: None"), "{fine}");
}

#[test]
fn a_signed_address_is_not_shown() {
    let signed = format!("https://files.example/a.png?sig={SECRET}");
    let consent = ConsentRequest {
        id: Some("consent_1".into()),
        consent_link: signed.clone(),
    };
    let mut cited = Content::text("a");
    let note = Annotation::citation()
        .with("url", signed.as_str())
        .with("additional_properties", json!({"get_url": signed}));
    cited.annotations = Some(vec![note]);
    let media = Content::uri(signed.as_str(), Some("image/png")).unwrap();
    for content in [media, consent.into(), cited] {
        let text = format!("{content:?}");
        assert!(!text.contains(SECRET), "{text}");
        assert!(text.contains("https://files.example/a.png?***"), "{text}");
    }
}

#[test]
fn an_address_keeps_what_is_no_secret() {
    let shown = |uri: &str| format!("{:?}", ShownUri(uri));
    for (uri, expected) in [
        ("https://a.example/b/c", r#""https://a.example/b/c""#),
        (
            "https://u:p@a.example/b@c",
            r#""https://***@a.example/b@c""#,
        ),
        (
            "https://u:p@a.example?x=1#y",
            r#""https://***@a.example?***""#,
        ),
        ("HTTPS://u:p@w@a.example", r#""HTTPS://***@a.example""#),
        (
            "https://a.example/b#token=1",
            r#""https://a.example/b#***""#,
        ),
        ("/b?c=http://d", r#""/b?***""#),
        ("mail@a.example", r#""mail@a.example""#),
        ("", r#""""#),
        (
            "data:image/png;base64,AAAA",
            r#""data:image/png;base64,..." (26 bytes)"#,
        ),
        ("Data:no comma", r#""data:,..." (13 bytes)"#),
    ] {
        assert_eq!(shown(uri), expected);
    }
}
