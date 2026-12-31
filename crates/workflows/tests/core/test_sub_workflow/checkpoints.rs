//! The state of an inner workflow in the checkpoints of the outer one.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use agent_framework_workflows::{
    CheckpointStorage as _, Context, DataType, Executor, InMemoryCheckpointStorage, Memory,
    RunState, SubWorkflow, SubWorkflowRequest, SubWorkflowResponse, Workflow, WorkflowBuilder,
    WorkflowData, WorkflowResult,
};
use serde::{Deserialize, Serialize};

use crate::helpers::shared;

/// A question to the outside.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Prompt {
    pub prompt: String,
}

impl WorkflowData for Prompt {
    fn data_type() -> DataType {
        DataType::named("prompt")
    }
}

fn prompt(text: impl Into<String>) -> Prompt {
    let prompt = text.into();
    Prompt { prompt }
}

/// Asks two questions, one after the other.
pub fn two_steps() -> Workflow {
    let answers = Memory::new(Vec::<String>::new());
    let kept = answers.clone();
    let start = |text: String, ctx: Context<(), bool>| async move {
        ctx.ask::<Prompt, String>(prompt(format!("First request for: {text}")));
        Ok(())
    };
    let answer = move |_: Prompt, answer: String, ctx: Context<(), bool>| {
        let count = answers.with(|answers| {
            answers.push(answer);
            answers.len()
        });
        async move {
            if count == 1 {
                ctx.ask::<Prompt, String>(prompt("Second request"));
            } else {
                ctx.output(true);
            }
            Ok(())
        }
    };
    let build = Executor::builder("two_step_executor")
        .on(start)
        .on_answer(answer)
        .keep("responses", &kept);
    WorkflowBuilder::new(build.build().unwrap())
        .build()
        .unwrap()
}

/// Gives the texts to an inner workflow, and its questions to the outside.
fn coordinate(inner: &Workflow, storage: &Arc<InMemoryCheckpointStorage>) -> Workflow {
    let waiting = Memory::new(HashMap::<String, SubWorkflowRequest>::new());
    let (asked, kept) = (waiting.clone(), waiting.clone());
    let start = |text: String, ctx: Context<String>| async move {
        ctx.send(text);
        Ok(())
    };
    let request = move |request: SubWorkflowRequest, ctx: Context<()>| {
        let question = request.question::<Prompt>().unwrap();
        waiting.with(|waiting| waiting.insert(question.prompt.clone(), request));
        ctx.ask::<Prompt, String>(question);
        async { Ok(()) }
    };
    let answer = move |asks: Prompt, answer: String, ctx: Context<SubWorkflowResponse>| {
        let request = asked.with(|asked| asked.remove(&asks.prompt));
        async move {
            let request = request.ok_or("No pending request")?;
            ctx.send(request.answer(answer)?);
            Ok(())
        }
    };
    let result = |text: String, ctx: Context<(), String>| async move {
        ctx.output(text);
        Ok(())
    };
    let done = Executor::function("result", result).unwrap();
    let coordinator = Executor::builder("checkpoint_coordinator")
        .on(start)
        .on(request)
        .on_answer(answer)
        .keep("pending_requests", &kept)
        .build()
        .unwrap();
    let inner = SubWorkflow::new("sub_workflow_executor", inner)
        .build()
        .unwrap();
    let mut build = WorkflowBuilder::new(&coordinator)
        .edge(&coordinator, &inner)
        .edge(&inner, &coordinator);
    if inner.output_types().contains(&String::data_type()) {
        build = build.edge(&inner, &done);
    }
    build.checkpoints(shared(storage)).build().unwrap()
}

/// The one question of a run: its id and its text.
fn only_question(result: &WorkflowResult) -> (String, String) {
    let requests = result.requests();
    assert_eq!(requests.len(), 1, "{requests:?}");
    let text = requests[0].data.get::<Prompt>().unwrap().prompt;
    (requests[0].request_id.clone(), text)
}

async fn last_checkpoint(storage: &InMemoryCheckpointStorage, workflow: &Workflow) -> String {
    let all = storage.list(workflow.name()).await.unwrap();
    let last = all.into_iter().max_by_key(|one| one.iteration_count);
    last.unwrap().checkpoint_id
}

