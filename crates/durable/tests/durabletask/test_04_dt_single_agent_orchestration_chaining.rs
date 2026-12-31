//! An orchestration asks one agent two times in one conversation.

mod test_single_agent_orchestration_chaining {
    use agent_framework_core::types::Message;
    use agent_framework_durable::durabletask::task_registry::Orchestration;
    use agent_framework_durable::orchestration::OrchestratedAgent;
    use agent_framework_testkit::{FakeClient, say};
    use serde_json::{Value, json};

    use crate::history::texts;
    use crate::town::{Town, agent};

    fn chain(context: &mut Orchestration<'_, '_>, _: Value) -> anyhow::Result<Value> {
        let writer = OrchestratedAgent::new("WriterAgent")?;
        let session = writer.create_session(context)?;
        let first = writer.run(context, &[Message::user("Write.")], &session)?;
        let next = Message::user(format!("Improve: {}", first.text()));
        Ok(writer.run(context, &[next], &session)?.text().into())
    }

    fn open(answers: &[&str]) -> (Town, FakeClient) {
        let model = FakeClient::new(answers.iter().map(|text| say(*text)));
        let town = Town::open(|tasks| {
            let writer = agent("WriterAgent", &model, vec![]);
            writer.register(tasks).unwrap();
            tasks.orchestration("chain", "", [], chain).unwrap();
        });
        (town, model)
    }

    #[tokio::test]
    async fn test_agent_registered() {
        let (town, _) = open(&[]);
        assert_eq!(town.agent("WriterAgent").name(), "WriterAgent");
    }

    #[tokio::test]
    async fn test_chaining_context_preserved() {
        let (town, model) = open(&["Learn.", "Learn each day."]);
        let id = town.start("chain", json!("")).await;
        assert_eq!(town.output(&id).await, "Learn each day.");
        let last: Vec<_> = model.requests()[1].messages.visible().cloned().collect();
        assert_eq!(texts(&last), ["Write.", "Learn.", "Improve: Learn."]);
    }

    #[tokio::test]
    async fn test_multiple_orchestration_instances() {
        let (town, model) = open(&["a", "b", "c", "d"]);
        let ids = [
            town.start("chain", json!("")).await,
            town.start("chain", json!("")).await,
        ];
        for id in &ids {
            town.output(id).await;
        }
        // No conversation has messages of the other one.
        let mut sizes: Vec<_> = model
            .requests()
            .iter()
            .map(|request| request.messages.visible().count())
            .collect();
        sizes.sort_unstable();
        assert_eq!(sizes, [1, 1, 3, 3]);
    }
}
