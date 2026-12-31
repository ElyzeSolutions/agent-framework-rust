//! A text that a person must allow.

use agent_framework_testkit::FakeClient;
use agent_framework_workflows::{AgentExecutorResponse, Workflow};
use agent_framework_workflows::{Context, DataType, Executor, WorkflowBuilder, WorkflowData};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::bench::{Shop, node};

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Article {
    title: String,
    body: String,
}

impl WorkflowData for Article {
    fn data_type() -> DataType {
        DataType::named("article")
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Verdict {
    approved: bool,
    reviewer_notes: String,
}

impl WorkflowData for Verdict {
    fn data_type() -> DataType {
        DataType::named("verdict")
    }
}

pub fn article(title: &str) -> Value {
    json!({"title": title, "body": "A summary of the plan."})
}

/// Takes the article. The program sends it as plain JSON.
pub fn router(id: &str) -> Executor {
    let run = |article: Article, ctx: Context<String>| async move {
        ctx.send(format!("{}: {}", article.title, article.body));
        Ok(())
    };
    Executor::function(id, run).unwrap()
}

/// Asks a person, and gives `APPROVED` or `REJECTED` with the notes.
pub fn gate(id: &str) -> Executor {
    let verdict = |text: String, verdict: Verdict, ctx: Context<String, String>| async move {
        let word = if verdict.approved {
            "APPROVED"
        } else {
            "REJECTED"
        };
        let (title, _) = text.split_once(':').unwrap();
        let end = format!("{word} {title} ({})", verdict.reviewer_notes);
        ctx.send(end.clone());
        ctx.output(end);
        Ok(())
    };
    Executor::builder(id)
        .on(|text: String, ctx: Context<String, String>| async move {
            ctx.ask::<String, Verdict>(text);
            Ok(())
        })
        .on(
            |answer: AgentExecutorResponse, ctx: Context<String, String>| async move {
                ctx.ask::<String, Verdict>(answer.agent_response.text());
                Ok(())
            },
        )
        .on_answer(verdict)
        .build()
        .unwrap()
}

/// Router, agent and gate.
pub fn moderation(client: &FakeClient) -> Workflow {
    let (router, agent, gate) = (
        router("router"),
        node("analysis", client),
        gate("review_gate"),
    );
    let build = WorkflowBuilder::new(&router)
        .name("content_moderation")
        .output_from([&gate]);
    build.chain([&router, &agent, &gate]).build().unwrap()
}

/// Starts a run, answers its question, and gives the id of the question and the output.
pub async fn case(shop: &Shop, title: &str, approved: bool) -> (String, Vec<String>) {
    let run = shop.client.start(article(title)).await.unwrap();
    let open = shop.question(&run).await;
    assert_eq!(open.source_executor_id, "review_gate");
    let notes = if approved {
        "Looks good."
    } else {
        "Violates the policy."
    };
    let answer = json!({"approved": approved, "reviewer_notes": notes});
    let answered = shop.client.answer(&run, &open.request_id, answer).await;
    answered.unwrap();
    (open.request_id, shop.texts(&run).await)
}
