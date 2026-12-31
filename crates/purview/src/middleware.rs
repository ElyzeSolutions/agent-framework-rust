//! The check around a run and around a model call.

use std::sync::Arc;

use agent_framework_core::telemetry::Telemetry;
use agent_framework_core::types::{AgentResponse, ChatResponse, Message, Raw, Result};
use agent_framework_core::{
    AgentContext, AgentStream, ChatContext, ChatStream, Halt, Middleware, MiddlewareFuture, Next,
    Session,
};
use serde_json::Value;
use tracing::error;

use crate::model::Activity;
use crate::{PolicyCheck, PurviewFailure, PurviewSettings, Verdict};

/// Checks the input of a run and its answer.
///
/// It does not see what is added inside of the run, for example by a context provider, and also not a call of a tool before the tool
/// runs. Use [`PurviewChatPolicyMiddleware`] for them. The history of the run has the answer already when it is checked here.
///
/// Add it as the first middleware. The first one is the outermost one: it sees the answer after all others changed it, and nothing
/// changes the answer after its check.
#[derive(Clone)]
pub struct PurviewPolicyMiddleware(Guard);

/// Checks what goes to the model and what comes back, for each model call.
///
/// A blocked answer does not get into the run: no tool of it runs, and the history of the run gets the message in its place. A history
/// that is written after each model call is inside of this middleware and still gets the first answer.
#[derive(Clone)]
pub struct PurviewChatPolicyMiddleware(Guard);

/// What both have in common.
#[derive(Clone)]
struct Guard {
    check: Arc<dyn PolicyCheck>,
    settings: Arc<PurviewSettings>,
}

impl PurviewPolicyMiddleware {
    /// Uses another check. For Purview, see [`PurviewProcessor::agent_middleware`](crate::PurviewProcessor::agent_middleware).
    pub fn new(check: impl PolicyCheck + 'static, settings: PurviewSettings) -> Self {
        Self::from_shared(Arc::new(check), Arc::new(settings))
    }

    pub(crate) fn from_shared(check: Arc<dyn PolicyCheck>, settings: Arc<PurviewSettings>) -> Self {
        Self(Guard { check, settings })
    }
}

impl PurviewChatPolicyMiddleware {
    /// Uses another check. For Purview, see [`PurviewProcessor::chat_middleware`](crate::PurviewProcessor::chat_middleware).
    pub fn new(check: impl PolicyCheck + 'static, settings: PurviewSettings) -> Self {
        Self::from_shared(Arc::new(check), Arc::new(settings))
    }

    pub(crate) fn from_shared(check: Arc<dyn PolicyCheck>, settings: Arc<PurviewSettings>) -> Self {
        Self(Guard { check, settings })
    }
}

impl Guard {
    async fn check(
        &self,
        messages: &[&Message],
        activity: Activity,
        session_id: Option<&str>,
        user_id: Option<&str>,
        telemetry: &Telemetry,
    ) -> Result<Verdict> {
        let verdict = self.check.check(messages, &activity, session_id, user_id);
        verdict.await.or_else(|failure| {
            // Safe in a log: `activity` is a word of this crate.
            error!(error = %telemetry.log_text(&failure), activity = activity.as_str(), "the policy check failed");
            let is_allowed = match PurviewFailure::of(&failure) {
                Some(PurviewFailure::PaymentRequired) => self.settings.ignore_payment_required,
                _ => self.settings.ignore_failures,
            };
            is_allowed.then(Verdict::default).ok_or(failure)
        })
    }

    async fn forbids_answer(
        &self,
        messages: &[Message],
        session_id: Option<&str>,
        user_id: Option<&str>,
        telemetry: &Telemetry,
    ) -> Result<bool> {
        if messages.is_empty() {
            return Ok(false);
        }
        let messages: Vec<_> = messages.iter().collect();
        let verdict = self.check(
            &messages,
            Activity::DOWNLOAD_TEXT,
            session_id,
            user_id,
            telemetry,
        );
        Ok(verdict.await?.is_blocked)
    }

    fn blocked_prompt(&self) -> Vec<Message> {
        vec![Message::system(&self.settings.blocked_prompt_message)]
    }

