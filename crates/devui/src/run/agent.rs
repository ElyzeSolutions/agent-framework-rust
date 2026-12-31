//! The run of an agent.

use std::sync::Arc;

use agent_framework_core::types::Error;
use agent_framework_core::{Agent, RunRequest, Values};

use super::job::{Failure, Job};
use crate::input::read_input;

fn failed(error: Error) -> Failure {
    Failure::new("Agent execution", error)
}

impl Job {
    pub(super) async fn agent(&mut self, agent: &Arc<dyn Agent>) -> Result<(), Failure> {
        let started = self.mapper.start();
        self.send(started).await;
        let runner = Arc::clone(&self.runner);
        let id = self.order.conversation.clone();
        let id = id.as_deref();
        let conversation = id.and_then(|id| runner.conversations.get(id));
        // Two runs never change one session at the same time.
        let _turn = match &conversation {
            Some(conversation) => Some(runner.conversations.turn(conversation.id()).await),
            None => None,
        };
        if let (Some(id), None) = (id, &conversation) {
            tracing::warn!(
                conversation_id = id,
                "the conversation is not here, so the agent runs without a memory"
            );
        }
        let messages = read_input(&self.order.input, id, &runner.approvals).map_err(failed)?;
        let mut request = RunRequest::new(messages);
        request.session = conversation.map(|conversation| conversation.session().clone());
        let values = std::mem::take(&mut self.order.values).into_iter();
        request.values = values.fold(Values::new(), |all, (name, value)| {
            all.with_json(name, value)
        });
        request.stop = self.stop.clone();
        let mut stream = agent.respond(request);
        let mut has_said = false;
        while let Some(update) = futures_util::StreamExt::next(&mut stream).await {
            let update = update.map_err(failed)?;
            has_said |= !update.contents.is_empty();
            for content in &update.contents {
                runner.approvals.track(id, content);
            }
            let events = self.mapper.update(&update);
            self.send(events).await;
        }
        // The end saves the messages in the session.
        let answer = stream.finish().await.map_err(failed)?;
        if !has_said {
            // Some agents give their answer only at the end.
            for content in answer.messages.iter().flat_map(|message| &message.contents) {
                runner.approvals.track(id, content);
            }
            let events = self.mapper.answer(&answer);
            self.send(events).await;
        }
        Ok(())
    }
}
