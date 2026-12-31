use agent_framework_agent::{ChatAgent, SessionHistory};
use agent_framework_core::types::{Message, Role};
use agent_framework_core::{AgentExt as _, History, HistoryStore as _, MessageFilter, Session};
use agent_framework_testkit::{FakeClient, in_time, say};

use crate::noted::texts;

/// The filter also works when each model call is saved, and it can change the messages.
#[tokio::test]
async fn invoking_async_output_filter_filters_output_messages_async() {
    for each_call in [false, true] {
        let session = Session::new();
        let known = [
            Message::user("User message"),
            Message::assistant("Assistant message"),
            Message::system("System message"),
        ];
        SessionHistory::new().save(&session, &known).await.unwrap();
        let short = |messages: Vec<Message>| {
            let messages = messages.into_iter().filter(|one| one.role == Role::USER);
            let short = messages.map(|one| Message::user(one.text().replace(" message", "")));
            short.collect()
        };
        let client = FakeClient::new([say("answer")]);
        let agent = ChatAgent::builder(client.clone())
            .provider(History {
                filter_loaded: Some(MessageFilter::new(short)),
                ..History::new(SessionHistory::new())
            })
            .save_each_call(each_call);
        let agent = agent.build().unwrap();
        in_time(agent.run("Hello").session(&session)).await.unwrap();
        let sent = texts(client.requests()[0].messages.visible());
        assert_eq!(sent, ["User", "Hello"], "{each_call}");
    }
}
