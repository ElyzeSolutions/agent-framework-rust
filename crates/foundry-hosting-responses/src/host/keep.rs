//! Saves the session at the end of a turn.

use agent_framework_core::Agent;
use agent_framework_foundry_hosting::prune_approvals;

use super::config::HistorySource;
use super::publish::CONSENT_NEEDS_STORE;
use super::session::{COMMITTED, CONVERSATION, PROVIDER, ProviderState, copy, value};
use super::turn::{Ran, Ready, Turn};
use super::{decisions, keys_of_history};
use crate::failure::{Failure, Result};

impl Turn<'_> {
    /// Saves the session, also after a failure and after a stop: it has the calls that ran.
    pub(super) async fn save(&self, agent: &dyn Agent, ready: &Ready, ran: Ran) -> Result<Ran> {
        let exchange = self.exchange;
        let session = &ready.session;
        let is_host = self.configuration.host_history;
        if is_host {
            for key in keys_of_history(agent) {
                session.remove(&key);
            }
        }
        let is_provider = self.is_provider_background();
        if !is_provider && !exchange.is_recovery {
            session.remove(PROVIDER);
        }
        let is_stored = exchange.mode.stored;
        let has_service = session.service_id().is_some();
        let mut ran = ran;
        if has_service && (self.host.history == HistorySource::Host || !is_stored) {
            // The service kept something against the wish of the host. Nothing may go on from here.
            let failure = Failure::public(
                "The agent's chat client stored this turn server-side despite store=False for the inner model. Configure the client to \
                 honor store=False, or use history_source='inference_service' with store=true.",
            );
            tracing::error!(error_type = failure.code(), "stored output validation");
            return Ok(match ran {
                Ran::Whole => Ran::Failed(failure),
                ran => ran,
            });
        }
        let provider = value(session, PROVIDER)?;
        let is_service = self.host.history == HistorySource::InferenceService;
        if is_service
            && is_stored
            && provider.is_none()
            && !has_service
            && matches!(ran, Ran::Whole)
        {
            ran = Ran::Failed(Failure::broken(
                "history_source='inference_service' requires the chat client to return a service continuation ID.",
            ));
        }
        // Work at the service is saved by its own steps until it ends.
        let is_final = !is_provider
            || (matches!(ran, Ran::Whole)
                && provider.as_ref().is_none_or(ProviderState::has_ended));
        if !is_stored || !is_final {
            return Ok(ran);
        }
        if let Err(failure) = self.save_end(ready, &ran, is_provider).await {
            return Ok(match ran {
                // The first failure is the one that the caller has to know.
                Ran::Failed(first) => {
                    tracing::error!(
                        error_type = failure.code(),
                        "Failed to persist the Agent Framework session after an agent failure"
                    );
                    Ran::Failed(first)
                }
                _ => Ran::Failed(failure),
            });
        }
        Ok(ran)
    }

    async fn save_end(&self, ready: &Ready, ran: &Ran, is_provider: bool) -> Result<()> {
        let exchange = self.exchange;
        let session = &ready.session;
        if let Some(conversation) = &exchange.conversation {
            session.set(CONVERSATION, conversation.to_string());
        }
        decisions::record(session, &exchange.id, true)?;
        prune_approvals(session)?;
        self.sessions.save(&exchange.id, session).await?;
        let Some(conversation) = &exchange.conversation else {
            return Ok(());
        };
        if ready.is_committed {
            return Ok(());
        }
        let is_host = self.configuration.host_history;
        let is_accepted = match ran {
            Ran::Whole => true,
            Ran::Stopped => is_host,
            Ran::Paused | Ran::Consent(_) | Ran::Failed(_) => false,
        };
        if is_accepted {
            if is_provider {
                session.remove(PROVIDER);
            }
            session.set(COMMITTED, exchange.id.to_string());
            return self.sessions.save(conversation, session).await;
        }
        if is_host && (ready.is_answer || matches!(ran, Ran::Consent(_))) {
            // The questions can be used up, or still open. The accepted end of the conversation stays the one from before.
            return self.sessions.save(conversation, &copy(session)?).await;
        }
        Ok(())
    }

    /// Keeps the session of a turn whose agent cannot start yet.
    pub(super) async fn keep_for_consent(&self) -> Result<()> {
        if !self.exchange.mode.stored {
            return Err(Failure::prompt(CONSENT_NEEDS_STORE));
        }
        let session = self.load().await?;
        self.check_session(&session).await?;
        match &self.exchange.conversation {
            Some(conversation) => session.set(CONVERSATION, conversation.to_string()),
            None => {
                session.remove(CONVERSATION);
            }
        }
        self.sessions.save(&self.exchange.id, &session).await?;
        if let Some(conversation) = &self.exchange.conversation {
            self.sessions.save(conversation, &session).await?;
        }
        Ok(())
    }
}
