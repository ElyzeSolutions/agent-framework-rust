//! What does not stay, and who decides it.

use agent_framework_agent::SaveStoppedRuns;
use agent_framework_core::ChatOptions;
use agent_framework_core::types::{
    AgentResponseUpdate, ContinuationToken, Error, ReasoningContent,
};

use agent_framework_testkit::recorded;

use super::*;

/// A service refuses a call without the end of its arguments, and a reasoning without its signature.
#[tokio::test]
async fn a_part_that_no_service_accepts_goes_away() {
    for (end, saves_each_call) in WAYS {
        let thought = ReasoningContent {
            text: Some("Hm".to_owned()),
            ..ReasoningContent::default()
        };
        let open = FunctionCall::new("c2", "quick", r#"{"place": "Be"#);
        let search = Content::mcp_call("s1", "server", "find", "{}");
        let parts = vec![
            thought.into(),
            "I look.".into(),
            call("c1", "quick"),
            search,
            open.into(),
        ];
        let client = FakeClient::new([cut(parts), say("good").into()]);
        let agent = builder(&client).save_each_call(saves_each_call);
        let agent = agent.tools(tools(&Log::default())).build().unwrap();
        let (session, stop) = (Session::new(), StopToken::new());
        let run = agent.run("look").session(&session).stop(&stop);
        read_and_end(run.stream(), end, &stop, |update| !update.text().is_empty()).await;
        let got = ask_next(&agent, &client, &session).await;
        let expected = [
            "user:text:look",
            "assistant:text:I look.",
            "assistant:function_call:c1",
            "tool:function_result:c1",
            "user:text:next",
        ];
        assert_eq!(got, expected, "{end:?} {saves_each_call}");
    }
}

#[tokio::test]
async fn one_run_can_choose_another_way_than_the_agent() {
    for end in [End::Stop, End::Drop] {
        for of_agent in [false, true] {
            let client = FakeClient::new([cut(half("half")), say("good").into()]);
            let agent = builder(&client).save_stopped_runs(of_agent);
            let agent = agent.build().unwrap();
            let (session, stop) = (Session::new(), StopToken::new());
            let run = agent.run("a").session(&session).stop(&stop);
            let stream = run.value(SaveStoppedRuns(!of_agent)).stream();
            read_and_end(stream, end, &stop, |update| !update.text().is_empty()).await;
            let got = ask_next(&agent, &client, &session).await;
            let expected = if of_agent {
                vec!["user:text:next"]
            } else {
                vec!["user:text:a", "assistant:text:half", "user:text:next"]
            };
            assert_eq!(got, expected);
        }
    }
}

/// The caller sends the same input again after an error.
#[tokio::test]
async fn a_run_with_an_error_leaves_nothing() {
    for saves_each_call in [false, true] {
        let error = Error::new(ErrorKind::ChatClient, "broken");
        let broken = Reply::Broken(vec![update(half("half"))], error);
        let client = FakeClient::new([broken, say("good").into()]);
        let agent = builder(&client).save_each_call(saves_each_call);
        let agent = agent.build().unwrap();
        let session = Session::new();
        let run = agent.run("a").session(&session).stream();
        in_time(run.finish()).await.unwrap_err();
        let got = ask_next(&agent, &client, &session).await;
        assert_eq!(got, ["user:text:next"]);
    }
}

/// The caller can go on with the token. Then that run has the question and the answer.
#[tokio::test]
async fn an_answer_that_can_go_on_leaves_nothing() {
    for (end, saves_each_call) in WAYS {
        let token = json!({"response_id": "r1"});
        let token = ContinuationToken(token.as_object().cloned().unwrap());
        let mut part = update(half("half"));
        part.continuation_token = Some(token);
        let client = FakeClient::new([Reply::Silent(vec![part]), say("good").into()]);
        let agent = builder(&client).save_each_call(saves_each_call);
        let agent = agent.build().unwrap();
        let (session, stop) = (Session::new(), StopToken::new());
        let run = agent.run("a").session(&session).stop(&stop);
        read_and_end(run.stream(), end, &stop, |update| !update.text().is_empty()).await;
        let got = ask_next(&agent, &client, &session).await;
        assert_eq!(got, ["user:text:next"], "{end:?}");
    }
}

/// The service has its own copy of the conversation.
#[tokio::test]
async fn a_conversation_of_the_service_gets_nothing() {
    for end in [End::Stop, End::Drop] {
        let client = FakeClient::new([cut(half("half")), say("good").into()]);
        let agent = builder(&client).build().unwrap();
        let (session, stop) = (Session::new(), StopToken::new());
        let options = ChatOptions {
            conversation_id: Some("conv_1".to_owned()),
            ..ChatOptions::default()
        };
        let run = agent.run("a").session(&session).stop(&stop);
        let stream = run.options(options).stream();
        read_and_end(stream, end, &stop, |update| !update.text().is_empty()).await;
        assert_eq!(saved_history(&session), []);
        assert_eq!(recorded(&session), []);
    }
}

#[tokio::test]
async fn a_reader_that_leaves_before_the_last_word_of_the_run_loses_nothing() {
    for saves_each_call in [false, true] {
        let client = FakeClient::new([say("all of it"), say("good")]);
        let agent = builder(&client).save_each_call(saves_each_call);
        let agent = agent.build().unwrap();
        let session = Session::new();
        let mut stream = agent.run("a").session(&session).stream();
        let has_text = |update: &AgentResponseUpdate| update.text() == "all of it";
        while !has_text(&in_time(stream.next()).await.unwrap().unwrap()) {}
        drop(stream);
        let got = ask_next(&agent, &client, &session).await;
        let expected = ["user:text:a", "assistant:text:all of it", "user:text:next"];
        assert_eq!(got, expected);
    }
}
