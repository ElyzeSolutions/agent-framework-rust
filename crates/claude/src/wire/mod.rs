//! The connection to a Claude Code program: JSON lines in both directions.
//!
//! Nothing runs in the background. Who waits for a message also moves everything else: it writes what waits, and it runs the answers to
//! the questions of the program. So a dropped run stops all of it.

mod host;
mod lines;

use std::collections::{HashMap, VecDeque};
use std::io;
use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::BoxFuture;
use agent_framework_core::types::{Error, ErrorKind, JsonMap, Result};
use agent_framework_program::{self as program, GRACE, Program, RunningProgram};
use bytes::{Bytes, BytesMut};
use futures_util::future::{AbortHandle, abortable};
use futures_util::stream::{FuturesUnordered, StreamExt};
use serde_json::{Value, json};
use tokio::io::{AsyncRead, AsyncWrite, AsyncWriteExt};
use tokio::time::timeout;

pub(crate) use host::{Host, take_map, take_text};

use lines::Lines;

/// How long the program can take to answer a request. It starts its MCP servers before the first answer.
const ANSWER_TIME: Duration = Duration::from_mins(1);

type Answer = (String, Option<std::result::Result<Value, String>>);

pub(crate) struct Link {
    lines: Lines<Box<dyn AsyncRead + Send + Unpin>>,
    /// `None` after the program closed it.
    input: Option<Box<dyn AsyncWrite + Send + Unpin>>,
    outgoing: BytesMut,
    needs_flush: bool,
    running: Box<dyn RunningProgram>,
    host: Arc<Host>,
    /// The answers that this process works on, and the way to stop each one.
    answers: FuturesUnordered<BoxFuture<'static, Answer>>,
    stops: HashMap<String, AbortHandle>,
    messages: VecDeque<JsonMap>,
    /// The request that waits for its answer.
    waits_for: Option<String>,
    answer: Option<Result<JsonMap>>,
    count: u64,
    /// The state that the program told last.
    state: Option<String>,
}

impl Link {
    pub(crate) fn new(program: Program, host: Arc<Host>, line_limit: usize) -> Self {
        Self {
            lines: Lines::new(program.output, line_limit),
            input: Some(program.input),
            outgoing: BytesMut::new(),
            needs_flush: false,
            running: program.running,
            host,
            answers: FuturesUnordered::new(),
            stops: HashMap::new(),
            messages: VecDeque::new(),
            waits_for: None,
            answer: None,
            count: 0,
            state: None,
        }
    }

    pub(crate) fn host(&self) -> &Host {
        &self.host
    }

    /// Says hello. The program starts its work only after it.
    pub(crate) async fn initialize(&mut self, request: JsonMap) -> Result<()> {
        let answer = self.request(request).await?;
        // A resumed conversation can start with a call that waited for a person.
        let reruns = answer.get("resumes_deferred_tool") == Some(&Value::Bool(true));
        let told = answer.get("session_state").and_then(Value::as_str);
        if self.state.is_none() {
            self.state = if reruns { Some("running") } else { told }.map(str::to_owned);
        }
        Ok(())
    }

    /// True when the program works already, without a new prompt.
    pub(crate) fn is_busy(&self) -> bool {
        matches!(self.state.as_deref(), Some("running" | "requires_action"))
    }

    /// Sends a prompt.
    pub(crate) fn prompt(&mut self, text: &str, is_verbatim: bool) {
        let mut message = json!({
            "type": "user",
            "message": { "role": "user", "content": text },
            "parent_tool_use_id": null,
            "session_id": "default",
        });
        if is_verbatim && let Some(message) = message.as_object_mut() {
            message.insert("client_composed".to_owned(), true.into());
        }
        self.send(&message);
    }

    /// Asks the program for something and waits for the answer. Messages that come in between wait too.
    pub(crate) async fn request(&mut self, request: impl Into<Value>) -> Result<JsonMap> {
        self.count = self.count.saturating_add(1);
        let id = format!("req_{}", self.count);
        let request = request.into();
        self.send(&json!({ "type": "control_request", "request_id": id, "request": request }));
        self.waits_for = Some(id);
        self.answer = None;
        let wait = async {
            loop {
                if let Some(answer) = self.answer.take() {
                    return answer;
                }
                if !self.step().await? {
                    return Err(self.ended().await.unwrap_or_else(|| {
                        let text = "Claude Code ended before it answered.";
                        Error::new(ErrorKind::Agent, text)
                    }));
                }
            }
        };
        let answer = timeout(ANSWER_TIME, wait).await;
        self.waits_for = None;
        answer.unwrap_or_else(|_| {
            let what = request.get("subtype").and_then(Value::as_str);
            let text = format!("Control request timeout: {}", what.unwrap_or_default());
            Err(Error::new(ErrorKind::TimedOut, text))
        })
    }

    /// The next message. `None`: the program writes no more.
    pub(crate) async fn next(&mut self) -> Result<Option<JsonMap>> {
        loop {
            if let Some(message) = self.messages.pop_front() {
                return Ok(Some(message));
            }
            if !self.step().await? {
                return Ok(None);
            }
        }
    }

    /// The error of a program that ended by itself. `None` when it ended well.
    pub(crate) async fn ended(&mut self) -> Option<Error> {
        self.close_input().await;
        let code = timeout(GRACE, self.running.wait()).await.ok()?;
        let text = match code {
            Some(0) => return None,
            Some(code) => format!("Command failed with exit code {code}"),
            None => "Claude Code was ended from outside.".to_owned(),
        };
        Some(Error::new(ErrorKind::Agent, text))
    }

