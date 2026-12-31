//! What a host answers, whole or event by event.

use agent_framework_testkit::in_time;
use axum::body::BodyDataStream;
use axum::response::Response;
use futures_util::StreamExt as _;
use http::{HeaderMap, StatusCode};
use serde_json::Value;

/// An answer that somebody read to its end.
#[derive(Debug, Clone)]
pub(crate) struct Reply {
    pub(crate) status: StatusCode,
    pub(crate) headers: HeaderMap,
    pub(crate) body: String,
}

pub(crate) async fn read(response: Response) -> Reply {
    let (parts, body) = response.into_parts();
    let body = in_time(axum::body::to_bytes(body, 1 << 26)).await.unwrap();
    Reply {
        status: parts.status,
        headers: parts.headers,
        body: String::from_utf8(body.to_vec()).unwrap(),
    }
}

/// The data of each event in a text. Its type must be the name of the event.
pub(crate) fn events(text: &str) -> Vec<Value> {
    let frames = text
        .split("\n\n")
        .filter(|frame| frame.starts_with("event: "));
    let event = |frame: &str| {
        let (name, data) = frame.split_once('\n').unwrap();
        let data: Value = serde_json::from_str(data.strip_prefix("data: ").unwrap()).unwrap();
        assert_eq!(name.strip_prefix("event: "), data["type"].as_str());
        data
    };
    frames.map(event).collect()
}

/// The types of events or items.
pub(crate) fn types(values: &[Value]) -> Vec<&str> {
    let types = values.iter().map(|value| value["type"].as_str());
    types.map(Option::unwrap).collect()
}

/// The values of this type.
pub(crate) fn of_type(values: &[Value], kind: &str) -> Vec<Value> {
    let values = values.iter().filter(|value| value["type"] == kind);
    values.cloned().collect()
}

/// An item without the fields that each item has.
pub(crate) fn bare(item: &Value) -> Value {
    let mut item = item.clone();
    let fields = item.as_object_mut().unwrap();
    fields.remove("response_id");
    fields.remove("agent_reference");
    item
}

impl Reply {
    pub(crate) fn is_stream(&self) -> bool {
        let kind = self.headers["content-type"].to_str().unwrap();
        kind.starts_with("text/event-stream")
    }

    pub(crate) fn json(&self) -> Value {
        serde_json::from_str(&self.body).unwrap()
    }

    pub(crate) fn events(&self) -> Vec<Value> {
        assert!(self.is_stream(), "{self:?}");
        events(&self.body)
    }

    /// The events of this type.
    pub(crate) fn events_of(&self, kind: &str) -> Vec<Value> {
        of_type(&self.events(), kind)
    }

    /// The last state of the answer, in both forms.
    pub(crate) fn answer(&self) -> Value {
        assert_eq!(self.status, StatusCode::OK, "{self:?}");
        if self.is_stream() {
            let last = self.events().pop().unwrap();
            let kind = last["type"].as_str().unwrap();
            assert!(
                matches!(
                    kind,
                    "response.completed" | "response.failed" | "response.incomplete"
                ),
                "{self:?}"
            );
            return last["response"].clone();
        }
        self.json()
    }

    /// The answer when it is complete.
    pub(crate) fn complete(&self) -> Value {
        let answer = self.answer();
        assert_eq!(answer["status"], "completed", "{answer}");
        answer
    }

    pub(crate) fn id(&self) -> String {
        self.answer()["id"].as_str().unwrap().to_owned()
    }

    /// The items of a complete answer.
    pub(crate) fn output(&self) -> Vec<Value> {
        self.complete()["output"].as_array().unwrap().clone()
    }

    /// The items of this type.
    pub(crate) fn output_of(&self, kind: &str) -> Vec<Value> {
        of_type(&self.output(), kind)
    }

    /// The parts of all messages.
    pub(crate) fn parts(&self) -> Vec<Value> {
        let messages = self.output_of("message").into_iter();
        let parts = messages.flat_map(|item| item["content"].as_array().unwrap().clone());
        parts.collect()
    }

