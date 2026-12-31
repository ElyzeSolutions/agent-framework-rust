//! What the two frameworks do in a measurement.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::long::stored_conversation;

/// One measurement: an agent, a scripted model and the runs.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Plan {
    /// The name in the table.
    pub name: String,
    /// The agent, in the form of a scenario.
    pub agent: Value,
    /// The answers of the model in one run, in the form of a scenario.
    pub answers: Vec<Value>,
    /// How the runs belong together.
    pub work: Work,
    /// The caller reads live updates.
    pub stream: bool,
    /// The number of conversations at the same time.
    pub at_once: usize,
    /// The number of threads. Python always has one.
    pub threads: usize,
    /// Runs before the clock starts.
    pub warm_up: usize,
    /// The runs go on for this time.
    pub seconds: f64,
    /// The runs end at this number, also when time is left.
    pub most_runs: usize,
}

/// How the runs of a plan belong together.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Work {
    /// Each run is the first question of a new conversation.
    New,
    /// All runs go on with one stored conversation.
    Same(Value),
    /// A run asks for an approval. Then the session and the request go through JSON text to another agent, which finishes the work.
    Approve,
}

const TOOL: &str = "get_weather";

fn agent(more: Value) -> Value {
    let mut agent = json!({
        "instructions": "Answer in a few sentences.",
        "history": "memory",
        "tools": [{
            "name": TOOL,
            "description": "Gets the weather of a city.",
            "parameters": {"type": "object", "properties": {"city": {"type": "string"}}, "required": ["city"]},
            "result": {"value": "Sunny, 21 degrees, wind 4 km/h from the west. ".repeat(6)}
        }]
    });
    if let (Some(agent), Value::Object(more)) = (agent.as_object_mut(), more) {
        agent.extend(more);
    }
    agent
}

fn call() -> Value {
    json!({"items": [{"call": {"name": TOOL, "arguments": {"city": "Bern"}}}]})
}

/// An answer of `updates` words.
fn text(updates: usize) -> Value {
    let words: Vec<String> = (0..updates).map(|word| format!("word{word} ")).collect();
    json!({"items": [{"text": words}]})
}

impl Plan {
    fn new(name: impl Into<String>, answers: Vec<Value>) -> Self {
        Self {
            name: name.into(),
            agent: agent(json!({})),
            answers,
            work: Work::New,
            stream: true,
            at_once: 1,
            threads: 1,
            warm_up: 20,
            seconds: 4.0,
            most_runs: usize::MAX,
        }
    }

    /// Goes on with a conversation of `messages` messages. The number of runs is fixed, because each run makes it longer.
    fn after(mut self, messages: usize) -> Self {
        self.work = Work::Same(stored_conversation(messages));
        self.warm_up = 5;
        self.most_runs = 50;
        self.seconds = 60.0;
        self
    }

    fn with(mut self, more: Value) -> Self {
        self.agent = agent(more);
        self
    }
}

