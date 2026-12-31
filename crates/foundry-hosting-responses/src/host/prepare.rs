//! What a turn needs before it starts: the request, the session with answered questions, and the agent.

use std::sync::Arc;

use agent_framework_core::types::Content;
use agent_framework_core::{Agent, Session, Tool};
use agent_framework_foundry::toolbox::consent_requests;
use agent_framework_foundry_hosting::ParsedAgentRequest;

use super::Host;
use super::config::{BackgroundSource, Configuration, HistorySource, is_background};
use super::input::{Input, Reader};
use super::session::{Sessions, refuse_busy};
use crate::convert::{not_open, text};
use crate::failure::{Failure, Result};
use crate::request::extra_fields;
use crate::server::Exchange;

pub(super) struct Prepared {
    pub(super) parsed: Option<ParsedAgentRequest>,
    pub(super) sessions: Sessions,
    /// The session and the input of a turn that answers questions.
    pub(super) answered: Option<(Session, Input)>,
    /// The agent, or the pages where a person must give a consent first.
    pub(super) agent: std::result::Result<Arc<dyn Agent>, Vec<Content>>,
    pub(super) configuration: Configuration,
    /// The tools of the toolboxes of the host.
    pub(super) tools: Vec<Tool>,
}

pub(super) async fn prepare(host: &Host, exchange: &Exchange) -> Result<Prepared> {
    let request = Arc::new(exchange.request()?);
    let parsed = if let Some(parse) = &host.parse {
        Some(parse(Arc::clone(&request)).await?)
    } else {
        let names = extra_fields(&exchange.body);
        host.extra.check(names, "Responses")?;
        None
    };
    if let Some(parsed) = &parsed {
        check_wishes(parsed, exchange)?;
    }
    let scope = exchange.owner_scope.as_ref();
    let store = host.sessions.for_request(scope, &exchange.context);
    let sessions = Sessions::new(store, exchange.owner_scope.clone());
    let answered = answers(host, exchange, parsed.as_ref(), &sessions).await?;
    let mut agent = match host.agent.agent(&request).await {
        Ok(agent) => Ok(agent),
        Err(error) => Err(consent_requests(&error).ok_or(error)?),
    };
    let mut configuration = Configuration::default();
    if let Ok(agent) = &agent {
        configuration = Configuration::of(agent.as_ref(), host.history, host.background)
            .map_err(Failure::public)?;
        check_background(host, exchange, &configuration, parsed.as_ref())?;
    }
    let mut tools = Vec::new();
    if agent.is_ok() {
        match host.open_toolboxes(exchange).await {
            Ok(opened) => tools = opened,
            Err(consents) => agent = Err(consents),
        }
    }
    Ok(Prepared {
        parsed,
        sessions,
        answered,
        agent,
        configuration,
        tools,
    })
}

/// The caller already got an answer in the form that it asked for, so a parser cannot change it.
fn check_wishes(parsed: &ParsedAgentRequest, exchange: &Exchange) -> Result<()> {
    let wishes = [
        ("stream", parsed.stream, exchange.mode.stream),
        ("background", parsed.background, exchange.mode.background),
    ];
    for (name, wish, asked) in wishes {
        if let Some(wish) = wish.filter(|wish| *wish != asked) {
            return Err(Failure::public(format!(
                "ParsedHostedAgentRequest.{name}={wish} does not match the Responses request {name}={asked}."
            )));
        }
    }
    Ok(())
}

/// Reads the session and the input of a turn that answers questions, before anything of the agent works.
async fn answers(
    host: &Host,
    exchange: &Exchange,
    parsed: Option<&ParsedAgentRequest>,
    sessions: &Sessions,
) -> Result<Option<(Session, Input)>> {
    if exchange.is_recovery {
        return Ok(None);
    }
    let reader = Reader {
        exchange,
        store: &exchange.store,
        parsed,
        with_hosted: host.history == HistorySource::Host,
    };
    let first = reader.answers().next();
    let first = first.and_then(|it| text(it, "approval_request_id"));
    let is_answer = reader.answers().next().is_some();
    if is_answer {
        reader.check_answers()?;
    }
    let needs_session = is_answer || parsed.is_some();
    let session = match exchange.from().filter(|_| needs_session) {
        Some(id) => sessions.load(id).await?,
        None => None,
    };
    reader.check_results(session.as_ref())?;
    if !is_answer {
        return Ok(None);
    }
    let session = session.ok_or_else(|| not_open(first.unwrap_or_default()))?;
    if exchange.conversation.is_some() {
        refuse_busy(&session)?;
    }
    let input = reader.read(Some(&session)).await?;
    Ok(Some((session, input)))
}

/// Work at the service of the model needs the host, because only the host can ask for its end.
fn check_background(
    host: &Host,
    exchange: &Exchange,
    configuration: &Configuration,
    parsed: Option<&ParsedAgentRequest>,
) -> Result<()> {
    let is_wanted = exchange.mode.background;
    if host.background == BackgroundSource::InferenceService && is_wanted {
        return Ok(());
    }
    let of_agent = configuration.setup.as_ref();
    let of_agent = of_agent.is_some_and(|setup| is_background(&setup.options));
    let of_parser = parsed.is_some_and(|parsed| is_background(&parsed.options));
    let sources = [
        (of_agent, "the agent's default_options"),
        (of_parser, "the parse_input options"),
    ];
    let sources = sources.iter().filter(|(is_set, _)| *is_set);
    let sources: Vec<&str> = sources.map(|(_, name)| *name).collect();
    if sources.is_empty() {
        return Ok(());
    }
    let reason = if is_wanted {
        "background_source='host_managed' runs background work in the Responses host and does not support provider background"
    } else {
        "the outer request is not a background request"
    };
    Err(Failure::public(format!(
        "Provider background cannot be enabled: {reason}; remove `background=True` from {}.",
        sources.join(" and ")
    )))
}
