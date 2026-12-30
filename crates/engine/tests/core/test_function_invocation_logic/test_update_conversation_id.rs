//! The id of an answer goes into the next request and into the session.

use agent_framework_core::Session;
use agent_framework_testkit::{FakeClient, Play, answer, options, say, tool};

use super::{call, processed};

/// Two model calls. The first answer has the id `after`. The result is the id of the second request, and the one of the session.
async fn second_id(before: Option<&str>, after: Option<&str>) -> (Option<String>, Option<String>) {
    let mut first = answer(vec![call("1", "test_function", "value1")]);
    first.conversation_id = after.map(str::to_owned);
    let client = FakeClient::new([first, say("done")]);
    let mut options = options(&[tool("test_function", &["arg1"], processed)]);
    options.conversation_id = before.map(str::to_owned);
    let session = Session::new();
    Play::new(&client, options)
        .session(&session)
        .whole()
        .await
        .unwrap();
    let id = session
        .service_id()
        .map(|id| id.as_str().unwrap().to_owned());
    (client.requests()[1].options.conversation_id.clone(), id)
}

#[tokio::test]
async fn test_none_conversation_id_is_noop() {
    assert_eq!(second_id(None, None).await, (None, None));
    let before = Some("conv_before".to_owned());
    assert_eq!(second_id(Some("conv_before"), None).await, (before, None));
}

#[tokio::test]
async fn test_options_dict_also_updated() {
    let id = Some("conv_5".to_owned());
    assert_eq!(second_id(None, Some("conv_5")).await, (id.clone(), id));
}

#[tokio::test]
async fn test_dict_overwrites_existing_conversation_id() {
    let id = Some("conv_new".to_owned());
    assert_eq!(
        second_id(Some("conv_old"), Some("conv_new")).await,
        (id.clone(), id)
    );
}
