//! A model with a script. The first word of the person says what it does.

use std::sync::atomic::{AtomicU64, Ordering};

use agent_framework_core::types::{
    ChatResponseUpdate, Content, Error, ErrorKind, FinishReason, FunctionCall, Role, UsageDetails,
};
use agent_framework_core::{ChatClient, ChatRequest, ChatStream, ClientInfo};
use agent_framework_testkit::{FakeClient, Reply};
use serde_json::json;

/// No answer may have this text. It stands for the reason of a failure, which is only for the log.
const SECRET: &str = "connection to 10.1.2.3 refused, key sk-secret";

/// A clone is the same model.
#[derive(Clone, Default)]
pub(crate) struct Model(FakeClient);

impl Model {
    /// How many requests did not end yet.
    pub(crate) fn open_requests(&self) -> usize {
        self.0.open_requests()
    }
}

impl ChatClient for Model {
    fn info(&self) -> &ClientInfo {
        self.0.info()
    }

    fn respond(&self, request: ChatRequest) -> ChatStream {
        // All prepared answers are the same, so it does not matter which request takes which one.
        self.0.clone().then(Reply::decide(play)).respond(request)
    }
}

fn play(request: &ChatRequest) -> Reply {
    let messages = request.messages.entries().iter();
    let messages: Vec<_> = messages.map(|entry| &entry.message).collect();
    let Some(last) = messages.last() else {
        return say("Nobody said something.");
    };
    let mut results = last.contents.iter().filter_map(Content::as_function_result);
    if let Some(result) = results.next() {
        return say(&format!("Result: {}", result.text()));
    }
    let text = last.text();
    let (word, rest) = text.split_once(' ').unwrap_or((&text, ""));
    match word {
        "say" => say(rest),
        "weather" => call("get_weather", &json!({"city": rest})),
        "delete" => call("delete_file", &json!({"path": rest})),
        "work" => call("work", &json!({})),
        "locate" => call("locate", &json!({})),
        // The caller brings this tool.
        "theirs" => call("their_tool", &json!({"text": rest})),
        "both" => Reply::Updates(vec![
            update(vec![Content::text("Let me look. ")]),
            update(vec![
                function("get_weather", &json!({"city": "Bern"})),
                function("get_weather", &json!({"city": "Basel"})),
            ]),
            end(FinishReason::TOOL_CALLS),
        ]),
        "history" => {
            let people = messages.iter().filter(|message| message.role == Role::USER);
            let texts: Vec<_> = people.map(|message| message.text()).collect();
            say(&texts.join(" | "))
        }
        "look" => {
            let kinds = last.contents.iter().map(|content| {
                let media = content.media_type().unwrap_or("no type");
                format!("{} ({media})", content.type_name())
            });
            say(&kinds.collect::<Vec<_>>().join(", "))
        }
        "options" => {
            let options = &request.options;
            say(&format!(
                "{:?} {:?}",
                options.temperature, options.max_tokens
            ))
        }
        "think" => Reply::Updates(vec![
            update(vec![Content::reasoning("Let me ")]),
            update(vec![Content::reasoning("think.")]),
            update(vec![Content::text(rest)]),
            end(FinishReason::STOP),
        ]),
        "cut" => Reply::Updates(vec![
            update(vec![Content::text(rest)]),
            end(FinishReason::LENGTH),
        ]),
        "long" => {
            let count = rest.parse::<usize>().unwrap_or(1);
            let parts = (0..count).map(|number| update(vec![Content::text(format!("{number} "))]));
            Reply::Updates(parts.chain([end(FinishReason::STOP)]).collect())
        }
        "forever" => Reply::Silent(vec![update(vec![Content::text("I begin.")])]),
        "break" => Reply::Broken(vec![update(vec![Content::text("I begin.")])], failure()),
        "fail" => Reply::Broken(Vec::new(), failure()),
        _ => say(&format!("You said: {text}")),
    }
}

fn failure() -> Error {
    Error::new(ErrorKind::ChatClient, SECRET)
}

fn update(contents: Vec<Content>) -> ChatResponseUpdate {
    agent_framework_testkit::update(contents)
}

/// The last part of an answer, with its counts.
fn end(reason: FinishReason) -> ChatResponseUpdate {
    let usage = UsageDetails::new()
        .with(UsageDetails::INPUT, 10)
        .with(UsageDetails::OUTPUT, 5)
        .with(UsageDetails::TOTAL, 15);
    let mut end = update(vec![Content::usage(usage)]);
    end.finish_reason = Some(reason);
    end
}

/// Says the text word by word.
fn say(text: &str) -> Reply {
    let words = text.split_inclusive(' ');
    let words = words.map(|word| update(vec![Content::text(word)]));
    Reply::Updates(words.chain([end(FinishReason::STOP)]).collect())
}

fn function(name: &str, arguments: &serde_json::Value) -> Content {
    static CALLS: AtomicU64 = AtomicU64::new(1);
    let id = format!("call_{}", CALLS.fetch_add(1, Ordering::Relaxed));
    FunctionCall::new(id, name, arguments.to_string()).into()
}

fn call(name: &str, arguments: &serde_json::Value) -> Reply {
    let call = update(vec![function(name, arguments)]);
    Reply::Updates(vec![call, end(FinishReason::TOOL_CALLS)])
}
