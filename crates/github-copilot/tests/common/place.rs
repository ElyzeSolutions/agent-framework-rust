//! The fake program from the inside: it reads requests, answers them and plays its turns.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader, DuplexStream};
use tokio::io::{ReadHalf, WriteHalf};
use tokio::sync::{mpsc, oneshot};

use super::fake::{FakeCopilot, Step};

/// One program that runs.
pub struct Place {
    pub fake: FakeCopilot,
    pub out: mpsc::UnboundedSender<Step>,
    /// The questions without an answer.
    pub waiting: Mutex<HashMap<String, Question>>,
}

#[derive(Default)]
pub struct Question {
    is_answered: bool,
    asker: Option<oneshot::Sender<()>>,
}

pub async fn speak(mut write: WriteHalf<DuplexStream>, mut lines: mpsc::UnboundedReceiver<Step>) {
    while let Some(line) = lines.recv().await {
        let bytes = match line {
            Step::Raw(bytes) => bytes,
            Step::Say(message) => {
                let body = message.to_string();
                format!("Content-Length: {}\r\n\r\n{body}", body.len()).into_bytes()
            }
            _ => return,
        };
        if write.write_all(&bytes).await.is_err() {
            // Nobody reads any more after a stop.
            return;
        }
    }
}

pub async fn listen(place: &Arc<Place>, read: ReadHalf<DuplexStream>) {
    let mut read = BufReader::new(read);
    // The work of a program ends with it.
    let mut work = tokio::task::JoinSet::new();
    while let Some(message) = next(&mut read).await {
        let Some(method) = message["method"].as_str() else {
            // The answer to a hook.
            let id = message["id"].to_string();
            place.answered(&id, message["result"].clone());
            continue;
        };
        let params = message["params"].clone();
        let id = message["id"].clone();
        let (result, turn) = place.reply(method, &params);
        let is_silent = place.fake.lock().script.silent.contains(&method);
        if !is_silent {
            place.send(match result {
                Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
                Err(text) => {
                    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32000, "message": text } })
                }
            });
        }
        // After the reply, so that a test sees the whole step.
        let request = (method.to_owned(), params.clone());
        place.fake.note(|inner| inner.seen.requests.push(request));
        if let Some((message, turn)) = turn {
            let session = params["sessionId"].as_str().unwrap().to_owned();
            let place = Arc::clone(place);
            work.spawn(async move { place.work(&session, message.as_deref(), turn).await });
        }
    }
}

async fn next(read: &mut BufReader<ReadHalf<DuplexStream>>) -> Option<Value> {
    let mut length = 0;
    loop {
        let mut line = String::new();
        if read.read_line(&mut line).await.ok()? == 0 {
            return None;
        }
        match line.trim().split_once(": ") {
            Some((name, value)) if name.eq_ignore_ascii_case("content-length") => {
                length = value.parse().unwrap();
            }
            Some(_) => {}
            None => break,
        }
    }
    let mut body = vec![0; length];
    read.read_exact(&mut body).await.ok()?;
    Some(serde_json::from_slice(&body).unwrap())
}

type Turn = (Option<String>, Vec<Step>);

impl Place {
    fn send(&self, message: Value) {
        let _ = self.out.send(Step::Say(message));
    }

    fn reply(&self, method: &str, params: &Value) -> (Result<Value, String>, Option<Turn>) {
        let mut inner = self.fake.lock();
        if let Some(text) = inner.script.failures.get(method) {
            return (Err(text.clone()), None);
        }
        let result = match method {
            "connect" => {
                json!({ "ok": true, "protocolVersion": 4, "version": inner.script.version })
            }
            "status.get" => json!({ "version": inner.script.version, "protocolVersion": 4 }),
            "session.create" | "session.resume" => json!({ "sessionId": params["sessionId"] }),
            "session.send" => {
                let turn = inner.script.turns.pop_front();
                let turn = turn.unwrap_or_else(|| vec![super::idle().into()]);
                let count = inner.seen.requests.iter();
                let count = count.filter(|(name, _)| name == "session.send").count() + 1;
                let id = inner.script.gives_ids.then(|| format!("request-{count}"));
                let result = json!({ "messageId": id });
                return (Ok(result), Some((id, turn)));
            }
            "session.permissions.handlePendingPermissionRequest" => {
                drop(inner);
                let id = params["requestId"].as_str().unwrap();
                json!({ "success": self.answered(id, params["result"].clone()) })
            }
            "session.tools.handlePendingToolCall" => {
                drop(inner);
                let id = params["requestId"].as_str().unwrap();
                let answer = match &params["result"] {
                    Value::Null => json!({ "error": params["error"] }),
                    result => result.clone(),
                };
                json!({ "success": self.answered(id, answer) })
            }
            _ => json!({ "success": true }),
        };
        (Ok(result), None)
    }