    fn blocked_answer(&self) -> Vec<Message> {
        vec![Message::system(&self.settings.blocked_response_message)]
    }
}

impl Middleware<AgentContext> for PurviewPolicyMiddleware {
    fn handle<'a>(
        &'a self,
        context: &'a mut AgentContext,
        next: Next<'a, AgentContext>,
    ) -> MiddlewareFuture<'a, AgentContext> {
        Box::pin(async move {
            let guard = &self.0;
            let telemetry = Telemetry::of(&context.request.values).clone();
            let session = context.request.session.clone();
            let before = session_id(session.as_ref(), &context.request.input);
            let input: Vec<_> = context.request.input.iter().collect();
            let verdict = guard.check(
                &input,
                Activity::UPLOAD_TEXT,
                before.as_deref(),
                None,
                &telemetry,
            );
            let verdict = verdict.await?;
            if verdict.is_blocked {
                let answer = AgentResponse::new(guard.blocked_prompt());
                context.reply = Some(AgentStream::from_response_with(
                    answer,
                    AgentResponse::to_updates,
                ));
                return Err(Halt::Stop);
            }
            next.run(context).await?;
            let guard = guard.clone();
            let named = session_id(None, &context.request.input).or(before);
            let change = move |answer: AgentResponse| async move {
                // The run can have started a conversation at the model service.
                let session = session_id(session.as_ref(), &[]).or(named);
                let is_blocked = guard.forbids_answer(
                    &answer.messages,
                    session.as_deref(),
                    verdict.user_id.as_deref(),
                    &telemetry,
                );
                if !is_blocked.await? {
                    // The updates are made again of the answer that was checked, because they can be different from it.
                    return Ok(Some(answer));
                }
                Ok(Some(AgentResponse {
                    messages: guard.blocked_answer(),
                    raw: Raw::default(),
                    ..answer
                }))
            };
            context.change_reply(|reply| reply.hold_and_change(change, AgentResponse::to_updates));
            Ok(())
        })
    }
}

impl Middleware<ChatContext> for PurviewChatPolicyMiddleware {
    fn handle<'a>(
        &'a self,
        context: &'a mut ChatContext,
        next: Next<'a, ChatContext>,
    ) -> MiddlewareFuture<'a, ChatContext> {
        Box::pin(async move {
            let guard = &self.0;
            let telemetry = Telemetry::of(&context.request.call.values).clone();
            let before = context.request.options.conversation_id.clone();
            let messages: Vec<_> = context.request.messages.visible().collect();
            let verdict = guard.check(
                &messages,
                Activity::UPLOAD_TEXT,
                before.as_deref(),
                None,
                &telemetry,
            );
            let verdict = verdict.await?;
            if verdict.is_blocked {
                let answer = ChatResponse::new(guard.blocked_prompt());
                context.reply = Some(ChatStream::from_response_with(
                    answer,
                    ChatResponse::to_updates,
                ));
                return Err(Halt::Stop);
            }
            next.run(context).await?;
            let guard = guard.clone();
            let session = context.request.options.conversation_id.clone().or(before);
            let change = move |answer: ChatResponse| async move {
                let is_blocked = guard.forbids_answer(
                    &answer.messages,
                    session.as_deref(),
                    verdict.user_id.as_deref(),
                    &telemetry,
                );
                if !is_blocked.await? {
                    return Ok(Some(answer));
                }
                Ok(Some(ChatResponse {
                    messages: guard.blocked_answer(),
                    raw: Raw::default(),
                    ..answer
                }))
            };
            context.change_reply(|reply| reply.hold_and_change(change, ChatResponse::to_updates));
            Ok(())
        })
    }
}

/// The id of the conversation: the one of the model service, or the one that a message names.
fn session_id(session: Option<&Session>, messages: &[Message]) -> Option<String> {
    if let Some(Value::String(id)) = session.and_then(Session::service_id)
        && !id.is_empty()
    {
        return Some(id);
    }
    let mut ids = messages.iter().flat_map(|message| {
        let names = ["conversation_id", "conversationId"].into_iter();
        names.filter_map(|name| message.additional_properties.get(name))
    });
    ids.find(|id| !id.is_null()).map(|id| match id {
        Value::String(id) => id.clone(),
        other => other.to_string(),
    })
}
