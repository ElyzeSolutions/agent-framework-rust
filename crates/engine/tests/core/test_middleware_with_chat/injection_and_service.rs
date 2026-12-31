//! Messages that wait in the session, and the conversation that the service keeps.

mod test_chat_middleware {
    use std::sync::{Arc, Mutex};

    use agent_framework_core::{ChatContext, MiddlewareSet, Session, from_fn};
    use agent_framework_engine::{
        LOCAL_HISTORY_CONVERSATION, LoopAnswer, SessionInbox, enqueue_messages,
    };
    use agent_framework_testkit::{FakeClient, Play, Reply, options, say};

    use super::super::*;

    type Seen = Arc<Mutex<Vec<Option<String>>>>;

    /// Looks at the conversation of each answer, as the loop sees it.
    fn observes(seen: &Seen) -> MiddlewareSet {
        let seen = Arc::clone(seen);
        let observe = from_fn(move |context: &mut ChatContext, next| {
            let seen = Arc::clone(&seen);
            Box::pin(async move {
                next.run(context).await?;
                context.change_reply(|reply| {
                    reply.map_response(move |response| {
                        seen.lock().unwrap().push(response.conversation_id.clone());
                        Ok(response)
                    })
                });
                Ok(())
            })
        });
        MiddlewareSet::new().with_chat(observe)
    }

    async fn run(
        client: &FakeClient,
        session: &Session,
        middleware: MiddlewareSet,
        is_streamed: bool,
    ) -> LoopAnswer {
        let inbox = SessionInbox::new(session);
        let play = Play::new(client, options(&[]))
            .messages(vec![Message::user("user message")])
            .session(session)
            .middleware(middleware)
            .request(|request| request.late_messages = Some(Arc::new(inbox)));
        play.run(is_streamed).await.end.unwrap()
    }

    /// A history that saves after each model call marks the answer. The mark reaches the loop and never the caller or the session.
    #[tokio::test]
    async fn test_message_injection_middleware_streaming_preserves_inner_continuation_state() {
        let seen = Seen::default();
        let mark = from_fn(|context: &mut ChatContext, next| {
            Box::pin(async move {
                next.run(context).await?;
                context.change_reply(|reply| {
                    reply.map_response(|response| {
                        Ok(with_conversation(response, LOCAL_HISTORY_CONVERSATION))
                    })
                });
                Ok(())
            })
        });
        let session = Session::new();
        let client = FakeClient::default();
        let answer = run(&client, &session, observes(&seen).with_chat(mark), true).await;
        let expected = [Some(LOCAL_HISTORY_CONVERSATION.to_owned())];
        assert_eq!(*seen.lock().unwrap(), expected);
        assert_eq!(answer.response.conversation_id, None);
        assert_eq!(session.service_id(), None);
    }

    #[tokio::test]
    async fn test_message_injection_middleware_streaming_keeps_service_conversation_id_external() {
        let seen = Seen::default();
        let session = Session::new();
        let id = "service-conversation";
        let client = FakeClient::new([with_conversation(say("done"), id)]);
        let answer = run(&client, &session, observes(&seen), true).await;
        assert_eq!(*seen.lock().unwrap(), [Some(id.to_owned())]);
        assert_eq!(answer.response.conversation_id.as_deref(), Some(id));
        assert_eq!(session.service_id().unwrap(), id);
    }

    /// The service names a conversation, a message comes in, and the last answer names none.
    async fn without_id_at_the_end(is_streamed: bool) -> (LoopAnswer, Session) {
        let session = Session::new();
        let own = session.clone();
        let first = Reply::decide(move |_| {
            enqueue_messages(&own, "queued after first call").unwrap();
            with_conversation(say("first"), "service-conversation")
        });
        let client = FakeClient::new([first]).then(say("second"));
        let answer = run(&client, &session, MiddlewareSet::new(), is_streamed).await;
        assert_eq!(client.calls(), 2);
        (answer, session)
    }

    #[tokio::test]
    async fn test_message_injection_middleware_streaming_clears_conversation_id_when_final_call_has_none()
     {
        let (answer, session) = without_id_at_the_end(true).await;
        assert_eq!(answer.response.conversation_id, None);
        assert_eq!(session.service_id(), None);
    }

    #[tokio::test]
    async fn test_message_injection_middleware_conversation_id_matches_across_streaming_modes() {
        let (streamed, _) = without_id_at_the_end(true).await;
        let (whole, session) = without_id_at_the_end(false).await;
        assert_eq!(
            streamed.response.conversation_id,
            whole.response.conversation_id
        );
        assert_eq!(session.service_id(), None);
    }
}
