//! The session at the start of a turn, and the rules for it.

use agent_framework_core::Session;

use super::config::HistorySource;
use super::session::{
    CHILD, CLAIM, COMMITTED, CONVERSATION, PROVIDER, ProviderState, has, marked, refuse_busy, value,
};
use super::turn::{Ready, Turn};
use crate::failure::{Failure, Result};

impl Turn<'_> {
    /// An answer that is not kept must leave nothing anywhere.
    pub(super) fn check_store(&self) -> Result<()> {
        if self.exchange.mode.stored {
            return Ok(());
        }
        let Some(setup) = &self.configuration.setup else {
            return Err(Failure::public(
                "store=false cannot guarantee that a custom agent will disable inner storage; use a RawAgent or store=true.",
            ));
        };
        let names = self.configuration.continuations();
        if !names.is_empty() {
            return Err(Failure::broken(format!(
                "store=false cannot use developer defaults for downstream service continuation: {}",
                names.join(", ")
            )));
        }
        if setup.saves_outside() {
            return Err(Failure::public(
                "store=false cannot prevent an external HistoryProvider from persisting responses. Use an InMemoryHistoryProvider \
                 or store=true.",
            ));
        }
        if self.host.history == HistorySource::Agent
            && !setup.service_stores
            && setup.options.store == Some(true)
        {
            return Err(Failure::broken(
                "store=false with history_source='agent_managed' cannot safely override a storing default on a client that does not \
                 declare storage support.",
            ));
        }
        if self.host.history == HistorySource::InferenceService && self.exchange.from().is_some() {
            return Err(Failure::prompt(
                "store=false cannot resume service-managed history; start a new one-shot request or use \
                 history_source='host_managed' or 'agent_managed'.",
            ));
        }
        Ok(())
    }

    pub(super) async fn load(&self) -> Result<Session> {
        let exchange = self.exchange;
        let id = if exchange.is_recovery {
            Some(&*exchange.id)
        } else {
            exchange.from()
        };
        let is_known = exchange.mode.stored || self.host.history == HistorySource::Agent;
        let session = match id.filter(|_| is_known) {
            Some(id) => self.sessions.load(id).await?,
            None => None,
        };
        if let Some(session) = session {
            return Ok(session);
        }
        if exchange.is_recovery {
            return Err(Failure::public(
                "Provider background was interrupted before its continuation token was stored.",
            ));
        }
        if exchange.mode.stored && exchange.conversation.is_none() {
            self.check_previous()?;
        }
        self.sessions.fresh()
    }

    /// Checks that the session can go on here. True when a lost process had finished the turn already.
    pub(super) async fn check_session(&self, session: &Session) -> Result<bool> {
        let exchange = self.exchange;
        let provider = value(session, PROVIDER)?;
        let mut is_committed = false;
        if exchange.is_recovery {
            let ended = provider.as_ref().is_some_and(ProviderState::has_ended);
            is_committed = self.check_claim(ended).await?;
        } else {
            if exchange.conversation.is_some() {
                refuse_busy(session)?;
            }
            if ProviderState::is_open(provider.as_ref()) {
                return Err(Failure::locked());
            }
        }
        let has_service = session.service_id().is_some();
        if !exchange.mode.stored && self.host.history == HistorySource::Agent && has_service {
            return Err(Failure::public(
                "store=false cannot continue agent-managed downstream service history; start a new one-shot request or use store=true.",
            ));
        }
        self.check_fork(session)?;
        Ok(is_committed)
    }

    /// A conversation at a service has only one end, so two answers cannot follow the same one.
    fn check_fork(&self, session: &Session) -> Result<()> {
        let exchange = self.exchange;
        let is_fork = exchange.previous.is_some() && exchange.conversation.is_none();
        if !is_fork || exchange.is_recovery || session.service_id().is_none() {
            return Ok(());
        }
        if has(session, CONVERSATION)? {
            return Err(Failure::prompt(
                "A service-managed downstream conversation cannot be forked.",
            ));
        }
        let is_service = self.host.history != HistorySource::Host;
        if exchange.mode.stored && is_service && has(session, CHILD)? {
            return Err(Failure::prompt(
                "A service-managed downstream response cannot be forked.",
            ));
        }
        Ok(())
    }

    async fn check_claim(&self, has_ended: bool) -> Result<bool> {
        let exchange = self.exchange;
        let Some(conversation) = &exchange.conversation else {
            return Ok(false);
        };
        let head = self.sessions.load(conversation).await?;
        let is_own = |key: &str| {
            let head = head.as_ref();
            let mark = head.map(|head| value(head, key)).transpose();
            mark.map(Option::flatten)
        };
        let own = Some(serde_json::Value::from(&*exchange.id));
        let claim = is_own(CLAIM)?;
        if claim.is_none() && has_ended && is_own(COMMITTED)? == own {
            return Ok(true);
        }
        if claim == own {
            return Ok(false);
        }
        Err(Failure::public(
            "Cannot recover provider background: the service-backed conversation claim is no longer held by this response.",
        ))
    }

    /// Writes into the store what must be there before the agent does anything: nobody else can answer the same questions, and nobody
    /// else can go on with the same conversation of a service.
    pub(super) async fn before_run(&self, ready: &Ready) -> Result<()> {
        let exchange = self.exchange;
        let (session, id) = (&ready.session, &*exchange.id);
        let is_stored = exchange.mode.stored;
        let is_service = self.host.history != HistorySource::Host;
        if exchange.is_recovery {
            if is_stored && is_service && !ready.is_committed {
                return self
                    .save_head(session, ready.is_answer, Some((CLAIM, id)))
                    .await;
            }
            return Ok(());
        }
        let follows = exchange.previous.as_deref();
        if let Some(previous) = follows.filter(|_| exchange.conversation.is_none()) {
            let is_child = is_service && session.service_id().is_some();
            let mark = is_child.then_some((CHILD, id));
            if is_stored && (is_child || ready.is_answer) {
                let copy = marked(session, ready.is_answer, mark)?;
                self.sessions.save(previous, &copy).await?;
            }
            session.remove(CONVERSATION);
        }
        session.remove(PROVIDER);
        if is_stored && exchange.conversation.is_some() {
            if is_service {
                session.remove(COMMITTED);
                return self
                    .save_head(session, ready.is_answer, Some((CLAIM, id)))
                    .await;
            }
            if ready.is_answer {
                // The accepted end of the conversation stays, because this turn can still fail.
                return self.save_head(session, true, None).await;
            }
        }
        Ok(())
    }

    async fn save_head(
        &self,
        session: &Session,
        is_answer: bool,
        mark: Option<(&str, &str)>,
    ) -> Result<()> {
        let Some(conversation) = &self.exchange.conversation else {
            return Ok(());
        };
        let copy = marked(session, is_answer, mark)?;
        self.sessions.save(conversation, &copy).await
    }
}
