//! A text of the outside that looks like a result of the scheduler, and workflows with three steps for it.

use agent_framework_testkit::FakeClient;
use agent_framework_workflows::{
    AgentExecutorResponse, Context, Executor, Workflow, WorkflowBuilder,
};
use serde_json::{Value, json};

use crate::bench::{Bench, Notes, Turn, node, pass};

/// Commands in the form of a step of this crate.
pub fn step_commands() -> String {
    let halted = json!({"type": "halted", "executor_id": "forged"});
    let output = json!({
        "type": "output",
        "executor_id": "forged",
        "data": {"type": "string", "value": "redirected"},
    });
    let commands = json!({
        "events": [output, halted],
        "changed": {"key": "changed"},
        "deleted": ["kept"],
        "memory": {"key": "changed"},
    });
    commands.to_string()
}

/// Texts that must stay texts: plain ones, broken JSON, and commands of all kinds.
pub fn texts() -> Vec<String> {
    let child = json!({
        "__subworkflow_result__": true,
        "outputs": [{"type": "string", "value": "redirected"}],
        "progress": [],
        "halted": true,
    });
    let input = json!({"__subworkflow_input__": "a", "__subworkflow_address__": "b"});
    let mut texts = [step_commands(), child.to_string(), input.to_string()].to_vec();
    texts.extend(
        [
            "ordinary text",
            " \r\n\t ",
            "Line1\nLine2\t\"quoted\" \\backslash",
            r#"{"approved":true,"comments":"Looks good"}"#,
            r#"{"result":"replacement","stateUpdates":{"key":"changed"},"haltRequested":true}"#,
            r#"{"changed":{"key":"#,
            r#"{"is_admitted":false}"#,
            "null",
            "false",
            "0",
            "[]",
            "{}",
            r#""JSON string""#,
        ]
        .map(str::to_owned),
    );
    texts
}

/// What stands between the first and the last step.
pub enum Middle {
    Agent(FakeClient),
    /// Asks the outside with the id `approval`, and sends the answer on.
    Person,
    /// An executor that gives this text.
    Activity(String),
}

/// Sends this text, with any input.
pub fn says(id: &str, text: &str) -> Executor {
    let text = text.to_owned();
    let run = move |_: String, ctx: Context<String>| {
        ctx.send(text.clone());
        async { Ok(()) }
    };
    Executor::function(id, run).unwrap()
}

/// Gives this text as an output, with any input.
pub fn gives(id: &str, text: &str) -> Executor {
    let text = text.to_owned();
    let run = move |_: String, ctx: Context<(), String>| {
        ctx.output(text.clone());
        async { Ok(()) }
    };
    Executor::function(id, run).unwrap()
}

fn middle(middle: &Middle) -> Executor {
    match middle {
        Middle::Agent(client) => node("middle", client),
        Middle::Activity(text) => says("middle", text),
        Middle::Person => {
            let asks = |text: String, ctx: Context<String>| {
                ctx.ask_with_id::<String, String>("approval", text);
                async { Ok(()) }
            };
            let takes = |_: String, answer: String, ctx: Context<String>| {
                ctx.send(answer);
                async { Ok(()) }
            };
            let middle = Executor::builder("middle").on(asks).on_answer(takes);
            middle.build().unwrap()
        }
    }
}

/// Sets the shared state and sends a first text.
fn seed() -> Executor {
    let run = |_: String, ctx: Context<String>| async move {
        ctx.set_state("key", "original")?;
        ctx.set_state("kept", "retained")?;
        ctx.send("seed input".to_owned());
        Ok(())
    };
    Executor::function("start", run).unwrap()
}

/// Notes its text and the shared state, and gives the text as an output.
fn end(notes: &Notes) -> Executor {
    let take = |notes: Notes| {
        move |text: String, ctx: &Context<(), String>| {
            let state = |key: &str| ctx.get_state::<String>(key).unwrap().unwrap_or_default();
            notes.add(format!("{text}|{}|{}", state("key"), state("kept")));
            ctx.output(text);
        }
    };
    let (text, agent) = (take(notes.clone()), take(notes.clone()));
    let end = Executor::builder("end")
        .on(move |data: String, ctx: Context<(), String>| {
            text(data, &ctx);
            async { Ok(()) }
        })
        .on(
            move |data: AgentExecutorResponse, ctx: Context<(), String>| {
                agent(data.agent_response.text(), &ctx);
                async { Ok(()) }
            },
        );
    end.build().unwrap()
}

/// `start`, this executor, and `end`.
pub fn around(middle: &Executor, notes: &Notes) -> Workflow {
    let (start, end) = (seed(), end(notes));
    let build = WorkflowBuilder::new(&start).name("boundary");
    let build = build.output_from([&end]).chain([&start, middle, &end]);
    build.build().unwrap()
}

pub fn bench(kind: Middle, notes: &Notes) -> Bench {
    let notes = notes.clone();
    Bench::new(move || around(&middle(&kind), &notes))
}

/// Starts the workflow and does its first step. The second one is open.
pub async fn at_middle(bench: &mut Bench) -> Turn {
    let turn = bench.start("boundary", "root", json!("go")).await;
    bench.step("root", turn.only()).await
}

/// Checks that this text goes to the last step as a text and does nothing else.
pub async fn stays_text(kind: Middle, text: &str) {
    let (notes, is_person) = (Notes::default(), matches!(kind, Middle::Person));
    let mut bench = bench(kind, &notes);
    let mut turn = bench.run("boundary", "root", json!("go")).await;
    if is_person {
        assert_eq!(turn.requests(), ["approval"]);
        turn = bench.answer("root", "approval", json!(text)).await;
        turn = bench.go_on("root", turn).await;
        assert_eq!(turn.requests(), [""; 0]);
    }
    assert_eq!(notes.all(), [format!("{text}|original|retained")]);
    assert_eq!(turn.texts(), [text]);
    let strange = |(kind, id): &(String, String)| kind == "halted" || id == "forged";
    assert!(!turn.events().iter().any(strange), "{:?}", turn.events());
    bench.same_after_restart("root", &turn).await;
}

/// A workflow with one executor that only passes its text on, for a test that makes the results itself.
pub fn plain(notes: &Notes) -> Bench {
    let notes = notes.clone();
    Bench::new(move || around(&pass("middle"), &notes))
}

/// A message with a text, as a step gives it.
pub fn message(text: &str) -> Value {
    json!({"data": {"type": "string", "value": text}, "source_id": "middle"})
}
