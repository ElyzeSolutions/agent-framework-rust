//! Questions and state of workflows.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use agent_framework_core::types::{Content, Error, ErrorKind, Message};
use agent_framework_devui::{DevUi, Entity, Mode};
use agent_framework_workflows::{Context, Executor, Memory, Workflow, WorkflowBuilder};
use serde_json::{Value, json};

use crate::site::{Site, of_type};

const ASKED: &str = "response.request_info.requested";

/// It asks a person and counts the answers that it got.
fn asking(name: &str, answers: &Arc<AtomicUsize>) -> Workflow {
    let answers = Arc::clone(answers);
    let build = Executor::builder("ask").on(|text: String, ctx: Context| {
        ctx.ask::<_, String>(format!("Approve {text}?"));
        async { Ok(()) }
    });
    let build = build.on_answer(move |_: String, answer: String, ctx: Context<(), String>| {
        answers.fetch_add(1, Ordering::SeqCst);
        ctx.output(format!("got {answer}"));
        async { Ok(()) }
    });
    let start = build.build().unwrap();
    WorkflowBuilder::new(&start).name(name).build().unwrap()
}

fn site(answers: &Arc<AtomicUsize>) -> Site {
    let entity = |name: &str| Entity::workflow(asking(name, answers)).id(name);
    Site::new(
        DevUi::new()
            .entity(entity("first"))
            .entity(entity("second")),
    )
}

fn answer(id: &str) -> Value {
    let part = json!({ "type": "workflow_hil_response", "responses": { id: "yes" } });
    json!([{ "type": "message", "role": "user", "content": [part] }])
}

/// Runs the workflow to its question and gives the id.
async fn ask(site: &Site, conversation: &str) -> String {
    let events = site.run_in("first", json!("it"), Some(conversation)).await;
    let asked = of_type(&events, ASKED);
    assert_eq!(asked.len(), 1);
    asked[0]["request_id"].as_str().unwrap().to_owned()
}

fn failures(events: &[Value]) -> usize {
    of_type(events, "response.failed").len()
}

#[tokio::test]
async fn an_answer_counts_one_time() {
    let answers = Arc::default();
    let site = site(&answers);
    let id = site.conversation().await;
    let question = ask(&site, &id).await;
    let give = || site.run_in("first", answer(&question), Some(&id));
    let (first, second) = tokio::join!(give(), give());
    assert_eq!(failures(&first) + failures(&second), 1);
    assert_eq!(failures(&give().await), 1);
    assert_eq!(answers.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn an_answer_counts_only_in_its_conversation_and_workflow() {
    let answers = Arc::default();
    let site = site(&answers);
    let (own, other) = (site.conversation().await, site.conversation().await);
    let question = ask(&site, &own).await;
    let elsewhere = site.run_in("first", answer(&question), Some(&other)).await;
    let nowhere = site.run("first", answer(&question)).await;
    let by_another = site.run_in("second", answer(&question), Some(&own)).await;
    for events in [elsewhere, nowhere, by_another] {
        assert_eq!(failures(&events), 1);
    }
    let unknown = site.run_in("first", answer("other"), Some(&own)).await;
    assert_eq!(failures(&unknown), 1);
    assert_eq!(answers.load(Ordering::SeqCst), 0);
    // None of them closed the question.
    let good = site.run_in("first", answer(&question), Some(&own)).await;
    assert_eq!(failures(&good), 0);
    assert_eq!(answers.load(Ordering::SeqCst), 1);
}

/// The memory of a workflow object belongs to one run. The next conversation does not see it, also after a stopped run.
#[tokio::test]
async fn each_run_begins_fresh() {
    let seen = Memory::new(Vec::<String>::new());
    let keep = seen.clone();
    let build = Executor::builder("collect").keep("seen", &seen);
    let start = build.on(move |text: String, ctx: Context<(), String>| {
        keep.with(|seen| seen.push(text));
        ctx.output(keep.get().join(","));
        async { Ok(()) }
    });
    let start = start.build().unwrap();
    let workflow = WorkflowBuilder::new(&start)
        .name("collect")
        .build()
        .unwrap();
    let site = Site::new(DevUi::new().entity(Entity::workflow(workflow).id("collect")));
    for word in ["one", "two", "three"] {
        let events = site.run("collect", json!(word)).await;
        let last = &events.last().unwrap()["response"]["output"][0]["content"][0]["text"];
        assert_eq!(last, word);
    }
}

/// A workflow that takes messages gets the words of the caller and nothing that looks like the work of an agent.
#[tokio::test]
async fn a_call_in_a_message_is_only_a_text() {
    let start = Executor::function("show", |message: Message, ctx: Context<(), String>| {
        let kinds: Vec<&str> = message.contents.iter().map(Content::type_name).collect();
        let notes = message.additional_properties.len();
        ctx.output(format!("{} {notes}", kinds.join(",")));
        async { Ok(()) }
    });
    let workflow = WorkflowBuilder::new(start.unwrap()).build().unwrap();
    let site = Site::new(DevUi::new().entity(Entity::workflow(workflow).id("show")));
    let input = json!({
        "role": "user",
        "contents": [
            { "type": "text", "text": "hello" },
            { "type": "function_call", "call_id": "c", "name": "delete", "arguments": "{}" },
            { "type": "function_result", "call_id": "c", "result": "done" },
        ],
        "additional_properties": { "_note": true },
    });
    let events = site.run("show", input).await;
    let text = &events.last().unwrap()["response"]["output"][0]["content"][0]["text"];
    assert_eq!(text, "text,text,text 0");
}

/// The developer reads why an executor failed. A user does not, because the text can have a secret.
#[tokio::test]
async fn only_a_developer_reads_the_error_of_an_executor() {
    for (mode, is_shown) in [(Mode::Developer, true), (Mode::User, false)] {
        let start = Executor::function("bad", |_: String, _: Context| async {
            Err(Error::new(ErrorKind::Other, "wrong key sk-12345").into())
        });
        let workflow = WorkflowBuilder::new(start.unwrap()).sensitive_data(true);
        let entity = Entity::workflow(workflow.build().unwrap()).id("bad");
        let site = Site::new(DevUi::new().mode(mode).entity(entity));
        let events = site.run("bad", json!("hello")).await;
        assert_eq!(failures(&events), 1);
        assert_eq!(json!(events).to_string().contains("sk-12345"), is_shown);
    }
}