/// The strategies of compaction, each with a limit that a conversation of 2,000 messages breaks.
fn strategies() -> [(&'static str, Value); 7] {
    [
        (
            "truncation",
            json!({"strategy": "truncation", "max_n": 400, "compact_to": 200}),
        ),
        (
            "sliding window",
            json!({"strategy": "sliding_window", "keep_last_groups": 100}),
        ),
        (
            "old tool calls out",
            json!({"strategy": "selective_tool_call", "keep_last_tool_call_groups": 20}),
        ),
        (
            "old tool results short",
            json!({"strategy": "tool_result", "keep_last_tool_call_groups": 20}),
        ),
        (
            "summary",
            json!({"strategy": "summarization", "target_count": 100, "threshold": 100}),
        ),
        (
            "token budget",
            json!({"strategy": "token_budget", "token_budget": 20_000, "strategies": [
                {"strategy": "tool_result", "keep_last_tool_call_groups": 20},
                {"strategy": "sliding_window", "keep_last_groups": 100}
            ]}),
        ),
        (
            "context window",
            json!({"strategy": "context_window", "max_context_window_tokens": 30_000, "max_output_tokens": 2_000,
                "keep_last_tool_call_groups": 20}),
        ),
    ]
}

/// Hides the old messages of the stored history after each run, so that no request has them again.
fn hides_stored() -> Value {
    json!({
        "history_settings": {"skip_excluded": true},
        "stored_history_compaction": {"after": {"strategy": "sliding_window", "keep_last_groups": 100}}
    })
}

/// All measurements of the table.
#[must_use]
pub fn plans() -> Vec<Plan> {
    let mut plans = vec![
        Plan {
            stream: false,
            ..Plan::new("one question, whole answer", vec![text(20)])
        },
        Plan::new("one question", vec![text(20)]),
        Plan::new(
            "ten tool calls, one after the other",
            (0..10).map(|_| call()).chain([text(20)]).collect(),
        ),
        Plan {
            warm_up: 2,
            ..Plan::new("an answer of 5,000 updates", vec![text(5_000)])
        },
        Plan {
            work: Work::Approve,
            ..Plan::new("an approval, across a restart", vec![call(), text(20)])
                .with(json!({"tools": [approved_tool()]}))
        },
        Plan::new("2,000 messages before", vec![text(20)]).after(2_000),
    ];
    for (name, strategy) in strategies() {
        let plan = Plan::new(format!("2,000 messages before, {name}"), vec![text(20)]);
        plans.push(plan.with(json!({"compaction": strategy})).after(2_000));
    }
    let hidden = "2,000 messages before, old ones hidden in the store";
    plans.push(
        Plan::new(hidden, vec![text(20)])
            .with(hides_stored())
            .after(2_000),
    );
    for threads in [1, 8] {
        plans.push(Plan {
            at_once: 200,
            threads,
            warm_up: 400,
            seconds: 6.0,
            ..Plan::new(
                "200 conversations at once, one tool call",
                vec![call(), text(20)],
            )
        });
    }
    plans
}

/// The same work at five lengths, to see how the cost grows.
#[must_use]
pub fn growth() -> Vec<Vec<Plan>> {
    let each_call = json!({"history_after_each_model_call": true});
    let with_context = json!({
        "history_after_each_model_call": true,
        "context": [{"kind": "messages", "messages": [{"role": "user", "text": "The user is Ana."}]}]
    });
    let mut kinds = vec![
        ("messages before", json!({}), 0),
        ("messages before, one tool call", json!({}), 1),
        (
            "messages before, one tool call, saves each call",
            each_call,
            1,
        ),
        (
            "messages before, one tool call, saves each call, with context",
            with_context,
            1,
        ),
        (
            "messages before, old ones hidden in the store",
            hides_stored(),
            0,
        ),
    ];
    let strategies = strategies().into_iter();
    kinds.extend(strategies.map(|(name, strategy)| (name, json!({"compaction": strategy}), 0)));
    let of_kind = |(name, more, calls): (&str, Value, usize)| {
        let answers: Vec<Value> = (0..calls).map(|_| call()).chain([text(20)]).collect();
        let plan = |step: usize| {
            let plan = Plan::new(name, answers.clone()).with(more.clone());
            plan.after(500 << step)
        };
        (0..5).map(plan).collect()
    };
    let mut lines: Vec<Vec<Plan>> = kinds.into_iter().map(of_kind).collect();
    let few = |name: &str, answers| Plan {
        warm_up: 2,
        most_runs: 10,
        seconds: 60.0,
        ..Plan::new(name, answers)
    };
    let no_limit = json!({"function_invocation": {"max_iterations": 400}});
    let rounds = (0..5).map(|step| {
        let calls = (0..10_usize << step).map(|_| call());
        let plan = few("tool calls in one run", calls.chain([text(20)]).collect());
        plan.with(no_limit.clone())
    });
    lines.push(rounds.collect());
    let updates = (0..5).map(|step| few("updates in one answer", vec![text(1_000 << step)]));
    lines.push(updates.collect());
    lines
}

fn approved_tool() -> Value {
    let mut tool = agent(json!({}))
        .pointer("/tools/0")
        .cloned()
        .unwrap_or_default();
    if let Some(tool) = tool.as_object_mut() {
        tool.insert("approval".to_owned(), "always_require".into());
    }
    tool
}
