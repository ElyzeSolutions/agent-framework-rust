//! Messages that wait in the session go out with the next model call.
//!
//! In Python a chat middleware does it in a loop of its own. Here the loop takes them, so each model call has the complete chain. And
//! without a conversation of the service, the model gets the messages before it too; in Python it gets only the new one.

mod test_chat_middleware {
    use std::sync::Arc;

    use agent_framework_core::types::{ChatResponseUpdate, JsonMap};
    use agent_framework_core::{Session, Tool, ToolContext, keys};
    use agent_framework_engine::{SessionInbox, enqueue_messages, pending_messages};
    use agent_framework_testkit::{
        FakeClient, Play, Played, Reply, answer, contents, options, say, update,
    };
    use serde_json::json;

    use super::super::*;

    async fn run(
        client: &FakeClient,
        session: &Session,
        tools: &[Tool],
        is_streamed: bool,
    ) -> Played {
        let inbox = SessionInbox::new(session);
        let play = Play::new(client, options(tools))
            .messages(vec![Message::user("user message")])
            .session(session)
            .request(|request| request.late_messages = Some(Arc::new(inbox)));
        play.run(is_streamed).await
    }

    /// A reply that comes together with a message of the user.
    fn while_queuing(session: &Session, reply: impl Into<Reply>, text: &'static str) -> Reply {
        let (session, reply) = (session.clone(), reply.into());
        Reply::decide(move |_| {
            enqueue_messages(&session, text).unwrap();
            reply.clone()
        })
    }

    #[tokio::test]
    async fn test_message_injection_middleware_appends_prequeued_messages() {
        let session = Session::new();
        enqueue_messages(&session, "queued message").unwrap();
        let client = FakeClient::new([say("ok")]);
        let played = run(&client, &session, &[], false).await;
        assert_eq!(played.response().messages.last().unwrap().text(), "ok");
        assert_eq!(requests(&client), [["user message", "queued message"]]);
        assert_eq!(pending_messages(&session).unwrap(), []);
    }

    #[tokio::test]
    async fn test_message_injection_middleware_loops_when_messages_are_queued_after_call() {
        let session = Session::new();
        let first = with_conversation(say("first"), "conversation-1");
        let first = while_queuing(&session, first, "queued during call");
        let client = FakeClient::new([first]).then(say("second"));
        let played = run(&client, &session, &[], false).await;
        assert_eq!(played.response().messages.last().unwrap().text(), "second");
        assert_eq!(
            requests(&client),
            [["user message"], ["queued during call"]]
        );
        let expected = [None, Some("conversation-1".to_owned())];
        assert_eq!(conversations(&client), expected);
    }

    #[tokio::test]
    async fn test_message_injection_middleware_ignores_informational_only_function_calls() {
        let session = Session::new();
        let text = "queued after hosted tool";
        let first = while_queuing(&session, answer(vec![hosted_call()]), text);
        let client = FakeClient::new([first]).then(say("done"));
        let played = run(&client, &session, &[], false).await;
        assert_eq!(played.response().messages.last().unwrap().text(), "done");
        let [first, second] = requests(&client).try_into().unwrap();
        assert_eq!(first, ["user message"]);
        assert_eq!(second, ["user message", "", text]);
    }

    #[tokio::test]
    async fn test_message_injection_middleware_tool_enqueued_messages_wait_for_function_results() {
        let session = Session::new();
        let own = session.clone();
        let schema = json!({"type": "object"});
        let run_tool = move |_: JsonMap, context: ToolContext| {
            let active = context.session.unwrap();
            assert_eq!(active, own);
            enqueue_messages(&active, "queued from tool").unwrap();
            std::future::ready("tool result")
        };
        let inject = Tool::with_schema("inject_message", "", schema, run_tool);
        let call = Content::function_call("call-1", "inject_message", "{}");
        let client = FakeClient::new([answer(vec![call]), say("done")]);
        let played = run(&client, &session, &[inject], false).await;
        assert_eq!(played.response().messages.last().unwrap().text(), "done");
        let [first, second] = client.requests().try_into().unwrap();
        assert_eq!(texts(&first), ["user message"]);
        let kinds: Vec<_> = contents(second.messages.visible())
            .into_iter()
            .map(Content::type_name)
            .collect();
        assert_eq!(kinds, ["text", "function_call", "function_result", "text"]);
        assert_eq!(texts(&second).last().unwrap(), "queued from tool");
    }

    #[tokio::test]
    async fn test_message_injection_middleware_loops_for_streaming_pending_messages() {
        let session = Session::new();
        let text = "queued while streaming";
        let part = |text| vec![update(vec![Content::text(text)])];
        let first = while_queuing(&session, part("first"), text);
        let client = FakeClient::new([first]).then(part("second"));
        let played = run(&client, &session, &[], true).await;
        let read: Vec<String> = played
            .updates
            .iter()
            .map(ChatResponseUpdate::text)
            .collect();
        assert_eq!(read, ["first", "second"]);
        let [first, second] = requests(&client).try_into().unwrap();
        assert_eq!(first, ["user message"]);
        assert_eq!(second, ["user message", "first", text]);
    }

    #[tokio::test]
    async fn test_message_injection_middleware_streaming_ignores_informational_only_function_calls()
    {
        let session = Session::new();
        let text = "queued while streaming hosted tool";
        let first = while_queuing(&session, vec![update(vec![hosted_call()])], text);
        let client = FakeClient::new([first]).then(vec![update(vec![Content::text("done")])]);
        let played = run(&client, &session, &[], true).await;
        let read: Vec<String> = played
            .updates
            .iter()
            .map(ChatResponseUpdate::text)
            .collect();
        assert_eq!(read, ["", "done"]);
        assert_eq!(requests(&client)[1], ["user message", "", text]);
    }

    #[test]
    fn test_enqueue_messages_uses_session_state_queue() {
        let session = Session::new();
        enqueue_messages(&session, "queued message").unwrap();
        let state = session.state().unwrap();
        let queue = state[keys::LATE_MESSAGES].as_array().unwrap();
        let [message]: [Message; 1] = serde_json::from_value(json!(queue)).unwrap();
        assert_eq!(message, Message::user("queued message"));
    }
}
