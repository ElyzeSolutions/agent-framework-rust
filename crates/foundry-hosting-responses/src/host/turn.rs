//! One turn of an agent: the session, the run, and the save.

use std::collections::BTreeSet;
use std::panic::AssertUnwindSafe;

use agent_framework_core::types::{Content, Error, Message};
use agent_framework_core::{Agent, ChatOptions, Delivery, RunRequest, Session, Tool};
use agent_framework_foundry::toolbox::consent_requests;
use agent_framework_foundry_hosting::ParsedAgentRequest;
use futures_util::{FutureExt as _, StreamExt as _};

use super::config::{BackgroundSource, Configuration, HistorySource};
use super::history::{History, Past};
use super::input::{Input, Reader};
use super::prepare::prepare;
use super::provider::Provided;
use super::publish::{CONSENT_NEEDS_STORE, Publisher, Waiting};
use super::session::Sessions;
use super::{Host, decisions, keys_of_history};
use crate::answer::End;
use crate::failure::{Failure, Result};
use crate::output::{Meaning, Output, updates_of, usage};
use crate::server::{Exchange, Sink};

const NEEDS_PARSER: &str = "The agent asked the caller to run a tool, but this host accepts a tool result from the caller only with \
                            parse_input. Supply parse_input to ResponsesHostServer to host tools that the caller runs.";

/// How the run of the agent ended.
#[derive(Debug)]
pub(super) enum Ran {
    Whole,
    /// The caller or the server stopped it.
    Stopped,
    /// The server ends, and the work at the service of the model goes on.
    Paused,
    /// A person must give a consent first.
    Consent(Vec<Content>),
    Failed(Failure),
}

/// Runs the agent for one request. Each way out ends the connections of the request, also a panic of the agent.
pub(super) async fn turn(
    host: &Host,
    exchange: &Exchange,
    output: &mut Output,
    sink: &Sink,
) -> Result<End> {
    let answer = AssertUnwindSafe(answer(host, exchange, output, sink));
    let end = answer.catch_unwind().await;
    host.close_toolboxes(exchange).await;
    end.unwrap_or_else(|_| Err(Failure::broken("The agent panicked.")))
}

async fn answer(host: &Host, exchange: &Exchange, output: &mut Output, sink: &Sink) -> Result<End> {
    let prepare = exchange.unless_stopped(prepare(host, exchange));
    let prepared = prepare.await.ok_or_else(Failure::stopped)??;
    let turn = Turn {
        host,
        exchange,
        sink,
        parsed: prepared.parsed,
        sessions: prepared.sessions,
        configuration: prepared.configuration,
        tools: prepared.tools,
    };
    let agent = match prepared.agent {
        Ok(agent) => agent,
        Err(contents) => {
            turn.keep_for_consent().await?;
            return turn.ask_consent(&contents, output);
        }
    };
    turn.run(agent.as_ref(), prepared.answered, output).await
}

/// One turn with its agent.
pub(super) struct Turn<'a> {
    pub(super) host: &'a Host,
    pub(super) exchange: &'a Exchange,
    pub(super) sink: &'a Sink,
    pub(super) parsed: Option<ParsedAgentRequest>,
    pub(super) sessions: Sessions,
    pub(super) configuration: Configuration,
    /// The tools of the toolboxes of the host.
    pub(super) tools: Vec<Tool>,
}

/// A session that is ready for the run.
pub(super) struct Ready {
    pub(super) session: Session,
    pub(super) messages: Vec<Message>,
    pub(super) is_answer: bool,
    /// A lost process had saved the whole answer already.
    pub(super) is_committed: bool,
}