    /// Whether the question waited.
    fn answered(&self, id: &str, answer: Value) -> bool {
        self.fake
            .note(|inner| inner.seen.answers.push((id.to_owned(), answer)));
        let mut waiting = self.waiting.lock().unwrap();
        let Some(question) = waiting.get_mut(id).filter(|one| !one.is_answered) else {
            return false;
        };
        question.is_answered = true;
        if let Some(asker) = question.asker.take() {
            let _ = asker.send(());
        }
        true
    }

    fn ask(&self, id: &str) {
        let mut waiting = self.waiting.lock().unwrap();
        waiting.insert(id.to_owned(), Question::default());
    }

    async fn until(&self, id: &str) {
        let answer = {
            let mut waiting = self.waiting.lock().unwrap();
            let question = waiting.get_mut(id).unwrap();
            if question.is_answered {
                return;
            }
            let (asker, answer) = oneshot::channel();
            question.asker = Some(asker);
            answer
        };
        let _ = answer.await;
    }

    fn tell(&self, session: &str, event: &Value) {
        let mut all = json!({
            "id": uuid::Uuid::new_v4().to_string(),
            "timestamp": "2026-01-02T03:04:05Z",
            "parentId": null,
            "data": {},
        });
        all.as_object_mut()
            .unwrap()
            .extend(event.as_object().unwrap().clone());
        let params = json!({ "sessionId": session, "event": all });
        self.send(json!({ "jsonrpc": "2.0", "method": "session.event", "params": params }));
    }

    async fn work(&self, session: &str, message: Option<&str>, turn: Vec<Step>) {
        let echo = super::event("user.message", &json!({ "messageId": message }));
        if message.is_some() && !turn.iter().any(|step| matches!(step, Step::Echo)) {
            self.tell(session, &echo);
        }
        for (number, step) in turn.into_iter().enumerate() {
            match step {
                Step::Say(event) => {
                    let id = question(&event);
                    if let Some(id) = &id {
                        self.ask(id);
                    }
                    self.tell(session, &event);
                    if let Some(id) = id {
                        self.until(&id).await;
                    }
                }
                Step::Post(event) => {
                    if let Some(id) = question(&event) {
                        self.ask(&id);
                    }
                    self.tell(session, &event);
                }
                Step::Until(id) => self.until(&id).await,
                Step::Echo => self.tell(session, &echo),
                Step::Hook(tool, arguments) => {
                    // The number of the step is the id, so that a test can find the answer.
                    let id = number.to_string();
                    self.ask(&id);
                    let input = json!({
                        "sessionId": session,
                        "timestamp": 1.0,
                        "cwd": "/work",
                        "toolName": tool,
                        "toolArgs": arguments,
                    });
                    let params =
                        json!({ "sessionId": session, "hookType": "preToolUse", "input": input });
                    self.send(json!({ "jsonrpc": "2.0", "id": number, "method": "hooks.invoke", "params": params }));
                    self.until(&id).await;
                }
                Step::Wait(notify) => notify.notified().await,
                Step::End => {
                    let _ = self.out.send(Step::End);
                }
                Step::Raw(bytes) => {
                    let _ = self.out.send(Step::Raw(bytes));
                }
            }
        }
    }
}

fn question(event: &Value) -> Option<String> {
    let is_question =
        event["type"] == "permission.requested" || event["type"] == "external_tool.requested";
    let id = event["data"]["requestId"].as_str().filter(|_| is_question);
    id.map(str::to_owned)
}
