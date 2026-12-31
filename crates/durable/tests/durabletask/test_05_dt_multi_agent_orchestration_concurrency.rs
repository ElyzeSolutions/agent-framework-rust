//! An orchestration asks two agents at the same time.

mod test_multi_agent_orchestration_concurrency {
    use agent_framework_core::ChatOptions;
    use agent_framework_core::types::Message;
    use agent_framework_durable::durabletask::task_registry::Orchestration;
    use agent_framework_durable::orchestration::{AgentCall, OrchestratedAgent, ask_all};
    use agent_framework_testkit::{FakeClient, say};
    use serde_json::{Value, json};

    use crate::town::{Town, agent};

    const NAMES: [&str; 2] = ["PhysicistAgent", "ChemistAgent"];

    fn both(context: &mut Orchestration<'_, '_>, input: &Value) -> anyhow::Result<Value> {
        let question = [Message::user(input.as_str().unwrap_or_default())];
        let mut calls = Vec::new();
        for name in NAMES {
            let agent = OrchestratedAgent::new(name)?;
            let session = agent.create_session(context)?;
            let request = agent.request(context, &question, ChatOptions::default())?;
            calls.push(AgentCall::new(agent, request, session));
        }
        let answers = ask_all(context, &calls)?;
        let texts = answers.iter().map(|answer| answer.response.text());
        Ok(texts.collect::<Vec<_>>().into())
    }

    fn open() -> Town {
        Town::open(|tasks| {
            for name in NAMES {
                let model = FakeClient::new([say(format!("{name} 1")), say(format!("{name} 2"))]);
                agent(name, &model, vec![]).register(tasks).unwrap();
            }
            tasks
                .orchestration("both", "", [], |context, input| both(context, &input))
                .unwrap();
        })
    }

    #[tokio::test]
    async fn test_agents_registered() {
        let town = open();
        for name in NAMES {
            assert_eq!(town.agent(name).name(), name);
        }
    }

    #[tokio::test]
    async fn test_different_prompts() {
        let town = open();
        for (prompt, round) in [("What is temperature?", 1), ("Explain molecules.", 2)] {
            let id = town.start("both", json!(prompt)).await;
            let wanted = NAMES.map(|name| format!("{name} {round}"));
            assert_eq!(town.output(&id).await, json!(wanted));
        }
    }
}
