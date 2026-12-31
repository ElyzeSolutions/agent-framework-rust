mod history_of_a_run;

use agent_framework_agent::ChatAgent;
use agent_framework_core::types::Message;
use agent_framework_core::{AgentExt as _, History, Session};
use agent_framework_testkit::{FakeClient, answer, describe, saved_history, say, tool};

use crate::support::{Seen, Shelf, call, in_conversation, keeps_conversations, last, play, sent};

#[tokio::test]
async fn run_async_end_of_run_persistence_function_calling_loop_persists_correct_history_async() {
    for saves_each_call in [false, true] {
        let client = FakeClient::new([answer(vec![call("call1", "weather")]), say("It is sunny")]);
        let weather = tool("weather", &[], |_| "sunny".to_owned());
        let agent = ChatAgent::builder(client).tools(weather);
        let agent = agent.save_each_call(saves_each_call).build().unwrap();
        let session = Session::new();
        play(agent.run("Weather?").session(&session), false)
            .await
            .unwrap();
        let expected = [
            "user:text:Weather?",
            "assistant:function_call:call1",
            "tool:function_result:call1",
            "assistant:text:It is sunny",
        ];
        assert_eq!(describe(&saved_history(&session)), expected);
    }
}

#[tokio::test]
async fn run_async_uses_chat_history_provider_when_provided_and_no_conversation_id_returned_by_chat_client_async()
 {
    let (seen, client) = (Seen::default(), FakeClient::new([say("response")]));
    let shelf = Shelf {
        id: "shelf",
        old: vec![Message::user("Existing Chat History")],
        seen: seen.clone(),
    };
    let agent = ChatAgent::builder(client.clone()).provider(History::new(shelf));
    let (agent, session) = (agent.build().unwrap(), Session::new());
    play(agent.run("test").session(&session), false)
        .await
        .unwrap();
    assert_eq!(sent(&client), ["Existing Chat History", "test"]);
    assert_eq!(seen.take(), ["load", "save test|response"]);
    assert_eq!(saved_history(&session), []);
}

#[tokio::test]
async fn run_async_multi_turn_service_stored_history_does_not_populate_default_in_memory_provider_async()
 {
    let answers = [
        in_conversation("thread", "one"),
        in_conversation("thread", "two"),
    ];
    let client = keeps_conversations(FakeClient::new(answers));
    let agent = ChatAgent::builder(client.clone()).build().unwrap();
    let session = Session::new();
    for text in ["first", "second"] {
        play(agent.run(text).session(&session), false)
            .await
            .unwrap();
        assert!(!session.contains("in_memory"));
    }
    assert_eq!(sent(&client), ["second"]);
    let id = last(&client).options.conversation_id;
    assert_eq!(id.as_deref(), Some("thread"));
}