    /// The part with this text.
    pub(crate) fn part(&self, text: &str) -> Value {
        let mut parts = self.parts().into_iter();
        parts.find(|part| part["text"] == text).unwrap()
    }

    pub(crate) fn text(&self) -> String {
        let parts = self.parts().into_iter();
        let texts = parts.filter_map(|part| part["text"].as_str().map(str::to_owned));
        texts.collect()
    }

    /// The code and the text of an answer that failed.
    pub(crate) fn failure(&self) -> (String, String) {
        let answer = self.answer();
        assert_eq!(answer["status"], "failed", "{answer}");
        let text = |name: &str| answer["error"][name].as_str().unwrap().to_owned();
        (text("code"), text("message"))
    }

    /// A failure that the caller can repair.
    pub(crate) fn assert_wrong(&self, text: &str) {
        let (code, message) = self.failure();
        assert_eq!(code, "invalid_prompt", "{message}");
        assert!(message.contains(text), "{message}");
    }

    /// A failure with this text somewhere in it.
    pub(crate) fn assert_failed(&self, text: &str) {
        let (_, message) = self.failure();
        assert!(message.contains(text), "{message}");
    }

    pub(crate) fn assert_failure(&self, code: &str, message: &str) {
        assert_eq!(self.failure(), (code.to_owned(), message.to_owned()));
    }

    /// A failure that says nothing about its reason.
    pub(crate) fn assert_broken(&self) {
        self.assert_failure("server_error", "An internal server error occurred.");
    }

    /// The status and the text of a request that the server refused at once.
    pub(crate) fn refusal(&self) -> (u16, String) {
        assert!(!self.is_stream(), "{self:?}");
        let text = self.json()["error"]["message"].as_str().unwrap().to_owned();
        (self.status.as_u16(), text)
    }

    pub(crate) fn assert_refused(&self, status: u16, text: &str) {
        assert_eq!(self.refusal(), (status, text.to_owned()));
    }
}

/// Reads an answer event by event.
pub(crate) struct Reader {
    body: BodyDataStream,
    text: String,
}

impl Reply {
    /// The ids of the questions in the answer. A question in a stream is in the events with the same id.
    pub(crate) fn questions(&self) -> Vec<String> {
        let items = self.answer()["output"].as_array().unwrap().clone();
        let ids = |items: &[Value]| -> Vec<String> {
            let items = of_type(items, "mcp_approval_request").into_iter();
            items
                .map(|item| item["id"].as_str().unwrap().to_owned())
                .collect()
        };
        let in_answer = ids(&items);
        if self.is_stream() {
            let events = self.events_of("response.output_item.added").into_iter();
            let items: Vec<Value> = events.map(|event| event["item"].clone()).collect();
            assert_eq!(ids(&items), in_answer);
        }
        in_answer
    }

    /// The id of the only question.
    pub(crate) fn question(&self) -> String {
        let mut questions = self.questions();
        assert_eq!(questions.len(), 1, "{self:?}");
        questions.remove(0)
    }
}

impl Reader {
    pub(crate) fn new(response: Response) -> Self {
        assert_eq!(response.status(), StatusCode::OK);
        Self {
            body: response.into_body().into_data_stream(),
            text: String::new(),
        }
    }

    /// The next event. `None` is the end.
    pub(crate) async fn next(&mut self) -> Option<Value> {
        loop {
            if let Some((frame, rest)) = self.text.split_once("\n\n") {
                let event = events(&format!("{frame}\n\n")).pop();
                let rest = rest.to_owned();
                self.text = rest;
                match event {
                    Some(event) => return Some(event),
                    None => continue,
                }
            }
            let part = in_time(self.body.next()).await?;
            self.text
                .push_str(std::str::from_utf8(&part.unwrap()).unwrap());
        }
    }

    /// Reads until an event of this type.
    pub(crate) async fn until(&mut self, kind: &str) -> Value {
        loop {
            let event = self.next().await.unwrap();
            if event["type"] == kind {
                return event;
            }
        }
    }
}