impl Turn<'_> {
    pub(super) fn is_provider_background(&self) -> bool {
        self.host.background == BackgroundSource::InferenceService && self.exchange.mode.background
    }

    async fn run(
        &self,
        agent: &dyn Agent,
        answered: Option<(Session, Input)>,
        output: &mut Output,
    ) -> Result<End> {
        self.check_store()?;
        let exchange = self.exchange;
        let ready = exchange.unless_stopped(self.ready(agent, answered, output));
        let ready = ready.await.ok_or_else(Failure::stopped)??;
        self.before_run(&ready).await?;
        // From here on the state changes, so each way out goes through the save.
        let ran = self.agent(agent, &ready, output).await;
        match self.save(agent, &ready, ran).await? {
            Ran::Paused => return Ok(End::Paused),
            Ran::Whole => {}
            Ran::Stopped => return Err(Failure::stopped()),
            Ran::Consent(contents) => return self.ask_consent(&contents, output),
            Ran::Failed(failure) => return Err(failure),
        }
        let reason = output.reason();
        Ok(if output.asks_consent() || reason.is_some() {
            End::Incomplete(reason.map(str::to_owned))
        } else {
            End::Completed
        })
    }

    /// Loads the session and checks that it can go on, and makes the messages for the agent.
    async fn ready(
        &self,
        agent: &dyn Agent,
        answered: Option<(Session, Input)>,
        output: &mut Output,
    ) -> Result<Ready> {
        let exchange = self.exchange;
        let is_stored = exchange.mode.stored;
        let (answered, input) = answered.unzip();
        let session = match answered {
            Some(session) => session,
            None => self.load().await?,
        };
        if is_stored && !exchange.is_recovery && self.sessions.load(&exchange.id).await?.is_some() {
            return Err(Failure::prompt(
                "A stored response with this response ID already exists; use a new response ID.",
            ));
        }
        let decided = input.as_ref().map_or_default(|it| it.decisions.as_slice());
        decisions::stage(&session, decided, &exchange.id)?;
        output.add_question_ids(decisions::of_answer(&session, &exchange.id)?);
        let is_committed = self.check_session(&session).await?;
        if self.configuration.host_history {
            for key in keys_of_history(agent) {
                session.remove(&key);
            }
            session.set_service_id(None);
        }
        let mut is_answer = false;
        let mut messages = Vec::new();
        if !exchange.is_recovery {
            let input = match input {
                Some(input) => input,
                None => self.reader().read(Some(&session)).await?,
            };
            is_answer = input.is_answer();
            let mut past = self.past(&session).await?;
            let is_host = self.configuration.host_history && is_stored;
            if is_host {
                past.remember(&session, exchange, input.parsed.as_deref())?;
            }
            messages = past.messages;
            messages.extend(input.messages);
        }
        Ok(Ready {
            session,
            messages,
            is_answer,
            is_committed,
        })
    }

    fn reader(&self) -> Reader<'_> {
        Reader {
            exchange: self.exchange,
            store: &self.exchange.store,
            parsed: self.parsed.as_ref(),
            with_hosted: self.configuration.host_history,
        }
    }

    /// The conversation before the input, when the host keeps it.
    async fn past(&self, session: &Session) -> Result<Past> {
        if !self.configuration.host_history {
            return Ok(Past::default());
        }
        let history = History {
            exchange: self.exchange,
            store: &self.exchange.store,
            has_parser: self.host.parse.is_some(),
        };
        if self.exchange.mode.stored {
            return history.read(Some(session)).await;
        }
        // The turn itself is not kept, but the conversation before it has a session.
        let before = match self.exchange.from() {
            Some(id) => self.sessions.load(id).await?,
            None => None,
        };
        if before.is_none() && self.exchange.conversation.is_none() {
            self.check_previous()?;
        }
        history.read(before.as_ref()).await
    }

    pub(super) fn check_previous(&self) -> Result<()> {
        match &self.exchange.previous {
            Some(id) => Err(Failure::prompt(format!(
                "Cannot find an existing agent session for previous_response_id={id}."
            ))),
            None => Ok(()),
        }
    }

    pub(super) fn options(&self) -> ChatOptions {
        let mut options = self.parsed.as_ref().map_or_default(|it| it.options.clone());
        let is_stored = self.exchange.mode.stored;
        let stores = self.configuration.service_stores;
        let of_agent = self.configuration.setup.as_ref();
        let has_wish = of_agent.is_some_and(|setup| setup.options.store.is_some());
        match self.host.history {
            HistorySource::Host => options.store = stores.then_some(false),
            HistorySource::InferenceService => options.store = Some(is_stored),
            HistorySource::Agent if !is_stored && (stores || has_wish) => {
                options.store = Some(false);
            }
            HistorySource::Agent => {}
        }
        options.tools.extend(self.tools.iter().cloned());
        options
    }

    async fn agent(&self, agent: &dyn Agent, ready: &Ready, output: &mut Output) -> Ran {
        let exchange = self.exchange;
        let mut publisher = Publisher {
            exchange,
            output,
            sink: self.sink,
            sessions: Some(&self.sessions),
            session: &ready.session,
            has_parser: self.parsed.is_some(),
            host_history: self.configuration.host_history,
            is_committed: ready.is_committed,
            calls: BTreeSet::new(),
        };
        let done = if self.is_provider_background() {
            let run = self.provider_run(agent, ready.messages.clone(), &mut publisher);
            Box::pin(run).await
        } else {
            let run = self.agent_run(agent, ready, &mut publisher);
            run.await.map(|()| Provided::Whole)
        };
        match done {
            Ok(Provided::Paused) => Ran::Paused,
            Ok(Provided::Cancelled) => Ran::Stopped,
            Ok(Provided::Whole) if exchange.is_stopped() => Ran::Stopped,
            Ok(Provided::Whole) if !publisher.calls.is_empty() => {
                Ran::Failed(Failure::public(NEEDS_PARSER))
            }
            Ok(Provided::Whole) => Ran::Whole,
            Err(failure) if failure.is_stop() && exchange.is_stopped() => Ran::Stopped,
            Err(failure) => match failure.error().and_then(consent_requests) {
                Some(contents) => Ran::Consent(contents),
                None => Ran::Failed(failure),
            },
        }
    }

    pub(super) fn request(&self, session: &Session, messages: Vec<Message>) -> RunRequest {
        RunRequest {
            session: Some(session.clone()),
            options: self.options(),
            values: self.host.values(self.exchange),
            delivery: Delivery::Streamed,
            stop: self.exchange.stop.clone(),
            ..RunRequest::new(messages)
        }
    }

    async fn agent_run(
        &self,
        agent: &dyn Agent,
        ready: &Ready,
        publisher: &mut Publisher<'_>,
    ) -> Result<()> {
        let mut stream = agent.respond(self.request(&ready.session, ready.messages.clone()));
        stream.follow(&self.exchange.closing);
        let mut waiting = Waiting::default();
        let (mut has_usage, mut is_silent) = (false, true);
        while let Some(update) = stream.next().await {
            let update = update?;
            for content in &update.contents {
                is_silent &= content.as_usage().is_some();
                if let Some(counts) = content.as_usage()
                    && usage::has_counts(counts)
                {
                    let mode = content.merge_mode;
                    publisher.output.counts().add(counts, mode, None);
                    has_usage = true;
                }
            }
            let done = match publisher.check(&update) {
                Err(failure) => Err(failure),
                Ok(()) if waiting.takes(&update) => waiting.add(update),
                Ok(()) => publisher.publish(vec![update], false, true).await,
            };
            if let Err(failure) = done {
                // The run ends in order, so its session is whole when it is saved.
                if let Err(error) = stream.close().await {
                    log_close(&error);
                }
                return Err(failure);
            }
        }
        // Only here the run says that it ended normally.
        let answer = stream.finish().await?;
        if self.exchange.is_stopped() {
            return Ok(());
        }
        if !has_usage && let Some(counts) = &answer.usage_details {
            let content = Content::usage(counts.clone());
            publisher.output.add(&content, None, Meaning::default())?;
            has_usage = true;
        }
        if answer.continuation_token.is_some() && answer.finish_reason.is_none() {
            return Err(Failure::broken(
                "The inner agent returned an unfinished provider response; configure background_source='inference_service' with \
                 history_source='inference_service' to resume it.",
            ));
        }
        if is_silent {
            // An agent can also say everything only at its end.
            let whole = updates_of(answer);
            whole
                .iter()
                .try_for_each(|update| publisher.check(update))?;
            return publisher.publish(whole, true, has_usage).await;
        }
        publisher.publish(waiting.into_updates(), false, true).await
    }

    fn ask_consent(&self, contents: &[Content], output: &mut Output) -> Result<End> {
        if !self.exchange.mode.stored {
            return Err(Failure::prompt(CONSENT_NEEDS_STORE));
        }
        output.check_consents(contents)?;
        for content in contents {
            output.add(content, None, Meaning::default())?;
        }
        tracing::warn!("A tool needs the consent of a person");
        Ok(End::Incomplete(None))
    }
}

fn log_close(error: &Error) {
    tracing::warn!(kind = ?error.kind(), "Failed to close an interrupted agent stream");
}
