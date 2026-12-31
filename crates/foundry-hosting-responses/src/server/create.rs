//! `POST /responses`.

use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::StopToken;
use agent_framework_core::types::JsonMap;
use agent_framework_foundry_hosting::{ErrorSource, HostConfig, RequestScope};
use agent_framework_hosting::web::{events, json, read_json};
use agent_framework_hosting::{Journal, JournalReader, TurnGuard, Work};
use axum::extract::{Request, State};
use axum::response::Response;
use futures_util::{Stream, StreamExt as _, stream};
use http::StatusCode;
use http::request::Parts;
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};
use tokio::sync::oneshot;
use tracing::Instrument as _;
use uuid::Uuid;

use super::exchange::{Exchange, Mode, Sink};
use super::job::{Job, Start};
use super::records::Record;
use super::refusal::is_missing;
use super::{Caller, Refusal, Server, check, items, owner_scope};
use crate::answer::Head;
use crate::clean::clean;
use crate::convert::{filled, text};
use crate::ids;
use crate::store::conversation_of;

/// The service can choose the id of the answer.
const RESPONSE_ID: &str = "x-agent-response-id";
/// The letters of a session id that the host makes from other ids.
const SESSION_LETTERS: usize = 63;

pub(super) async fn create(State(server): State<Arc<Server>>, request: Request) -> Response {
    let mut session = None;
    let (parts, body) = request.into_parts();
    let id = Caller::of(&parts);
    let id = id.map_or_default(|caller| caller.context.request_id);
    let answer = answer(&server, parts, body, &mut session).await;
    server.finish(session.as_deref(), &id, answer)
}

async fn answer(
    server: &Arc<Server>,
    parts: Parts,
    body: axum::body::Body,
    session: &mut Option<Arc<str>>,
) -> Result<Response, Refusal> {
    if server.stopping.is_stopped() {
        return Err(Refusal::closing());
    }
    let caller = Caller::of(&parts)?;
    let mut body: Value = read_json(&parts, body, &server.settings.limits).await?;
    clean(&mut body);
    if let Value::Object(body) = &body {
        server.handler.check(body)?;
    }
    let body = check::body(body)?;
    let guard = conversation_guard(server, &caller, &body)?;
    let ready = prepare(server, &parts, caller, body, guard).await?;
    *session = Some(Arc::clone(&ready.exchange.session_id));
    ready.start(server).await
}

/// One conversation has one turn at a time. Another one is refused at once.
fn conversation_guard(
    server: &Server,
    caller: &Caller,
    body: &JsonMap,
) -> Result<Option<TurnGuard>, Refusal> {
    let Some(id) = conversation_of(body) else {
        return Ok(None);
    };
    let user = caller.context.user_id.as_deref().unwrap_or_default();
    let key = (user.to_owned(), id.to_owned());
    let guard = server.turns.start_now(&key);
    guard.map(Some).ok_or_else(Refusal::locked)
}

/// A checked request. Nothing is saved yet.
struct Ready {
    exchange: Exchange,
    head: Head,
    input: Vec<JsonMap>,
    guard: Option<TurnGuard>,
}

