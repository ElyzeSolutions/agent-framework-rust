//! Reads the answer of the model, and passes each update on at once.

use agent_framework_core::types::{
    ChatResponse, ChatResponseUpdate, Content, FinishReason, Result, Role,
};
use agent_framework_core::{CallPurpose, ChatStream};
use futures_util::StreamExt as _;

use super::clean;
use super::progress::Progress;
use crate::contents::is_actionable;
use crate::drive::Out;
use crate::run::Run;

impl Run {
    /// Reads one answer to its end. A stop goes to the service, and the reply ends in order.
    pub(super) async fn read(
        &mut self,
        mut reply: ChatStream,
        purpose: CallPurpose,
        out: Option<&Out>,
        progress: &mut Progress,
    ) -> Result<ChatResponse> {
        reply.follow(&self.setup.stop);
        let is_final = matches!(purpose, CallPurpose::Final(_));
        let mut has_updates = false;
        while let Some(update) = reply.next().await {
            let mut update = update?;
            has_updates = true;
            progress.take(&update);
            if is_final && !clean::keep_update(&mut update) {
                continue;
            }
            self.usage.show(&mut update.contents);
            if let Some(out) = out {
                self.kept.watch(|run| run.see(&update));
                out.send(update).await;
            }
        }
        let mut response = reply.finish().await?;
        if self.setup.config.is_enabled {
            identify_calls(&mut response);
        }
        let has_fallback = is_final && clean::clean_response(&mut response);
        self.kept.watch(|run| run.see_whole(&response));
        if let Some(out) = out {
            self.end_updates(&response, has_updates, has_fallback, out)
                .await;
        } else {
            self.usage.finish_call(&response);
        }
        Ok(response)
    }

    /// Sends what the reader does not have yet: an answer that came as a whole, the right total, and the text for an empty answer.
    async fn end_updates(
        &mut self,
        response: &ChatResponse,
        has_updates: bool,
        has_fallback: bool,
        out: &Out,
    ) {
        if !has_updates {
            for mut update in response.to_updates() {
                self.usage.show(&mut update.contents);
                out.send(update).await;
            }
        }
        if let Some(correction) = self.usage.finish_call(response) {
            out.send(ChatResponseUpdate::new(vec![correction])).await;
        }
        if has_fallback && has_updates {
            out.send(ChatResponseUpdate {
                role: Some(Role::ASSISTANT),
                finish_reason: Some(FinishReason::STOP),
                ..ChatResponseUpdate::new(vec![Content::text(clean::FALLBACK)])
            })
            .await;
        }
    }
}

/// Gives an id to each call that has none, for example in an answer that came as a whole.
pub(super) fn identify_calls(response: &mut ChatResponse) {
    let messages = response.messages.iter_mut();
    let contents = messages.flat_map(|message| &mut message.contents);
    for content in contents.filter(|content| is_actionable(content)) {
        if let Some(call) = content.as_function_call_mut() {
            crate::contents::identify(call);
        }
    }
}
