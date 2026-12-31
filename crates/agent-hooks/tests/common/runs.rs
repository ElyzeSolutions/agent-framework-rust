//! Agents for the tests, and what a run gave.

use std::sync::{Arc, Mutex};

use agent_framework_agent::{ChatAgent, SessionHistory};
use agent_framework_agent_hooks::{AgentHooks, blocked, sdk};
use agent_framework_core::types::{
    AgentResponse, AgentResponseUpdate, ChatResponse, Content, Error, FunctionCall, Result,
};
use agent_framework_core::{Agent, History, MiddlewareSet, Run, Session, Tool};
use agent_framework_testkit::{FakeClient, answer, contents, in_time, tool};
use futures_util::StreamExt;
use sdk::Interceptor;
use serde_json::Value;

/// The hooks with one interceptor.
pub fn hooks(interceptor: impl Interceptor + 'static) -> MiddlewareSet {
    AgentHooks::new()
        .interceptor(interceptor)
        .middleware()
        .unwrap()
}

pub fn agent(client: &FakeClient, middleware: MiddlewareSet) -> ChatAgent {
    let builder = ChatAgent::builder(client.clone());
    builder.middleware(middleware).build().unwrap()
}

/// An agent with the weather tool.
pub fn weather_agent(
    client: &FakeClient,
    weather: &Weather,
    middleware: MiddlewareSet,
) -> ChatAgent {
    let builder = ChatAgent::builder(client.clone()).tools(weather.tool.clone());
    builder.middleware(middleware).build().unwrap()
}

/// A tool, and the places that somebody asked it for.
pub struct Weather {
    pub tool: Tool,
    places: Arc<Mutex<Vec<String>>>,
}

impl Weather {
    pub fn new() -> Self {
        let places = Arc::<Mutex<Vec<String>>>::default();
        let copy = Arc::clone(&places);
        let tool = tool("weather_tool", &["location"], move |arguments| {
            let place = arguments["location"].as_str().unwrap().to_owned();
            let text = format!("weather in {place}");
            copy.lock().unwrap().push(place);
            text
        });
        Self { tool, places }
    }

    pub fn places(&self) -> Vec<String> {
        self.places.lock().unwrap().clone()
    }
}

/// The model asks for the weather.
pub fn asks_weather(place: &str) -> ChatResponse {
    asks(
        "call_1",
        "weather_tool",
        &format!(r#"{{"location": "{place}"}}"#),
    )
}

/// The model calls a tool.
pub fn asks(id: &str, name: &str, arguments: &str) -> ChatResponse {
    answer(vec![FunctionCall::new(id, name, arguments).into()])
}

/// What the caller of a run got.
pub struct Ended {
    /// The updates of a stream.
    pub updates: Vec<AgentResponseUpdate>,
    pub end: Result<AgentResponse>,
}

impl Ended {
    /// The answer. The updates of a stream say the same.
    pub fn answer(self, is_streamed: bool) -> AgentResponse {
        let answer = self.end.unwrap();
        if is_streamed {
            // `text()` puts a space between two parts of a message, and a stream has them one after the other.
            let texts =
                |parts: Vec<&Content>| parts.into_iter().filter_map(Content::as_text).collect();
            let updates = self.updates.iter().flat_map(|one| &one.contents);
            let (updates, whole): (String, String) =
                (texts(updates.collect()), texts(contents(&answer.messages)));
            assert_eq!(updates, whole);
        }
        answer
    }

    /// The error. The caller got no update before it.
    pub fn error(self) -> Error {
        assert_eq!(self.updates, []);
        self.end.unwrap_err()
    }

    /// The reason of the hook that ended the run.
    pub fn reason(self) -> String {
        reason_of(&self.error())
    }
}

/// The reason of the hook that made this error.
pub fn reason_of(error: &Error) -> String {
    let block = blocked(error).unwrap_or_else(|| panic!("no block: {error}"));
    block.record.verdict.reason.clone().unwrap_or_default()
}

/// Reads a run to its end, as updates or as one answer.
pub async fn play<A: Agent + ?Sized>(run: Run<'_, A>, is_streamed: bool) -> Ended {
    if !is_streamed {
        return Ended {
            updates: Vec::new(),
            end: in_time(run).await,
        };
    }
    let mut stream = run.stream();
    let mut updates = Vec::new();
    while let Some(update) = in_time(stream.next()).await {
        updates.extend(update);
    }
    Ended {
        updates,
        end: in_time(stream.finish()).await,
    }
}

/// A history in the session with its own name.
pub fn history(id: &'static str) -> History {
    History::new(SessionHistory::with_id(id))
}

/// The texts of a history in the session.
pub fn stored(session: &Session, id: &str) -> Vec<String> {
    let state = Value::Object(session.state().unwrap());
    let messages = state[id]["messages"].as_array().cloned();
    let texts = messages.unwrap_or_default().into_iter().map(|message| {
        let contents = message["contents"].as_array().cloned().unwrap_or_default();
        let texts = contents.iter().filter_map(|one| one["text"].as_str());
        texts.collect::<String>()
    });
    texts.collect()
}
