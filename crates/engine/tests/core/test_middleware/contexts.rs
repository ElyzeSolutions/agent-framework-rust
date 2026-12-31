//! What a context has at its start.

mod test_agent_context {
    use agent_framework_core::types::Message;
    use agent_framework_core::{AgentContext, Delivery, RunRequest, Session, Values};

    use super::super::{Place, agent};

    #[test]
    fn test_init_with_defaults() {
        let context = <AgentContext as Place>::new("test");
        assert_eq!(context.agent, agent());
        assert_eq!(context.request.input, [Message::user("test")]);
        assert!(context.request.session.is_none() && context.reply.is_none());
        assert!(context.metadata.all_json().is_empty());
    }

    #[test]
    fn test_init_with_custom_values() {
        let request = RunRequest {
            delivery: Delivery::Whole,
            ..RunRequest::new("test")
        };
        let mut context = AgentContext::new(agent(), request);
        context.metadata = Values::new().with_json("key", "value");
        assert_eq!(context.request.input, [Message::user("test")]);
        assert_eq!(context.request.delivery, Delivery::Whole);
        assert_eq!(context.metadata.json("key").unwrap(), "value");
    }

    #[test]
    fn test_init_with_session() {
        let session = Session::new();
        let request = RunRequest {
            session: Some(session.clone()),
            ..RunRequest::new("test")
        };
        let context = AgentContext::new(agent(), request);
        assert_eq!(context.request.session, Some(session));
        assert_eq!(context.request.input, [Message::user("test")]);
        assert!(context.metadata.all_json().is_empty());
    }
}

mod test_function_invocation_context {
    use agent_framework_core::Values;
    use serde_json::json;

    use super::super::tool_call;

    #[test]
    fn test_init_with_defaults() {
        let call = tool_call("test");
        assert_eq!(call.tool().name(), "test_function");
        assert_eq!(json!(call.arguments), json!({"name": "test"}));
        assert!(call.metadata.all_json().is_empty());
        assert!(call.output.is_none() && !call.is_approved());
    }

    #[test]
    fn test_init_with_custom_metadata() {
        let mut call = tool_call("test");
        call.metadata = Values::new().with_json("key", "value");
        assert_eq!(json!(call.arguments), json!({"name": "test"}));
        assert_eq!(json!(call.metadata.all_json()), json!({"key": "value"}));
    }
}

mod test_chat_context {
    use agent_framework_core::transcript::{MessageList, Origin, Transcript};
    use agent_framework_core::types::Message;
    use agent_framework_core::{ChatContext, ChatOptions, ChatRequest, Delivery, Values};

    use super::super::Place;

    #[test]
    fn test_init_with_defaults() {
        let context = <ChatContext as Place>::new("test");
        let messages: Vec<&Message> = context.request.messages.visible().collect();
        assert_eq!(messages, [&Message::user("test")]);
        assert!(context.metadata.all_json().is_empty());
        assert!(context.reply.is_none() && context.session.is_none());
    }

    #[test]
    fn test_init_with_custom_values() {
        let options = ChatOptions {
            temperature: Some(0.5),
            ..ChatOptions::default()
        };
        let request = ChatRequest::new(vec![Message::user("test")], options);
        let mut context = ChatContext::new(request.with_delivery(Delivery::Whole));
        context.metadata = Values::new().with_json("key", "value");
        assert_eq!(context.request.options.temperature, Some(0.5));
        assert_eq!(context.request.delivery, Delivery::Whole);
        assert_eq!(context.metadata.json("key").unwrap(), "value");
    }

    /// The list writes down which messages of the run a new message stands for. A program cannot name a wrong source, because it
    /// gives places of the list.
    #[test]
    fn test_record_message_replacement() {
        let mut run = Transcript::new();
        let source = run.push(Message::tool(Vec::new()), Origin::Run);
        let mut list: MessageList = run.for_call();
        list.replace_range(0..1, [Message::user("replacement")]);
        // The same source a second time, through the message that took its place.
        list.replace_range(0..1, [Message::user("final")]);
        assert_eq!(list.entries()[0].stands_for(), [source]);
        assert_eq!(list.entries()[0].key(), None);
        // Without a source, a message is only a new message.
        list.replace_range(1..1, [Message::user("new")]);
        assert_eq!(list.entries()[1].stands_for(), []);
        assert_eq!(run.entries().len(), 1);
    }
}