    /// Ends the program in order, so that it can save the conversation.
    pub(crate) async fn close(mut self) {
        self.answers.clear();
        self.close_input().await;
        // A program that still writes would wait for a reader and never end.
        let rest = async {
            while self.lines.next().await?.is_some() {}
            Ok::<_, io::Error>(())
        };
        let mut wait = self.running.wait();
        let in_order = async {
            tokio::select! {
                _ = &mut wait => true,
                rest = rest => {
                    if rest.is_ok() {
                        wait.await;
                    }
                    // Nobody can read the rest of a line that is too long.
                    rest.is_ok()
                }
            }
        };
        if timeout(GRACE, in_order).await != Ok(true) {
            program::end(self.running.as_mut()).await;
        }
    }

    /// The program reads the end of its input, and then it ends too.
    async fn close_input(&mut self) {
        if let Some(mut input) = self.input.take() {
            // The drop closes a pipe. Another kind of connection can need a word. It is no matter when the program is gone already.
            let _ = timeout(GRACE, input.shutdown()).await;
        }
    }

    /// Does one thing. `false`: the program writes no more. A drop loses nothing.
    async fn step(&mut self) -> Result<bool> {
        let writes = self.input.is_some() && (!self.outgoing.is_empty() || self.needs_flush);
        tokio::select! {
            written = write(&mut self.input, &mut self.outgoing, &mut self.needs_flush), if writes => {
                if written.is_err() {
                    // The program closed its input. What it wrote before says why.
                    self.input = None;
                    self.outgoing.clear();
                }
            }
            Some((id, answer)) = self.answers.next(), if !self.answers.is_empty() => {
                self.stops.remove(&id);
                self.reply(&id, answer);
            }
            line = self.lines.next() => match line {
                Ok(Some(line)) => self.take(&line)?,
                Ok(None) => return Ok(false),
                Err(error) => {
                    let text = format!("Failed to read from Claude Code: {error}");
                    return Err(Error::new(ErrorKind::AgentInvalidResponse, text).with_source(error));
                }
            }
        }
        Ok(true)
    }

    fn take(&mut self, line: &Bytes) -> Result<()> {
        let line = line.trim_ascii();
        // Some programs around Claude Code write their own texts.
        if !line.starts_with(b"{") {
            return Ok(());
        }
        let message: JsonMap = serde_json::from_slice(line).map_err(|error| {
            // The line stays out of the error: it can hold anything.
            let text = format!(
                "Claude Code sent a line that is not JSON, at column {}.",
                error.column()
            );
            Error::new(ErrorKind::AgentInvalidResponse, text)
        })?;
        let text = |name: &str| message.get(name).and_then(Value::as_str);
        match text("type").unwrap_or_default() {
            "control_response" => self.take_answer(&message),
            "control_request" => self.start_answer(message),
            "control_cancel_request" => {
                if let Some(stop) = text("request_id").and_then(|id| self.stops.remove(id)) {
                    stop.abort();
                }
            }
            "transcript_mirror" => {}
            _ => {
                if text("subtype") == Some("session_state_changed") {
                    self.state = text("state").map(str::to_owned);
                } else if message.get("sdk_host_only") != Some(&Value::Bool(true)) {
                    self.messages.push_back(message);
                }
            }
        }
        Ok(())
    }

    fn take_answer(&mut self, message: &JsonMap) {
        let Some(response) = message.get("response").and_then(Value::as_object) else {
            return;
        };
        let text = |name: &str| response.get(name).and_then(Value::as_str);
        // An answer that comes too late belongs to nobody.
        if self.waits_for.is_none() || text("request_id") != self.waits_for.as_deref() {
            return;
        }
        self.answer = Some(if text("subtype") == Some("error") {
            let text = text("error").unwrap_or("Unknown error").to_owned();
            Err(Error::new(ErrorKind::Agent, text))
        } else {
            let content = response.get("response").and_then(Value::as_object);
            Ok(content.cloned().unwrap_or_default())
        });
    }

    fn start_answer(&mut self, mut message: JsonMap) {
        let Some(Value::String(id)) = message.remove("request_id") else {
            return;
        };
        let request = match message.remove("request") {
            Some(Value::Object(request)) => request,
            _ => JsonMap::new(),
        };
        let host = Arc::clone(&self.host);
        let (work, stop) = abortable(async move { host.answer(request).await });
        self.stops.insert(id.clone(), stop);
        // The program does not wait any more for an answer that it stopped.
        self.answers
            .push(Box::pin(async move { (id, work.await.ok()) }));
    }

    fn reply(&mut self, id: &str, answer: Option<std::result::Result<Value, String>>) {
        let response = match answer {
            None => return,
            Some(Ok(value)) => json!({ "subtype": "success", "request_id": id, "response": value }),
            Some(Err(text)) => json!({ "subtype": "error", "request_id": id, "error": text }),
        };
        self.send(&json!({ "type": "control_response", "response": response }));
    }

    fn send(&mut self, message: &Value) {
        if self.input.is_some() {
            self.outgoing
                .extend_from_slice(message.to_string().as_bytes());
            self.outgoing.extend_from_slice(b"\n");
        }
    }
}

/// Writes a part of what waits. A drop loses nothing.
async fn write(
    input: &mut Option<Box<dyn AsyncWrite + Send + Unpin>>,
    outgoing: &mut BytesMut,
    needs_flush: &mut bool,
) -> io::Result<()> {
    let Some(input) = input else {
        return Ok(());
    };
    if outgoing.is_empty() {
        input.flush().await?;
        *needs_flush = false;
        return Ok(());
    }
    *needs_flush = true;
    if input.write_buf(outgoing).await? == 0 {
        return Err(io::ErrorKind::WriteZero.into());
    }
    Ok(())
}
