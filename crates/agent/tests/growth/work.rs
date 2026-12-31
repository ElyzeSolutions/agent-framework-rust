//! One run of an agent after a stored conversation.

use std::sync::Arc;

use agent_framework_agent::{ChatAgent, SessionHistory};
use agent_framework_compaction::{CompactionProvider, SlidingWindowStrategy};
use agent_framework_core::types::{Content, FunctionCall, Message, Result, Role};
use agent_framework_core::{
    AgentExt, BoxFuture, Compaction, ContextProvider, History, HistoryStore, Session, Turn,
};
use agent_framework_testkit::{FakeClient, Reply, answer, in_time, say, tool, update};
use futures_util::StreamExt;
use tokio::runtime::Builder;

/// What the counted run does.
pub(crate) struct Work {
    messages: usize,
    calls: usize,
    updates: usize,
    saves_each_call: bool,
    has_context: bool,
    compaction: Compaction,
    /// Hides messages of the stored history after the run.
    hides_stored: bool,
}

impl Work {
    /// A run after a conversation of so many messages.
    pub(crate) fn after(messages: usize) -> Self {
        Self {
            messages,
            calls: 0,
            updates: 1,
            saves_each_call: false,
            has_context: false,
            compaction: Compaction::default(),
            hides_stored: false,
        }
    }

    pub(crate) fn with_calls(mut self, calls: usize) -> Self {
        self.calls = calls;
        self
    }

    pub(crate) fn with_updates(mut self, updates: usize) -> Self {
        self.updates = updates;
        self
    }

    pub(crate) fn saves_each_call(mut self) -> Self {
        self.saves_each_call = true;
        self
    }

    pub(crate) fn with_context(mut self) -> Self {
        self.has_context = true;
        self
    }

    pub(crate) fn hides_stored(mut self) -> Self {
        self.hides_stored = true;
        self
    }

    pub(crate) fn with_compaction(mut self, compaction: Compaction) -> Self {
        self.compaction = compaction;
        self
    }

    fn agent(&self) -> ChatAgent {
        let calls = (0..self.calls).map(|number| {
            let call = FunctionCall::new(format!("new{number}"), "work", "{}");
            Reply::from(answer(vec![call.into()]))
        });
        let last: Reply = if self.updates > 1 {
            let updates = (0..self.updates).map(|_| update(vec![Content::text("word ")]));
            updates.collect::<Vec<_>>().into()
        } else {
            say("the answer").into()
        };
        let mut agent = ChatAgent::builder(FakeClient::new(calls.chain([last])))
            .provider(History::new(SessionHistory::new()))
            .tools(tool("work", &[], |_| "worked".to_owned()))
            .compaction(self.compaction.clone())
            .tool_loop(|config| config.limits.model_calls = 1_000)
            .save_each_call(self.saves_each_call);
        if self.has_context {
            agent = agent.provider(Facts);
        }
        if self.hides_stored {
            let window = Arc::new(SlidingWindowStrategy::new(12).unwrap());
            agent = agent.provider(CompactionProvider::new().with_after(window));
        }
        agent.build().unwrap()
    }
}

/// Adds one message to each run.
struct Facts;

impl ContextProvider for Facts {
    fn id(&self) -> &'static str {
        "facts"
    }

    fn before_run<'a>(&'a self, turn: &'a mut Turn) -> BoxFuture<'a, Result<()>> {
        turn.add_messages("facts", [Message::user("I am in Bern.")]);
        Box::pin(async { Ok(()) })
    }
}

/// Turns with a tool call: four messages each.
fn older(count: usize) -> Vec<Message> {
    let message = |place: usize| {
        let id = format!("old{}", place / 4);
        match place % 4 {
            0 => Message::user(format!("question {place}")),
            1 => {
                let call = FunctionCall::new(id, "work", "{\"place\": \"Bern\"}");
                Message::new(Role::ASSISTANT, vec![call.into()])
            }
            2 => Message::tool(vec![Content::function_result(id, "a result of a tool")]),
            _ => Message::assistant(format!("answer {place}")),
        }
    };
    (0..count).map(message).collect()
}

/// The allocations of one run.
pub(crate) fn count(work: &Work) -> u64 {
    let runtime = Builder::new_current_thread().enable_all().build().unwrap();
    let (agent, session) = (work.agent(), Session::new());
    let store = SessionHistory::new();
    let older = older(work.messages);
    let save = store.save(&session, &older);
    runtime.block_on(save).unwrap();
    // The first run prepares things that stay for all later ones.
    let first = Work::after(0);
    let warm_up = first.agent();
    runtime.block_on(async {
        warm_up.run("go").await.unwrap();
    });
    if work.hides_stored {
        // The first run hides most messages. The question is what each later one costs.
        let earlier = work.agent();
        runtime.block_on(async {
            earlier.run("go").session(&session).await.unwrap();
        });
    }
    let counted = allocation_counter::measure(|| {
        runtime.block_on(in_time(async {
            let mut stream = agent.run("go").session(&session).stream();
            while let Some(update) = stream.next().await {
                update.unwrap();
            }
            stream.finish().await.unwrap();
        }));
    });
    counted.count_total
}
