//! A person reads the text of an agent, and says yes, or what must change.

mod test_single_agent_orchestration_hitl {
    use std::time::Duration;

    use agent_framework_core::BoxFuture;
    use agent_framework_core::types::Message;
    use agent_framework_durable::backend::RunPhase;
    use agent_framework_durable::durabletask::task_registry::Orchestration;
    use agent_framework_durable::orchestration::OrchestratedAgent;
    use agent_framework_durable::worker::{ActivityCall, Fault};
    use agent_framework_durable::{Backend, MemoryHub};
    use agent_framework_testkit::{FakeClient, say};
    use serde_json::{Value, json};

    use crate::history::texts;
    use crate::town::{Town, agent};

    const APPROVAL: &str = "HumanApproval";

    /// The input has the number of attempts and the time for each answer in milliseconds.
    fn review(context: &mut Orchestration<'_, '_>, input: &Value) -> anyhow::Result<Value> {
        let writer = OrchestratedAgent::new("WriterAgent")?;
        let session = writer.create_session(context)?;
        let mut order = Message::user("Write.");
        for attempt in 1..=input["attempts"].as_u64().unwrap_or(1) {
            let text = writer.run(context, &[order], &session)?.text();
            context.call_activity("notify", &text, None)?;
            context.context.set_status(json!(attempt));
            let time = Duration::from_millis(input["wait"].as_u64().unwrap_or(60_000));
            let Some((_, answer)) = context.context.wait_any_event(&[APPROVAL], time)? else {
                anyhow::bail!("Human approval timed out");
            };
            if answer["approved"] == true {
                context.call_activity("publish", &text, None)?;
                return Ok(json!(text));
            }
            order = Message::user(answer["feedback"].as_str().unwrap_or_default());
        }
        anyhow::bail!("Content could not be approved");
    }

    fn done(_: ActivityCall) -> BoxFuture<'static, Result<Value, Fault>> {
        Box::pin(std::future::ready(Ok(json!("done"))))
    }

    fn open() -> (Town, FakeClient) {
        let model = FakeClient::new([say("first"), say("second")]);
        let town = Town::open(|tasks| {
            let writer = agent("WriterAgent", &model, vec![]);
            writer.register(tasks).unwrap();
            let steps = ["notify", "publish"].map(str::to_owned);
            for step in &steps {
                tasks.activity(step, "", done).unwrap();
            }
            tasks
                .orchestration("review", "", steps, |context, input| {
                    review(context, &input)
                })
                .unwrap();
        });
        (town, model)
    }

    async fn say_to(hub: &MemoryHub, id: &str, is_approved: bool, feedback: &str) {
        let answer = json!({"approved": is_approved, "feedback": feedback});
        hub.raise(id, APPROVAL, Some(answer)).await.unwrap();
    }

    #[tokio::test]
    async fn test_agent_registered() {
        let (town, _) = open();
        assert_eq!(town.agent("WriterAgent").name(), "WriterAgent");
    }

    #[tokio::test]
    async fn test_hitl_orchestration_with_approval() {
        let (town, model) = open();
        let id = town.start("review", json!({"attempts": 3})).await;
        town.until(&id, |run| run.status == Some(json!(1))).await;
        say_to(&town.hub, &id, true, "").await;
        assert_eq!(town.output(&id).await, "first");
        assert_eq!(model.calls(), 1);
    }

    /// The program can stop for as long as the person thinks.
    #[tokio::test]
    async fn test_hitl_orchestration_with_rejection_and_feedback() {
        let (mut town, model) = open();
        let id = town.start("review", json!({"attempts": 3})).await;
        town.until(&id, |run| run.status == Some(json!(1))).await;
        town.kill_worker();
        say_to(&town.hub, &id, false, "Shorter, please.").await;
        town.start_worker();
        town.until(&id, |run| run.status == Some(json!(2))).await;
        say_to(&town.hub, &id, true, "").await;
        assert_eq!(town.output(&id).await, "second");
        let last: Vec<_> = model.requests()[1].messages.visible().cloned().collect();
        assert_eq!(texts(&last), ["Write.", "first", "Shorter, please."]);
        assert_eq!(model.calls(), 2);
    }

    #[tokio::test]
    async fn test_hitl_orchestration_timeout() {
        let (town, _) = open();
        let id = town
            .start("review", json!({"attempts": 1, "wait": 20}))
            .await;
        let end = town.end(&id).await;
        assert_eq!(end.phase, RunPhase::Failed);
        let reason = end.failure.unwrap().message;
        assert!(reason.contains("timed out"), "{reason}");
    }
}
