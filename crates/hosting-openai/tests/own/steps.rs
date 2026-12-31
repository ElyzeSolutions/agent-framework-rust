//! The steps of a workflow in an answer.

use agent_framework_core::types::{Message, Result};
use agent_framework_hosting::AgentState;
use agent_framework_hosting_openai::responses::{ResponsesServer, ResponsesSettings, StepRule};
use agent_framework_workflows::{Context, Executor, WorkflowAgent, WorkflowBuilder};
use serde_json::{Value, json};

use crate::site::Site;

/// Two steps. What the first one gives to the second one is not in the answer.
fn site(steps: StepRule) -> Site {
    let state = AgentState::from_factory_each_time("report", async || -> Result<WorkflowAgent> {
        let find = |_: Vec<Message>, ctx: Context<String>| async move {
            ctx.send("private note".to_owned());
            Ok(())
        };
        let find = Executor::function("find", find)?;
        let write = |_: String, ctx: Context<(), String>| async move {
            ctx.output("Ready".to_owned());
            Ok(())
        };
        let write = Executor::function("write", write)?;
        let flow = WorkflowBuilder::new(&find)
            .name("report")
            .edge(&find, &write);
        flow.build()?.as_agent().build()
    });
    let server = ResponsesServer::new(state).settings(ResponsesSettings {
        steps,
        ..ResponsesSettings::default()
    });
    Site::new(|rule, limits| server.router(rule, limits))
}

fn kinds(answer: &Value) -> Vec<String> {
    let items = answer["output"].as_array().unwrap().iter();
    let names = items.map(|item| {
        let name = item["executor_id"].as_str().unwrap_or("message");
        assert_eq!(item["status"], "completed", "{item}");
        name.to_owned()
    });
    names.collect()
}

#[tokio::test]
async fn a_program_decides_what_the_caller_sees_of_the_steps() {
    for (rule, expected) in [
        (StepRule::Hide, vec!["message"]),
        (StepRule::Show, vec!["find", "write", "message"]),
        (StepRule::ShowResults, vec!["find", "write", "message"]),
    ] {
        for streams in [false, true] {
            let body = json!({"input": "Hi", "stream": streams});
            let answer = site(rule).post("/responses", &body).await;
            let has_note = answer.text.contains("private note");
            assert_eq!(has_note, rule == StepRule::ShowResults, "{}", answer.text);
            let done = if streams {
                answer.events().last().unwrap()["response"].clone()
            } else {
                answer.json()
            };
            assert_eq!(kinds(&done), expected);
            let last = done["output"].as_array().unwrap().last().unwrap();
            assert_eq!(last["content"][0]["text"], "Ready");
            if rule == StepRule::ShowResults {
                assert_eq!(done["output"][0]["result"], "private note");
            }
        }
    }
}

/// An official client adds the whole output of an answer to its next input.
#[tokio::test]
async fn a_caller_can_send_an_answer_with_steps_back() {
    let site = site(StepRule::Show);
    let first = site
        .post("/responses", &json!({"input": "Hi"}))
        .await
        .json();
    let mut input = first["output"].as_array().unwrap().clone();
    input.push(json!({"role": "user", "content": "Again"}));
    let next = site
        .post("/responses", &json!({"input": input}))
        .await
        .json();
    let path = format!("/responses/{}/input_items", next["id"].as_str().unwrap());
    let kept = site.send("GET", &path, "").await.json();
    let kept = kept["data"].as_array().unwrap();
    assert_eq!(kept.len(), 2, "{kept:?}");
    assert!(
        kept.iter().all(|item| item["type"] == "message"),
        "{kept:?}"
    );
}
