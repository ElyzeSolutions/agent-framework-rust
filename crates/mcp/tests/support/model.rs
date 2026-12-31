//! A client for a model with prepared answers.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use agent_framework_core::types::{ChatResponse, Content, Error, Message, Role};
use agent_framework_core::{ChatClient, ChatRequest, ChatStream, ClientInfo, ResponseStream};

#[derive(Default)]
struct State {
    info: ClientInfo,
    answers: Mutex<VecDeque<Result<ChatResponse, Error>>>,
    requests: Mutex<Vec<ChatRequest>>,
}

#[derive(Clone, Default)]
pub struct FakeModel(Arc<State>);

impl FakeModel {
    /// A model that gives this answer to each request.
    pub fn new(contents: Vec<Content>) -> Self {
        let mut response = ChatResponse::from(Message::new(Role::ASSISTANT, contents));
        response.model = Some("test-model".into());
        Self::with_response(response)
    }

    pub fn text(text: &str) -> Self {
        Self::new(vec![Content::text(text)])
    }

    pub fn with_response(response: ChatResponse) -> Self {
        let model = Self::default();
        model.0.answers.lock().unwrap().push_back(Ok(response));
        model
    }

    pub fn failing(error: Error) -> Self {
        let model = Self::default();
        model.0.answers.lock().unwrap().push_back(Err(error));
        model
    }

    pub fn client(&self) -> Arc<dyn ChatClient> {
        Arc::new(self.clone())
    }

    pub fn requests(&self) -> Vec<ChatRequest> {
        self.0.requests.lock().unwrap().clone()
    }

    pub fn last(&self) -> ChatRequest {
        self.requests().pop().expect("no request")
    }
}

impl ChatClient for FakeModel {
    fn info(&self) -> &ClientInfo {
        &self.0.info
    }

    fn respond(&self, request: ChatRequest) -> ChatStream {
        self.0.requests.lock().unwrap().push(request);
        let mut answers = self.0.answers.lock().unwrap();
        let answer = if answers.len() > 1 {
            answers.pop_front()
        } else {
            answers.front().cloned()
        };
        match answer.expect("no answer") {
            Ok(response) => ResponseStream::from_response(response),
            Err(error) => ResponseStream::from_error(error),
        }
    }
}
