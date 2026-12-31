//! Workflows that search, cite, wait and go on.

use agent_framework_core::types::{AgentResponse, AgentResponseUpdate, Content, Message, Role};
use agent_framework_foundry_hosting::WorkflowTurn;
use agent_framework_foundry_hosting_responses::ResponsesRequest;
use agent_framework_workflows::{
    Context, DataValue, Executor, Workflow, WorkflowAgent, WorkflowBuilder,
};
use serde_json::{Value, json};

use super::cites::{assistant, page, result_with, says, search_result, update};
use super::flows::{Flows, Notes, broken};
use super::signal::{AtEnd, Signal};
use super::{content, text};

pub(crate) const QUERY: &str = "kestrel";
pub(crate) const FINAL: &str = "Final answer";

/// An executor that sends itself the next number.
fn round(name: &str, start: &Executor) -> WorkflowBuilder {
    WorkflowBuilder::new(start).name(name).edge(start, start)
}

pub(crate) fn tool_message(call_id: &str) -> Message {
    Message::new(Role::TOOL, vec![search_result(call_id)])
}

pub(crate) fn say(text: &str) -> Message {
    Message::assistant(text)
}

/// Reads a number from the text.
pub(crate) fn count_turn(
    request: &ResponsesRequest,
) -> agent_framework_core::types::Result<WorkflowTurn> {
    let count: i64 = request
        .input_text()
        .parse()
        .map_err(|_| broken("no number"))?;
    Ok(WorkflowTurn::input(count))
}

/// Flows whose input is a number.
pub(crate) fn counted(make: impl Fn() -> Workflow + Send + Sync + 'static) -> Flows {
    Flows::new(make).parse(count_turn)
}

pub(crate) fn found() -> Value {
    json!({"file_id": "file_1", "filename": "notes.txt", "score": 0.9, "text": "Result"})
}

/// A search at the provider: the call is in one round, and the result in the next one.
#[derive(Clone)]
pub(crate) struct Search {
    pub(crate) tool: &'static str,
    pub(crate) is_structured: bool,
    pub(crate) is_unmatched: bool,
    pub(crate) fails: bool,
    pub(crate) effects: Notes,
    pub(crate) result_gate: Signal,
}

impl Search {
    pub(crate) fn new(tool: &'static str) -> Self {
        Self {
            tool,
            is_structured: false,
            is_unmatched: false,
            fails: false,
            effects: Notes::default(),
            result_gate: Signal::given(),
        }
    }

    pub(crate) fn flow(&self) -> Workflow {
        let own = self.clone();
        let step = move |step: i64, ctx: Context<i64, DataValue>| {
            let own = own.clone();
            async move { Ok(own.step(step, &ctx).await?) }
        };
        let start = Executor::function("split-native-search", step).unwrap();
        round("native-search", &start).build().unwrap()
    }

    fn is_file_search(&self) -> bool {
        self.tool == "file_search"
    }

    async fn step(
        &self,
        step: i64,
        ctx: &Context<i64, DataValue>,
    ) -> agent_framework_core::types::Result<()> {
        if step == 0 {
            self.result_gate.wait().await;
        }
        self.effects.add(step.to_string());
        let start = if self.is_file_search() { "fs_" } else { "ws_" };
        let id = format!("{start}{}", "a".repeat(48));
        let action = json!({"type": "search", "query": QUERY});
        let (kind, field, value, status) = match (step, self.is_file_search()) {
            (0, true) => {
                let result = json!({"results": [found()]});
                ("search_tool_result", "result", result, "completed")
            }
            (0, false) => {
                let result = json!({"action": action});
                ("search_tool_result", "result", result, "completed")
            }
            (_, true) => {
                let arguments = json!({"queries": [QUERY]});
                ("search_tool_call", "arguments", arguments, "in_progress")
            }
            (_, false) => ("search_tool_call", "arguments", action, "in_progress"),
        };
        if step == 0 && self.fails {
            ctx.output(DataValue::new(say("uncommitted output")));
            return Err(broken("The search result superstep failed."));
        }
        let part = content(json!({
            "type": kind, "call_id": id, "tool_name": self.tool, field: value, "status": status,
        }));
        ctx.output(DataValue::new(assistant(vec![part])));
        if step != 0 {
            if self.is_structured {
                ctx.output(DataValue::new(json!({"progress": "searching"})));
            }
            if !self.is_unmatched {
                ctx.send(0);
            }
        }
        Ok(())
    }
}