#[tokio::test]
async fn test_sub_workflow_checkpoint_restore_no_duplicate_requests() {
    let storage = Arc::new(InMemoryCheckpointStorage::new());
    let build = || coordinate(&two_steps(), &storage);
    let first = build();
    let result = first.run("test_value".to_owned()).await.unwrap();
    let (id, _) = only_question(&result);

    let second = build();
    let checkpoint = last_checkpoint(&storage, &first).await;
    let result = second.resume().checkpoint(checkpoint).await.unwrap();
    assert_eq!(only_question(&result).0, id);
    let result = second.resume().answer(id, "first_answer".to_owned()).await;
    assert_eq!(only_question(&result.unwrap()).1, "Second request");
}

#[tokio::test]
async fn test_sub_workflow_checkpoint_restore_preserves_sub_workflow_state() {
    let storage = Arc::new(InMemoryCheckpointStorage::new());
    let build = || coordinate(&two_steps(), &storage);
    let first = build();
    let result = first.run("test_value".to_owned()).await.unwrap();
    let (id, _) = only_question(&result);
    let result = first.resume().answer(id, "first_answer".to_owned()).await;
    let (id, _) = only_question(&result.unwrap());

    let second = build();
    let checkpoint = last_checkpoint(&storage, &first).await;
    let result = second.resume().checkpoint(checkpoint).await.unwrap();
    assert_eq!(only_question(&result).0, id);
    let result = second.resume().answer(id, "second_answer".to_owned()).await;
    let result = result.unwrap();
    assert_eq!(result.requests().len(), 0);
    assert_eq!(result.final_state(), Some(RunState::Idle));
}

/// One part of a fan-in is there at once, the other one needs an answer.
fn half_full() -> Workflow {
    let fast = |text: String, ctx: Context<String>| async move {
        ctx.send(format!("{text}-fast"));
        Ok(())
    };
    let fast = Executor::function("fan_in_fast", fast).unwrap();
    let ask = |text: String, ctx: Context<String>| async move {
        ctx.ask::<Prompt, String>(prompt(text));
        Ok(())
    };
    let answer = |_: Prompt, answer: String, ctx: Context<String>| async move {
        ctx.send(answer);
        Ok(())
    };
    let ask = Executor::builder("fan_in_ask").on(ask).on_answer(answer);
    let ask = ask.build().unwrap();
    let join = |mut texts: Vec<String>, ctx: Context<(), String>| async move {
        texts.sort_unstable();
        ctx.output(texts.join(", "));
        Ok(())
    };
    let join = Executor::function("fan_in_joiner", join).unwrap();
    let build = WorkflowBuilder::new(&fast)
        .edge(&fast, &ask)
        .fan_in([&fast, &ask], &join);
    build.build().unwrap()
}

#[tokio::test]
async fn test_sub_workflow_checkpoint_restore_preserves_partially_filled_fan_in() {
    let storage = Arc::new(InMemoryCheckpointStorage::new());
    let first = coordinate(&half_full(), &storage);
    first.run("seed".to_owned()).await.unwrap();

    let second = coordinate(&half_full(), &storage);
    let checkpoint = last_checkpoint(&storage, &first).await;
    let result = second.resume().checkpoint(checkpoint).await.unwrap();
    let (id, _) = only_question(&result);
    let result = second.resume().answer(id, "answered".to_owned()).await;
    let outputs = result.unwrap().outputs::<String>();
    assert_eq!(outputs, ["answered, seed-fast"]);
}

type Numbers = BTreeMap<String, i64>;

/// Asks for a number.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Ask {
    field: String,
    data: Numbers,
}

impl WorkflowData for Ask {
    fn data_type() -> DataType {
        DataType::named("ask")
    }
}

fn asker(field: &'static str) -> Executor {
    let ask = move |data: Numbers, ctx: Context<Numbers>| async move {
        let field = field.to_owned();
        ctx.ask::<Ask, i64>(Ask { field, data });
        Ok(())
    };
    let answer = |asked: Ask, answer: i64, ctx: Context<Numbers>| async move {
        let mut data = asked.data;
        data.insert(asked.field, answer);
        ctx.send(data);
        Ok(())
    };
    let build = Executor::builder(format!("ask_{field}"));
    build.on(ask).on_answer(answer).build().unwrap()
}

