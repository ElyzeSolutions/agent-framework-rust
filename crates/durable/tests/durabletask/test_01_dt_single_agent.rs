//! One agent and its conversations.

mod test_single_agent {
    use agent_framework_core::ChatRequest;
    use agent_framework_core::types::Message;
    use agent_framework_testkit::{FakeClient, Reply, say};

    use crate::town::{Town, agent, ask};

    /// The answer has all that the model got.
    fn open() -> Town {
        let retell = |request: &ChatRequest| {
            let texts: Vec<_> = request.messages.visible().map(Message::text).collect();
            say(texts.join("|"))
        };
        let model = FakeClient::new(std::iter::repeat_n(Reply::decide(retell), 5));
        Town::open(|tasks| agent("Joker", &model, vec![]).register(tasks).unwrap())
    }

    #[tokio::test]
    async fn test_agent_registration() {
        assert_eq!(open().agent("Joker").name(), "Joker");
    }

    #[tokio::test]
    async fn test_single_interaction() {
        let town = open();
        let joker = town.agent("Joker");
        let answer = ask(&joker, &joker.create_session(), "A short joke.").await;
        assert_eq!(answer.text(), "A short joke.");
    }

    #[tokio::test]
    async fn test_conversation_continuity() {
        let town = open();
        let joker = town.agent("Joker");
        let session = joker.create_session();
        ask(&joker, &session, "cats").await;
        let answer = ask(&joker, &session, "funnier").await;
        assert_eq!(answer.text(), "cats|cats|funnier");
    }

    #[tokio::test]
    async fn test_multiple_sessions() {
        let town = open();
        let joker = town.agent("Joker");
        let (dogs, birds) = (joker.create_session(), joker.create_session());
        assert_ne!(dogs.address().unwrap(), birds.address().unwrap());
        assert_eq!(ask(&joker, &dogs, "dogs").await.text(), "dogs");
        assert_eq!(ask(&joker, &birds, "birds").await.text(), "birds");
    }
}