/// Searches in the first round and says the answer in the second one.
pub(crate) fn citing(last: Option<&'static str>) -> WorkflowBuilder {
    citing_in_steps(last, &Steps::free())
}

/// What a test sees of a round that waits.
#[derive(Clone)]
pub(crate) struct Steps {
    pub(crate) started: Signal,
    pub(crate) release: Signal,
    pub(crate) stopped: Signal,
}

impl Steps {
    pub(crate) fn new() -> Self {
        Self {
            started: Signal::default(),
            release: Signal::default(),
            stopped: Signal::default(),
        }
    }

    fn free() -> Self {
        Self {
            release: Signal::given(),
            ..Self::new()
        }
    }

    async fn pass(&self) {
        self.started.set();
        let _end = AtEnd(self.stopped.clone());
        self.release.wait().await;
    }
}

pub(crate) fn citing_in_steps(last: Option<&'static str>, steps: &Steps) -> WorkflowBuilder {
    let steps = steps.clone();
    let step = move |step: i64, ctx: Context<i64, Message>| {
        let steps = steps.clone();
        async move {
            if step != 0 {
                ctx.output(tool_message("call_1"));
                ctx.output(say("Checking."));
                ctx.send(0);
                return Ok(());
            }
            steps.pass().await;
            if let Some(last) = last {
                ctx.output(say(last));
            }
            Ok(())
        }
    };
    let start = Executor::function("citation-workflow", step).unwrap();
    round("citation-workflow", &start)
}

/// Says its number with two pages, and goes down to zero. The last round waits.
pub(crate) fn going_down(effects: &Notes, last: &Signal) -> Workflow {
    let (effects, last) = (effects.clone(), last.clone());
    let step = move |step: i64, ctx: Context<i64, Message>| {
        let (effects, last) = (effects.clone(), last.clone());
        async move {
            if step == 0 {
                last.wait().await;
            }
            effects.add(step.to_string());
            ctx.output(tool_message(&format!("call_{step}")));
            ctx.output(say(&format!("Step {step}")));
            if step != 0 {
                ctx.send(step - 1);
            }
            Ok(())
        }
    };
    let start = Executor::function("recoverable-citation", step).unwrap();
    round("recoverable-citations", &start).build().unwrap()
}