async fn prepare(
    server: &Server,
    parts: &Parts,
    caller: Caller,
    body: JsonMap,
    guard: Option<TurnGuard>,
) -> Result<Ready, Refusal> {
    let Caller { mut context, owner } = caller;
    let id = new_response_id(parts, &body)?;
    let config = server.config.now();
    let session_id = session_id(&config, &body);
    context.session_id = Some(Arc::clone(&session_id));
    // The texts of a scope come from the host itself.
    let scope = RequestScope::new(&config, &context, Some(&id));
    let scope = scope.map_err(|error| Arc::from(error.message()));
    let is_known = scope.is_ok();
    let flag = |name| check::is_set(&body, name);
    let mode = Mode {
        stream: flag("stream"),
        background: flag("background"),
        // Without a user the answer would belong to everybody.
        stored: body.get("store") != Some(&Value::Bool(false)) && is_known,
    };
    let previous: Option<Arc<str>> = filled(&body, "previous_response_id").map(Into::into);
    let conversation: Option<Arc<str>> = conversation_of(&body).map(Into::into);
    let mut input = items::expand(body.get("input"));
    let mut history = Vec::new();
    if is_known {
        let failed = |error| {
            let what = "Failed to read the input of a hosted response";
            Refusal::of_store(&server.settings.telemetry, what, error)
        };
        let resolve = items::resolve(server.store.as_ref(), &owner, input);
        let before = async {
            if previous.is_none() && conversation.is_none() {
                return Ok(Vec::new());
            }
            let limit = Some(server.settings.history);
            let store = &server.store;
            store
                .history(&owner, previous.as_deref(), conversation.as_deref(), limit)
                .await
        };
        let (resolved, before) = tokio::join!(resolve, before);
        input = resolved.map_err(failed)?;
        history = match before {
            Ok(ids) => ids,
            Err(error) if is_missing(&error) => {
                let id = previous.as_deref().or(conversation.as_deref());
                return Err(Refusal::not_found(id.unwrap_or_default()));
            }
            Err(error) => return Err(failed(error)),
        };
    }
    let saved = items::to_store(&input, &id);
    let item_ids = saved.iter().filter_map(|item| text(item, "id"));
    let item_ids = item_ids.map(str::to_owned).collect();
    let owner_scope = owner_scope(&config, &context, scope.as_ref().ok());
    let head = head(&id, &session_id, &body, mode.background);
    let exchange = Exchange {
        body: Arc::new(body),
        context,
        scope,
        owner_scope,
        owner,
        store: Arc::clone(&server.store),
        id,
        conversation,
        previous,
        session_id,
        items: Arc::new(input),
        item_ids,
        history,
        mode,
        is_recovery: false,
        stop: StopToken::new(),
        closing: server.open.closing().clone(),
    };
    Ok(Ready {
        exchange,
        head,
        input: saved,
        guard,
    })
}

/// What each version of the answer has from its request.
pub(crate) fn head(id: &Arc<str>, session_id: &str, body: &JsonMap, background: bool) -> Head {
    let own = |name: &str| text(body, name).map(str::to_owned);
    Head {
        id: id.to_string(),
        agent: body
            .get("agent_reference")
            .filter(|it| it.is_object())
            .cloned(),
        session_id: session_id.to_owned(),
        conversation_id: conversation_of(body).map(str::to_owned),
        previous_id: own("previous_response_id").filter(|id| !id.is_empty()),
        model: own("model").map(|name| name.trim().to_owned()),
        metadata: body.get("metadata").filter(|it| it.is_object()).cloned(),
        background: Some(background),
    }
}

fn new_response_id(parts: &Parts, body: &JsonMap) -> Result<Arc<str>, Refusal> {
    let given = parts.headers.get(RESPONSE_ID);
    let given = given.and_then(|id| id.to_str().ok()).map(str::trim);
    let given = given
        .filter(|id| !id.is_empty())
        .or_else(|| text(body, "response_id").map(str::trim));
    if let Some(id) = given {
        check::response_id(id)?;
        return Ok(id.into());
    }
    let near = filled(body, "previous_response_id").or_else(|| conversation_of(body));
    Ok(ids::new_id("caresp", near.unwrap_or_default()).into())
}

/// The sandbox that the answer names. A name in the body is only compared with the one of the service, and it opens nothing.
fn session_id(config: &HostConfig, body: &JsonMap) -> Arc<str> {
    let is_named = |id: &&str| !id.trim().is_empty();
    let named = text(body, "agent_session_id").filter(is_named);
    let named = named.or(Some(config.session_id.as_str()).filter(is_named));
    if let Some(id) = named {
        return id.trim().into();
    }
    let near = conversation_of(body).or_else(|| filled(body, "previous_response_id"));
    let mut id = match near {
        Some(near) => {
            let agent = body.get("agent_reference");
            let of_agent = |name: &str| agent.and_then(|it| it.get(name)?.as_str());
            let seed = format!(
                "{}:{}:{}",
                of_agent("name").unwrap_or("server-default-agent"),
                of_agent("version").unwrap_or_default(),
                ids::partition_key(near).unwrap_or(near)
            );
            let hash = Sha256::digest(seed);
            hash.iter().fold(String::new(), |mut text, byte| {
                use std::fmt::Write as _;
                // A `String` takes each text.
                let _ = write!(text, "{byte:02x}");
                text
            })
        }
        None => format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple()),
    };
    id.truncate(SESSION_LETTERS);
    id.into()
}

