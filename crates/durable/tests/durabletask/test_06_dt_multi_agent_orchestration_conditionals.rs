//! The structured answer of one agent decides about the next step.

mod test_multi_agent_orchestration_conditionals {
    use agent_framework_core::types::Message;
    use agent_framework_core::{BoxFuture, ChatOptions, ResponseFormat};
    use agent_framework_durable::durabletask::task_registry::Orchestration;
    use agent_framework_durable::orchestration::OrchestratedAgent;
    use agent_framework_durable::worker::{ActivityCall, Fault};
    use agent_framework_testkit::{FakeClient, say};
    use serde_json::{Value, json};

    use crate::town::{Town, agent};

    /// Asks an agent for JSON.
    fn value(context: &mut Orchestration<'_, '_>, name: &str, text: &str) -> anyhow::Result<Value> {
        let agent = OrchestratedAgent::new(name)?;
        let session = agent.create_session(context)?;
        let options = ChatOptions {
            response_format: Some(ResponseFormat::JsonObject),
            ..ChatOptions::default()
        };
        let request = agent.request(context, &[Message::user(text)], options)?;
        let answer = agent.ask(context, &request, &session)?;
        Ok(answer.value.unwrap_or_default())
    }

    fn triage(context: &mut Orchestration<'_, '_>, input: &Value) -> anyhow::Result<Value> {
        let letter = input["email_content"].as_str().unwrap_or_default();
        let found = value(context, "SpamDetectionAgent", letter)?;
        if found["is_spam"] == true {
            return context.call_activity("handle_spam_email", &found["reason"], None);
        }
        let draft = value(context, "EmailAssistantAgent", letter)?;
        context.call_activity("send_email", &draft["response"], None)
    }

    fn step(
        before: &'static str,
    ) -> impl Fn(ActivityCall) -> BoxFuture<'static, Result<Value, Fault>> {
        move |call| {
            let text = format!("{before}: {}", call.input.as_str().unwrap());
            Box::pin(std::future::ready(Ok(json!(text))))
        }
    }

    fn open() -> (Town, FakeClient) {
        let finder = FakeClient::new([
            say(r#"{"is_spam": true, "reason": "an offer"}"#),
            say(r#"{"is_spam": false, "reason": ""}"#),
        ]);
        let writer = FakeClient::new([say(r#"{"response": "See you."}"#)]);
        let town = Town::open(|tasks| {
            for (name, model) in [
                ("SpamDetectionAgent", &finder),
                ("EmailAssistantAgent", &writer),
            ] {
                agent(name, model, vec![]).register(tasks).unwrap();
            }
            let steps = ["handle_spam_email", "send_email"];
            tasks
                .activity(steps[0], "", step("Email marked as spam"))
                .unwrap();
            tasks.activity(steps[1], "", step("Email sent")).unwrap();
            let steps = steps.map(str::to_owned);
            tasks
                .orchestration("triage", "", steps, |context, input| {
                    triage(context, &input)
                })
                .unwrap();
        });
        (town, writer)
    }

    #[tokio::test]
    async fn test_agents_registered() {
        let (town, _) = open();
        for name in ["SpamDetectionAgent", "EmailAssistantAgent"] {
            assert_eq!(town.agent(name).name(), name);
        }
    }

    #[tokio::test]
    async fn test_conditional_branching() {
        let (town, writer) = open();
        let letter = |text: &str| json!({"email_id": "1", "email_content": text});
        let id = town.start("triage", letter("Buy now!")).await;
        assert_eq!(town.output(&id).await, "Email marked as spam: an offer");
        assert_eq!(writer.calls(), 0);
        let id = town.start("triage", letter("Our meeting?")).await;
        assert_eq!(town.output(&id).await, "Email sent: See you.");
        assert_eq!(writer.calls(), 1);
    }
}
