//! A Claude Code program that is not there. It speaks the protocol over pipes in memory, and it writes down what it gets.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard};

use agent_framework_claude::{
    ClaudeAgent, ClaudeAgentBuilder, ClaudeClient, ClaudeOptions, Launcher, Program,
    ProgramCommand, RunningProgram,
};
use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_core::{BoxFuture, Environment};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, DuplexStream, Lines, duplex, split};
use tokio::sync::watch;
use tokio::task::AbortHandle;

/// What one program does. Each prompt takes the next turn.
#[derive(Clone, Default)]
pub struct Script {
    hello: Value,
    turns: VecDeque<Vec<Value>>,
    reruns: bool,
    exit_code: i32,
}

impl Script {
    pub fn new(turns: impl IntoIterator<Item = Vec<Value>>) -> Self {
        Self {
            hello: json!({}),
            turns: turns.into_iter().collect(),
            ..Self::default()
        }
    }

    /// The first turn starts without a prompt: a call that waited for a person comes again.
    pub fn reruns(mut self) -> Self {
        self.hello = json!({ "resumes_deferred_tool": true });
        self.reruns = true;
        self
    }

    pub fn exit_code(mut self, code: i32) -> Self {
        self.exit_code = code;
        self
    }
}

#[derive(Default)]
struct Inner {
    scripts: VecDeque<Script>,
    commands: Vec<ProgramCommand>,
    seen: Vec<Value>,
    answers: Vec<Value>,
    asked_to_end: usize,
    living: usize,
}

/// Each start takes the next script.
#[derive(Clone, Default)]
pub struct FakeClaude(Arc<Mutex<Inner>>);

impl FakeClaude {
    /// One program that answers one prompt with these messages.
    pub fn saying(messages: impl IntoIterator<Item = Value>) -> Self {
        Self::default().then(Script::new([messages.into_iter().collect()]))
    }

    pub fn then(self, script: Script) -> Self {
        self.lock().scripts.push_back(script);
        self
    }

    /// The settings of an agent that sees no variable of the process.
    pub fn builder(&self) -> ClaudeAgentBuilder {
        let builder = ClaudeAgent::builder().environment(Environment::empty());
        builder.launcher(self.clone()).options(options())
    }

    pub fn agent(&self) -> ClaudeAgent {
        self.builder().build().unwrap()
    }

    pub fn client(&self) -> ClaudeClient {
        ClaudeClient::new(options()).launcher(self.clone())
    }

    /// The command of each start.
    pub fn commands(&self) -> Vec<ProgramCommand> {
        self.lock().commands.clone()
    }

    /// The texts of all prompts.
    pub fn prompts(&self) -> Vec<String> {
        let seen = self.seen("user");
        let text = |message: &Value| message["message"]["content"].as_str().unwrap().to_owned();
        seen.iter().map(text).collect()
    }

    /// The requests of a kind.
    pub fn requests(&self, subtype: &str) -> Vec<Value> {
        let requests = self.seen("control_request").into_iter();
        let requests = requests.map(|request| request["request"].clone());
        requests
            .filter(|request| request["subtype"] == subtype)
            .collect()
    }

    pub fn seen(&self, kind: &str) -> Vec<Value> {
        let inner = self.lock();
        let seen = inner.seen.iter().filter(|message| message["type"] == kind);
        seen.cloned().collect()
    }

    /// The answers to the questions of the script, in order.
    pub fn answers(&self) -> Vec<Value> {
        self.lock().answers.clone()
    }

    /// The programs that did not end.
    pub fn living(&self) -> usize {
        self.lock().living
    }

    /// How many programs did not end before somebody asked them to.
    pub fn asked_to_end(&self) -> usize {
        self.lock().asked_to_end
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.0.lock().unwrap()
    }

    fn start(&self, command: ProgramCommand) -> Result<Program> {
        let script = {
            let mut inner = self.lock();
            inner.commands.push(command);
            inner.scripts.pop_front()
        };
        let script = script.ok_or_else(|| Error::new(ErrorKind::Agent, "no such program"))?;
        self.lock().living += 1;
        let (ours, theirs) = duplex(1024);
        let (output, input) = split(theirs);
        let (ended, end) = watch::channel(None);
        let life = Life(self.clone(), ended);
        let fake = self.clone();
        let code = script.exit_code;
        let work = tokio::spawn(async move {
            let life = life;
            fake.play(ours, script).await;
            life.1.send_replace(Some(code));
        });
        Ok(Program {
            output: Box::new(output),
            input: Box::new(input),
            running: Box::new(FakeProgram {
                fake: self.clone(),
                end,
                work: work.abort_handle(),
            }),
        })
    }

