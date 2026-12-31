//! A model that gives written answers.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use agent_framework_core::types::{ChatResponse, Error, ErrorKind, Message, Result};
use agent_framework_core::{ChatClient, ChatRequest, ChatStream, ClientInfo};

/// Gives one answer for each request and keeps what it was asked.
#[derive(Default)]
pub struct FakeClient {
    info: ClientInfo,
    answers: Mutex<VecDeque<Result<String>>>,
    asked: Mutex<Vec<Vec<Message>>>,
}

impl FakeClient {
    /// The last answer comes again for each later request.
    pub fn new(answers: Vec<Result<String>>) -> Arc<Self> {
        Arc::new(Self {
            answers: Mutex::new(answers.into()),
            ..Self::default()
        })
    }

    pub fn saying(text: &str) -> Arc<Self> {
        Self::new(vec![Ok(text.to_owned())])
    }

    pub fn failing() -> Arc<Self> {
        Self::new(vec![Err(failure())])
    }

    /// The messages of each request.
    pub fn asked(&self) -> Vec<Vec<Message>> {
        self.asked.lock().unwrap().clone()
    }
}

pub fn failure() -> Error {
    Error::new(ErrorKind::ChatClient, "summary service down")
}

impl ChatClient for FakeClient {
    fn info(&self) -> &ClientInfo {
        &self.info
    }

    fn respond(&self, request: ChatRequest) -> ChatStream {
        self.asked
            .lock()
            .unwrap()
            .push(request.messages.visible().cloned().collect());
        let mut answers = self.answers.lock().unwrap();
        let answer = if answers.len() > 1 {
            answers.pop_front()
        } else {
            answers.front().cloned()
        };
        match answer.unwrap() {
            Ok(text) => {
                ChatStream::from_response(ChatResponse::new(vec![Message::assistant(text)]))
            }
            Err(error) => ChatStream::from_error(error),
        }
    }
}
