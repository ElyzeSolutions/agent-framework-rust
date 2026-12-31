//! A check that holds the saves of a run back.

use agent_framework_core::types::{Error, ErrorKind, Message};
use agent_framework_core::{AgentContext, AgentStream, Middleware, from_fn};
use agent_framework_engine::SaveGate;

/// What [`checks_output`] says to an answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    /// The answer stays as it is.
    Allow,
    /// This text takes the place of the answer.
    Change(&'static str),
    /// The caller gets this error, and nobody may save the answer.
    Refuse(&'static str),
}

/// Agent middleware that reads the whole answer behind a [`SaveGate`] and then decides about it.
#[must_use]
pub fn checks_output(decision: Decision) -> impl Middleware<AgentContext> {
    from_fn(move |context: &mut AgentContext, next| {
        Box::pin(async move {
            let gate = SaveGate::new();
            let mut held = gate.hold()?;
            context.request.values = context.request.values.clone().with(gate);
            next.run(context).await?;
            let mut answer = context.response().await?.unwrap_or_default();
            match decision {
                Decision::Allow => held.release().await?,
                Decision::Change(text) => {
                    let seen = answer.messages;
                    answer.messages = vec![Message::assistant(text)];
                    let allowed = answer.messages.clone();
                    held.release_changed(&seen, allowed).await?;
                    context.reply = Some(AgentStream::from_response(answer));
                }
                Decision::Refuse(text) => {
                    return Err(Error::new(ErrorKind::Middleware, text).into());
                }
            }
            Ok(())
        })
    })
}