/// Says its number and what it cost, and goes down to zero. The round of number one waits.
pub(crate) fn progress(steps: &Steps) -> Workflow {
    let steps = steps.clone();
    let step = move |step: i64, ctx: Context<i64, AgentResponse>| {
        let steps = steps.clone();
        async move {
            if step == 1 {
                steps.pass().await;
            }
            let mut answer = AgentResponse::new(vec![say(&step.to_string())]);
            let count =
                json!({"input_token_count": 1, "output_token_count": 1, "total_token_count": 2});
            answer.usage_details = Some(serde_json::from_value(count)?);
            ctx.output(answer);
            if step != 0 {
                ctx.send(step - 1);
            }
            Ok(())
        }
    };
    let start = Executor::function("progress", step).unwrap();
    round("progress", &start).build().unwrap()
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Pages {
    Two,
    /// More pages than an answer can have.
    Many,
    /// Pages with more text than an answer can have.
    Large,
}

impl Pages {
    fn result(self) -> Content {
        let (count, title) = match self {
            Self::Two => return search_result("call_1"),
            Self::Many => (110, "Source".to_owned()),
            Self::Large => (5, "T".repeat(20_000)),
        };
        let notes = (0..count).map(|index| page(&format!("https://example.test/{index}"), &title));
        let text = super::cites::cited("Search result", notes.collect());
        result_with("call_1", vec![text])
    }
}

/// Searches when the text is `cited`, asks if it can go on, and says the answer then.
pub(crate) fn pausing(is_approval: bool, pages: Pages) -> Executor {
    let ask = move |message: String, ctx: Context<(), Message>| async move {
        if message == "cited" {
            ctx.output(Message::new(Role::TOOL, vec![pages.result()]));
        }
        ctx.output(say("Checking."));
        if is_approval {
            let call = Content::function_call("continue-call", "continue", "{}");
            let question = Content::approval_request("continue", call);
            ctx.ask_with_id::<_, Content>("continue", question);
        } else {
            ctx.ask_with_id::<_, bool>("continue", "Continue?".to_owned());
        }
        Ok(())
    };
    let end = |yes: bool| say(if yes { FINAL } else { "Stopped" });
    let decide = move |_: String, yes: bool, ctx: Context<(), Message>| async move {
        ctx.output(end(yes));
        Ok(())
    };
    let approve = move |_: Content, answer: Content, ctx: Context<(), Message>| async move {
        ctx.output(end(answer.as_approval_response().unwrap().approved));
        Ok(())
    };
    let build = Executor::builder("paused-citation").on(ask);
    let build = build.on_answer(decide).on_answer(approve);
    build.build().unwrap()
}

/// The forms of an answer that an executor gives.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Shape {
    Message,
    Chunks,
    /// The answer and then another search.
    Compound,
    EmptyPart,
}

impl Shape {
    fn values(self) -> Vec<DataValue> {
        let chunk = |part: &str| DataValue::new(says("final", part));
        match self {
            Self::Message => vec![DataValue::new(say(FINAL))],
            Self::Chunks => vec![chunk("Final "), chunk("answer")],
            Self::Compound => {
                let all = vec![say(FINAL), tool_message("output_call")];
                vec![DataValue::new(AgentResponse::new(all))]
            }
            Self::EmptyPart => vec![DataValue::new(assistant(vec![text(FINAL), text("")]))],
        }
    }
}

/// Two executors in the same round: one says the answer, the other one searches. The second one of them waits for the first one.
pub(crate) fn ordered(output_first: bool, shape: Shape) -> Workflow {
    let gate = Signal::default();
    let start = Executor::function("start", |step: i64, ctx: Context<i64>| async move {
        ctx.send(step);
        Ok(())
    });
    let part = |name: &'static str, is_first: bool, values: Vec<DataValue>| {
        let gate = gate.clone();
        let run = move |_: i64, ctx: Context<(), DataValue>| {
            let (gate, values) = (gate.clone(), values.clone());
            async move {
                if !is_first {
                    gate.wait().await;
                }
                for value in values {
                    ctx.output(value);
                }
                gate.set();
                Ok(())
            }
        };
        Executor::function(name, run).unwrap()
    };
    let start = start.unwrap();
    let last = part("final", output_first, shape.values());
    let search = vec![
        DataValue::new(tool_message("call_1")),
        DataValue::new(say("Checking.")),
    ];
    let search = part("intermediate", !output_first, search);
    let build = WorkflowBuilder::new(&start).name("ordered-citations");
    let build = build.edge(&start, &last).edge(&start, &search);
    let build = build.output_from([&last]).intermediate_from([&search]);
    build.build().unwrap()
}

/// An update of the assistant with these contents.
pub(crate) fn chunk(contents: Vec<Content>) -> AgentResponseUpdate {
    update(Role::ASSISTANT, Some("message"), contents)
}

/// A workflow in the form of an agent. Its executor remembers each run.
pub(crate) fn as_agent(heard: &Notes) -> WorkflowAgent {
    let own = heard.clone();
    let run = move |_: Vec<Message>, _: Context<(), String>| {
        own.add("run");
        std::future::ready(Ok(()))
    };
    let start = Executor::function("workflow", run).unwrap();
    super::flows::flow(&start).as_agent().build().unwrap()
}
