//! An agent that says what a test wants and remembers its requests.

use std::sync::{Arc, Mutex};

use agent_framework_core::types::{AgentResponse, Error, Message, Result};
use agent_framework_core::{Agent, AgentInfo, AgentStream, ResponseStream, RunRequest};

type Script = Box<dyn Fn(usize) -> Result<AgentResponse> + Send + Sync>;

pub struct Scripted {
    info: AgentInfo,
    script: Script,
    requests: Mutex<Vec<RunRequest>>,
}

impl Scripted {
    /// The function gets the number of the run, which begins with 0.
    pub fn new(
        script: impl Fn(usize) -> Result<AgentResponse> + Send + Sync + 'static,
    ) -> Arc<Self> {
        Arc::new(Self {
            info: AgentInfo {
                id: "scripted".into(),
                name: None,
                description: None,
            },
            script: Box::new(script),
            requests: Mutex::default(),
        })
    }

    /// Always the same text.
    pub fn saying(text: &str) -> Arc<Self> {
        Self::texts(&[text])
    }

    /// One text after the other. The last one comes again and again.
    pub fn texts(texts: &[&str]) -> Arc<Self> {
        let texts: Vec<String> = texts.iter().map(|text| (*text).to_owned()).collect();
        Self::new(move |run| {
            let text = texts.get(run).or(texts.last()).unwrap();
            Ok(Message::assistant(text.as_str()).into())
        })
    }

    /// Always this error.
    pub fn failing(text: &str) -> Arc<Self> {
        let text = text.to_owned();
        Self::new(move |_| Err(Error::other(text.clone())))
    }

    /// The agent for a factory.
    pub fn shared(self: &Arc<Self>) -> Arc<dyn Agent> {
        Arc::<Self>::clone(self)
    }

    pub fn requests(&self) -> Vec<RunRequest> {
        self.requests.lock().unwrap().clone()
    }

    /// The texts of the messages of one run.
    pub fn input(&self, run: usize) -> Vec<String> {
        self.requests()[run]
            .input
            .iter()
            .map(Message::text)
            .collect()
    }
}

impl Agent for Scripted {
    fn info(&self) -> &AgentInfo {
        &self.info
    }

    fn respond(&self, request: RunRequest) -> AgentStream {
        let run = {
            let mut requests = self.requests.lock().unwrap();
            requests.push(request);
            requests.len() - 1
        };
        let answer = (self.script)(run);
        ResponseStream::generate(move |out| async move {
            let answer = answer?;
            for update in answer.to_updates() {
                out.send(update).await;
            }
            Ok(answer)
        })
    }
}