/// Two questions at once inside, then a third one outside.
fn siblings() -> Workflow {
    let fork = |data: Numbers, ctx: Context<Numbers>| async move {
        ctx.send(data);
        Ok(())
    };
    let fork = Executor::function("fork", fork).unwrap();
    let join = |parts: Vec<Numbers>, ctx: Context<(), Numbers>| async move {
        ctx.output(parts.into_iter().flatten().collect::<Numbers>());
        Ok(())
    };
    let join = Executor::function("join", join).unwrap();
    let (a, b, c) = (asker("a"), asker("b"), asker("c"));
    let build = WorkflowBuilder::new(&fork).fan_out(&fork, [&a, &b]);
    let inner = build.fan_in([&a, &b], &join).build().unwrap();
    let inner = SubWorkflow::new("sub_workflow", &inner).propagate_requests();
    let inner = inner.build().unwrap();
    let finish = |data: Numbers, ctx: Context<(), Numbers>| async move {
        ctx.output(data);
        Ok(())
    };
    let finish = Executor::function("finish", finish).unwrap();
    let build = WorkflowBuilder::new(&inner).name("siblings");
    build.edge(&inner, &c).edge(&c, &finish).build().unwrap()
}

/// The open questions: field and id.
fn questions(result: &WorkflowResult) -> BTreeMap<String, String> {
    let requests = result.requests().into_iter();
    let fields = requests.map(|one| {
        let field = one.data.get::<Ask>().unwrap().field;
        (field, one.request_id.clone())
    });
    fields.collect()
}

fn names(questions: &BTreeMap<String, String>) -> Vec<&str> {
    questions.keys().map(String::as_str).collect()
}

#[tokio::test]
async fn test_sub_workflow_checkpoint_restore_clears_answered_sibling_requests() {
    let storage = Arc::new(InMemoryCheckpointStorage::new());
    let first = siblings();
    let run = first.run(Numbers::new()).storage(shared(&storage));
    let asked = questions(&run.await.unwrap());
    assert_eq!(names(&asked), ["a", "b"]);

    let second = siblings();
    let run = second.resume().storage(shared(&storage));
    let run = run.checkpoint(first.new_checkpoint_id().unwrap());
    let run = run.answer(&asked["a"], 1_i64).answer(&asked["b"], 2_i64);
    let asked = questions(&run.await.unwrap());
    assert_eq!(names(&asked), ["c"]);

    let third = siblings();
    let run = third.resume().storage(shared(&storage));
    let run = run.checkpoint(second.new_checkpoint_id().unwrap());
    let result = run.answer(&asked["c"], 3_i64).await.unwrap();
    let wanted = [("a", 1), ("b", 2), ("c", 3)].map(|(name, value)| (name.to_owned(), value));
    assert_eq!(result.outputs::<Numbers>(), [Numbers::from(wanted)]);
    assert_eq!(result.requests().len(), 0);
    assert_eq!(result.final_state(), Some(RunState::Idle));
}

#[tokio::test]
async fn test_sub_workflow_checkpoint_restore_clears_cancelled_sibling_requests() {
    let storage = Arc::new(InMemoryCheckpointStorage::new());
    let first = siblings();
    let run = first.run(Numbers::new()).storage(shared(&storage));
    let asked = questions(&run.await.unwrap());
    assert_eq!(names(&asked), ["a", "b"]);

    let second = siblings();
    let run = second.resume().storage(shared(&storage));
    let run = run.checkpoint(first.new_checkpoint_id().unwrap());
    let result = run.cancel(asked.into_values()).await.unwrap();
    assert_eq!(result.requests().len(), 0);
    assert_eq!(result.final_state(), Some(RunState::Idle));
    assert_eq!(second.open_requests(), []);
    let inner = second.graph().executor("sub_workflow").unwrap();
    assert_eq!(inner.workflow().unwrap().open_requests(), []);
    let last = storage.latest(second.name()).await.unwrap().unwrap();
    assert_eq!(last.pending_request_info_events.len(), 0);
}