    async fn play(&self, pipe: DuplexStream, mut script: Script) {
        let (read, mut write) = split(pipe);
        let mut lines = BufReader::new(read).lines();
        while let Some(message) = self.read(&mut lines).await {
            let starts = match message["type"].as_str().unwrap() {
                "user" => true,
                "control_request" => {
                    let is_hello = message["request"]["subtype"] == "initialize";
                    let content = if is_hello {
                        script.hello.clone()
                    } else {
                        json!({})
                    };
                    let response = json!({ "subtype": "success", "request_id": message["request_id"], "response": content });
                    say(
                        &mut write,
                        &json!({ "type": "control_response", "response": response }),
                    )
                    .await;
                    is_hello && script.reruns
                }
                _ => false,
            };
            if !starts {
                continue;
            }
            let turn = script.turns.pop_front().unwrap_or_default();
            let is_complete = turn.last().is_some_and(|last| last["type"] == "result");
            for message in turn {
                say(&mut write, &message).await;
                // A question waits for its answer.
                if message["type"] == "control_request" {
                    self.wait_for_answer(&mut lines).await;
                }
            }
            if !is_complete {
                // It stops in the middle.
                return;
            }
        }
    }

    async fn wait_for_answer<R: tokio::io::AsyncBufRead + Unpin>(&self, lines: &mut Lines<R>) {
        while let Some(message) = self.read(lines).await {
            if message["type"] == "control_response" {
                return;
            }
        }
    }

    async fn read<R: tokio::io::AsyncBufRead + Unpin>(
        &self,
        lines: &mut Lines<R>,
    ) -> Option<Value> {
        let line = lines.next_line().await.ok()??;
        let message: Value = serde_json::from_str(&line).unwrap();
        let mut inner = self.lock();
        if message["type"] == "control_response" {
            inner.answers.push(message["response"].clone());
        } else {
            inner.seen.push(message.clone());
        }
        Some(message)
    }
}

async fn say(write: &mut (impl AsyncWriteExt + Unpin), message: &Value) {
    // A text is a line as it is.
    let line = message
        .as_str()
        .map_or_else(|| message.to_string(), str::to_owned);
    // Nobody reads any more after a stop.
    let _ = write.write_all(format!("{line}\n").as_bytes()).await;
}

impl Launcher for FakeClaude {
    fn launch(&self, command: ProgramCommand) -> BoxFuture<'_, Result<Program>> {
        Box::pin(std::future::ready(self.start(command)))
    }
}

/// Counts a program until its end.
struct Life(FakeClaude, watch::Sender<Option<i32>>);

impl Drop for Life {
    fn drop(&mut self) {
        self.0.lock().living -= 1;
    }
}

struct FakeProgram {
    fake: FakeClaude,
    end: watch::Receiver<Option<i32>>,
    work: AbortHandle,
}

impl RunningProgram for FakeProgram {
    fn wait(&mut self) -> BoxFuture<'_, Option<i32>> {
        Box::pin(async {
            let code = self.end.wait_for(Option::is_some).await;
            code.ok().and_then(|code| *code)
        })
    }

    fn terminate(&mut self) {
        self.fake.lock().asked_to_end += 1;
        self.work.abort();
    }

    fn kill(&mut self) {
        self.work.abort();
    }
}

impl Drop for FakeProgram {
    fn drop(&mut self) {
        self.work.abort();
    }
}

/// Settings that need no program on this computer.
pub fn options() -> ClaudeOptions {
    ClaudeOptions {
        cli_path: Some("/fake/claude".into()),
        ..ClaudeOptions::default()
    }
}

/// A part of the text.
pub fn text_delta(text: &str) -> Value {
    json!({
        "type": "stream_event",
        "uuid": "event-1",
        "session_id": "session-123",
        "event": { "type": "content_block_delta", "delta": { "type": "text_delta", "text": text } },
    })
}

/// The whole message.
pub fn assistant(text: &str) -> Value {
    json!({
        "type": "assistant",
        "message": { "model": "claude-sonnet", "content": [{ "type": "text", "text": text }] },
    })
}

/// The end of a turn, with more values.
pub fn result(session: &str, more: &Value) -> Value {
    let mut result = json!({
        "type": "result",
        "subtype": "success",
        "duration_ms": 100,
        "duration_api_ms": 50,
        "is_error": false,
        "num_turns": 1,
        "session_id": session,
    });
    let more = more.as_object().unwrap().clone();
    result.as_object_mut().unwrap().extend(more);
    result
}

/// A usual turn.
pub fn turn(text: &str, session: &str) -> Vec<Value> {
    vec![
        text_delta(text),
        assistant(text),
        result(session, &json!({})),
    ]
}

/// A question of the program.
pub fn asks(id: &str, request: &Value) -> Value {
    json!({ "type": "control_request", "request_id": id, "request": request })
}

/// A message for the tools of the framework.
pub fn to_tools(id: &str, method: &str, params: &Value) -> Value {
    let message = json!({ "jsonrpc": "2.0", "id": 7, "method": method, "params": params });
    let request = json!({ "subtype": "mcp_message", "server_name": "_agent_framework_tools", "message": message });
    asks(id, &request)
}

/// A call of a tool of the framework.
pub fn calls(id: &str, tool: &str, arguments: &Value) -> Value {
    to_tools(
        id,
        "tools/call",
        &json!({ "name": tool, "arguments": arguments }),
    )
}

/// What Claude reads as the result of a call.
pub fn result_text(answer: &Value) -> &str {
    let result = &answer["response"]["mcp_response"]["result"];
    result["content"][0]["text"].as_str().unwrap()
}
