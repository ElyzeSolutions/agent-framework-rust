//! A conversation that the model service has. Nobody here sees its messages, so only the label can speak for them.

use agent_framework_core::types::{ChatResponse, ContinuationToken, ErrorKind};
use agent_framework_core::{AgentExt, ChatOptions, ClientInfo, Session};
use agent_framework_security::Label;
use agent_framework_testkit::{FakeClient, in_time, say};
use serde_json::json;

use super::{Talk, map};

const NO_LABEL: &str = "without an authoritative FIDES context label";

fn at_service(text: &str, id: &str) -> ChatResponse {
    ChatResponse {
        conversation_id: Some(id.to_owned()),
        ..say(text)
    }
}

fn service(answers: impl IntoIterator<Item = ChatResponse>) -> FakeClient {
    let info = ClientInfo {
        stores_by_default: true,
        continuation_options: &["continuation_token", "previous_response_id"],
        ..ClientInfo::default()
    };
    FakeClient::new(answers).with_info(info)
}

#[tokio::test]
async fn it_goes_on_with_the_label_after_a_restart() {
    let answers = [("one", "id-1"), ("two", "id-2"), ("three", "id-3")];
    let mut talk = Talk::new(service(answers.map(|(text, id)| at_service(text, id))));
    for turn in ["a", "b", "c"] {
        talk.say(turn).await;
        talk.restart();
    }
    assert_eq!(talk.client.calls(), 3);
    assert_eq!(talk.label(), Label::default());
}

#[tokio::test]
async fn an_unknown_conversation_or_a_lost_label_is_refused() {
    for is_lost in [false, true] {
        let mut talk = Talk::new(service([at_service("one", "id-1"), say("two")]));
        talk.say("a").await;
        if is_lost {
            talk.session.remove("secure_agent");
        } else {
            talk.session
                .set_service_id(Some(json!("id of somebody else")));
        }
        talk.restart();
        let error = talk.try_say("b").await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::MiddlewareFailure);
        assert!(error.to_string().contains(NO_LABEL));
        assert_eq!(talk.client.calls(), 1);
        assert_eq!(talk.session.contains("secure_agent"), !is_lost);
    }
}

#[tokio::test]
async fn a_token_and_another_option_of_the_client_need_a_known_one_too() {
    let token = ContinuationToken(map(json!({"response_id": "r-1"})));
    let extra = map(json!({"previous_response_id": "r-0"}));
    let first = ChatResponse {
        continuation_token: Some(token.clone()),
        ..say("not ready")
    };
    let talk = Talk::new(service([first, say("ready")]));
    talk.say("a").await;
    let agent = talk.agent.clone().build().unwrap();
    let other = ContinuationToken(map(json!({"response_id": "r-2"})));
    let options = [
        (
            ChatOptions {
                extra,
                ..ChatOptions::default()
            },
            false,
        ),
        (
            ChatOptions {
                continuation_token: Some(other),
                ..ChatOptions::default()
            },
            false,
        ),
        (
            ChatOptions {
                continuation_token: Some(token),
                ..ChatOptions::default()
            },
            true,
        ),
    ];
    for (options, is_good) in options {
        let run = agent.run("go on").session(&talk.session).options(options);
        assert_eq!(in_time(run).await.is_ok(), is_good);
    }
    // The same one in a session without a label.
    let extra = map(json!({"previous_response_id": "r-0"}));
    let options = ChatOptions {
        extra,
        ..ChatOptions::default()
    };
    let session = Session::new();
    let run = agent.run("go on").session(&session).options(options);
    assert!(in_time(run).await.is_err());
    assert!(!session.contains("secure_agent"));
}