impl Ready {
    async fn start(self, server: &Arc<Server>) -> Result<Response, Refusal> {
        let mode = self.exchange.mode;
        let span = tracing::info_span!("hosted_response", response_id = %self.exchange.id);
        let record = Arc::new(Record::new(mode, self.exchange.stop.clone()));
        let user = self.exchange.owner.user.as_ref();
        let place = server
            .records
            .reserve(user, &self.exchange.id, Arc::clone(&record));
        let place = place.ok_or_else(Refusal::id_in_use)?;
        let stop = self.exchange.stop.clone();
        // From here on the answer always reaches its end, because the place is free only then.
        let job = |sink, created| Job {
            server: Arc::clone(server),
            exchange: self.exchange,
            head: self.head,
            start: Start::New(self.input),
            sink,
            place,
            guard: self.guard,
            created,
        };
        // Only a stored answer can wait without a word.
        let silence = server.settings.silence.filter(|_| mode.stored);
        let silence = silence.unwrap_or(Duration::MAX);
        if !mode.background {
            let in_span = span.enter();
            if mode.stream {
                let work = Work::start(stop, |out| {
                    let job = job(Sink::Reader(out), None);
                    async move {
                        // A stream has its errors as events.
                        let _ = job.run().await;
                    }
                });
                return Ok(events(
                    work.filter_map(|event| async { event.ok() }),
                    silence,
                ));
            }
            let work = Work::start(stop, |out| {
                let job = job(Sink::Nowhere, None);
                async move { out.send(job.run().await).await }
            });
            drop(in_span);
            return whole(work).await;
        }
        if let Some(journal) = record.events.clone() {
            let job = job(Sink::Journal(journal.clone()), None);
            tokio::spawn(job.run().instrument(span));
            return Ok(events(replay(&journal, 0), silence));
        }
        let (created, is_created) = oneshot::channel();
        // An answer that is not in the store gives all its events to its only reader.
        let sink = Sink::Nowhere;
        let work = tokio::spawn(job(sink, Some(created)).run().instrument(span));
        let now = match is_created.await {
            Ok(now) => now,
            // It ended before it was in the store.
            Err(_) => match work.await {
                Ok(end) => end?,
                Err(_) => return Err(Refusal::broken(ErrorSource::Upstream)),
            },
        };
        Ok(json(StatusCode::OK, &now))
    }
}

async fn whole(mut work: Work<Result<Value, Refusal>>) -> Result<Response, Refusal> {
    match work.next().await {
        Some(Ok(end)) => Ok(json(StatusCode::OK, &end?)),
        _ => Err(Refusal::broken(ErrorSource::Upstream)),
    }
}

/// The events of an answer from one number on. A reader that leaves stops nothing.
pub(super) fn replay(
    journal: &Journal<String>,
    from: u64,
) -> impl Stream<Item = String> + Send + 'static {
    let read = |reader: Option<JournalReader<String>>| async move {
        let mut reader = reader?;
        if let Ok(event) = reader.next().await {
            return Some((event?, Some(reader)));
        }
        let text = "The events are not here any more. Read the response without stream=true.";
        let error = json!({"type": "error", "code": "stream_expired", "message": text});
        let event = agent_framework_hosting::sse::event("error", &error);
        Some((event.unwrap_or_default(), None))
    };
    stream::unfold(Some(journal.read(from)), read)
}
