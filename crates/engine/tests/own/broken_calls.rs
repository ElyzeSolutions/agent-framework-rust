//! Calls that cannot run, and results that do not fit to a call.

use agent_framework_core::Session;
use agent_framework_core::types::{Content, JsonMap, Message};
use agent_framework_testkit::{FakeClient, Play, answer, contents, options, say};

use super::gives;

fn call_with(id: &str) -> Content {
    let mut call = Content::function_call("same", "work", JsonMap::new());
    call.as_function_call_mut().unwrap().id = Some(id.to_owned());
    call
}

/// The client says why it could not read the call. Its arguments are not what the model wrote, so nobody may use them.
#[tokio::test]
async fn a_call_that_the_client_could_not_read_does_not_run() {
    for needs_approval in [false, true] {
        let work = gives("work", "worked");
        let work = if needs_approval {
            work.needs_approval()
        } else {
            work
        };
        let mut broken = call_with("own");
        broken.as_function_call_mut().unwrap().exception = Some("cut off".to_owned());
        let client = FakeClient::new([answer(vec![broken]), say("done")]);
        let played = Play::new(&client, options(std::slice::from_ref(&work)))
            .session(&Session::new())
            .stream()
            .await;
        assert_eq!(work.call_count(), 0);
        assert_eq!(played.response().text().trim(), "done");
        let contents = contents(&played.response().messages);
        let mut results = contents.iter().filter_map(|one| one.as_function_result());
        let result = results.next().unwrap();
        assert_eq!(
            (result.id.as_deref(), result.call_id.as_str()),
            (Some("own"), "same")
        );
        assert_eq!(result.exception.as_deref(), Some("cut off"));
        assert!(results.next().is_none());
    }
}

/// A result names its call with the id of the framework. When no open call has this id, it is the result of something else.
#[tokio::test]
async fn a_result_with_another_id_closes_no_call() {
    let mut other = Content::function_result("same", "old");
    other.as_function_result_mut().unwrap().id = Some("other".to_owned());
    let work = gives("work", "worked");
    let mut response = answer(vec![call_with("own")]);
    response.messages.push(Message::tool(vec![other]));
    let client = FakeClient::new([response, say("done")]);
    let played = Play::new(&client, options(std::slice::from_ref(&work)))
        .run(false)
        .await;
    assert_eq!(played.response().text().trim(), "done");
    assert_eq!(work.call_count(), 1);
}
