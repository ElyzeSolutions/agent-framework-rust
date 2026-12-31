//! Reads, stops and deletes a stored answer.

use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::types::JsonMap;
use agent_framework_foundry_hosting::StoreError;
use agent_framework_hosting::web::{events, json};
use axum::extract::{Path, Query, State};
use axum::response::Response;
use http::StatusCode;
use http::request::Parts;
use serde_json::{Value, json};

use super::create::replay;
use super::orphan;
use super::records::Record;
use super::{Caller, Refusal, Server};
use crate::answer::{Answer, End, Head};
use crate::clean::{clean_map, cleaned};
use crate::convert::text;
use crate::ids;
use crate::store::ItemPage;

/// How long a caller waits until its answer has stopped.
const STOPS_IN: Duration = Duration::from_secs(10);

type Params = Vec<(String, String)>;
type Answered = Result<Response, Refusal>;

fn param<'a>(query: &'a Params, name: &str) -> Option<&'a str> {
    let mut values = query.iter().filter(|(key, _)| key == name);
    values.next_back().map(|(_, value)| value.as_str())
}

fn check_id(id: &str) -> Result<(), Refusal> {
    if ids::is_valid(id) {
        return Ok(());
    }
    let shown: String = id.chars().take(128).collect();
    let refusal = Refusal::wrong("invalid_parameters", "Malformed identifier.");
    Err(refusal.of(format!("responseId{{{shown}}}")))
}

fn ok(answer: &Value) -> Response {
    json(StatusCode::OK, answer)
}

fn public(mut answer: JsonMap) -> Value {
    clean_map(&mut answer);
    Value::Object(answer)
}

/// Does the work of a route for one caller.
async fn with_caller<F>(
    server: &Arc<Server>,
    parts: &Parts,
    id: &str,
    work: impl FnOnce(Caller) -> F,
) -> Response
where
    F: Future<Output = Answered>,
{
    let (request, answer) = match check_id(id).and_then(|()| server.known_caller(parts)) {
        Ok(caller) => (Arc::clone(&caller.context.request_id), work(caller).await),
        Err(refusal) => (Arc::from(""), Err(refusal)),
    };
    server.finish(None, &request, answer)
}

impl Server {
    fn store_failed(&self, error: StoreError) -> Refusal {
        let what = "The store of the hosted responses failed";
        Refusal::of_store(&self.settings.telemetry, what, error)
    }

    fn record(&self, caller: &Caller, id: &str) -> Option<Arc<Record>> {
        self.records.get(caller.owner.user.as_ref(), id)
    }

    /// The saved answer, after a look for a process that left it open.
    async fn saved(self: &Arc<Self>, caller: &Caller, id: &str) -> Result<JsonMap, Refusal> {
        let answer = orphan::load(self, caller, id).await;
        let answer = answer.map_err(|error| self.store_failed(error))?;
        answer.ok_or_else(|| Refusal::not_found(id))
    }
}

pub(super) async fn read(
    State(server): State<Arc<Server>>,
    Path(id): Path<String>,
    Query(query): Query<Params>,
    parts: Parts,
) -> Response {
    let work = |caller| read_one(&server, caller, &id, &query);
    with_caller(&server, &parts, &id, work).await
}

async fn read_one(server: &Arc<Server>, caller: Caller, id: &str, query: &Params) -> Answered {
    let wants_events = param(query, "stream").is_some_and(|it| it.eq_ignore_ascii_case("true"));
    let record = server.record(&caller, id);
    if wants_events {
        return read_events(server, &caller, id, record, query).await;
    }
    if let Some(record) = record {
        // An answer that is not stored belongs only to the request that made it.
        let is_visible = record.mode.stored && (record.mode.background || record.is_done());
        let now = record.public().filter(|_| is_visible);
        return now
            .map(|now| ok(&now))
            .ok_or_else(|| Refusal::not_found(id));
    }
    let answer = server.saved(&caller, id).await?;
    // A program that asks for an answer in the foreground must not see half of it.
    let is_background = answer.get("background") == Some(&Value::Bool(true));
    if orphan::is_open(&answer) && !is_background {
        return Err(Refusal::not_found(id));
    }
    Ok(ok(&public(answer)))
}

async fn read_events(
    server: &Arc<Server>,
    caller: &Caller,
    id: &str,
    record: Option<Arc<Record>>,
    query: &Params,
) -> Answered {
    let cannot = |why: &str| {
        let text =
            format!("This response cannot be streamed because it was not created with {why}.");
        Err(Refusal::invalid(text, "stream"))
    };
    let Some(record) = record else {
        first_event(query)?;
        let answer = server.saved(caller, id).await?;
        return if answer.get("background") == Some(&Value::Bool(true)) {
            cannot("stream=true or the stream TTL has expired")
        } else {
            cannot("background=true")
        };
    };
    if !record.mode.stored {
        return Err(Refusal::not_found(id));
    }
    let Some(journal) = &record.events else {
        return if record.mode.background {
            cannot("stream=true")
        } else {
            cannot("background=true")
        };
    };
    let from = first_event(query)?;
    let silence = server.settings.silence.unwrap_or(Duration::MAX);
    Ok(events(replay(journal, from), silence))
}

/// The number of the first event that the caller wants.
fn first_event(query: &Params) -> Result<u64, Refusal> {
    let Some(after) = param(query, "starting_after") else {
        return Ok(0);
    };
    let after: i64 = after
        .trim()
        .parse()
        .map_err(|_| Refusal::invalid("starting_after must be an integer", "starting_after"))?;
    // Before the first event is the same as from the start.
    Ok(u64::try_from(after).map_or(0, |after| after.saturating_add(1)))
}

pub(super) async fn cancel(
    State(server): State<Arc<Server>>,
    Path(id): Path<String>,
    parts: Parts,
) -> Response {
    let work = |caller| cancel_one(&server, caller, &id);
    with_caller(&server, &parts, &id, work).await
}

/// Why an answer that ended cannot be cancelled. `None`: it still works, or it is cancelled already.
fn too_late(status: Option<&str>) -> Option<Refusal> {
    let text = match status? {
        "completed" => "Cannot cancel a completed response.",
        "failed" => "Cannot cancel a failed response.",
        "incomplete" => "Cannot cancel a response in terminal state.",
        _ => return None,
    };
    Some(Refusal::invalid(text, "response_id"))
}

fn status_of(answer: &Value) -> Option<&str> {
    answer.get("status")?.as_str()
}

async fn cancel_one(server: &Arc<Server>, caller: Caller, id: &str) -> Answered {
    let in_foreground = || Refusal::invalid("Cannot cancel a synchronous response.", "response_id");
    let mut record = server.record(&caller, id);
    if record.is_none() {
        let answer = server.saved(&caller, id).await?;
        let is_background = answer.get("background") == Some(&Value::Bool(true));
        if !is_background && orphan::is_open(&answer) {
            return Err(Refusal::not_found(id));
        }
        if !is_background {
            return Err(in_foreground());
        }
        // An answer from before a restart can work again now.
        record = server.record(&caller, id);
        if record.is_none() {
            return end_saved(id, answer);
        }
    }
    let Some(record) = record else {
        return Err(Refusal::not_found(id));
    };
    if !record.mode.stored || (!record.mode.background && !record.is_done()) {
        return Err(Refusal::not_found(id));
    }
    if !record.mode.background {
        return Err(in_foreground());
    }
    if !record.is_done() {
        record.stop.stop("the caller cancelled the response");
        // The run saves what it has. A slow tool goes on without the caller.
        let _ = tokio::time::timeout(STOPS_IN, record.done()).await;
    }
    let mut now = record.public().ok_or_else(|| Refusal::not_found(id))?;
    if let Some(refusal) = too_late(status_of(&now)) {
        return Err(refusal);
    }
    if status_of(&now) != Some("cancelled")
        && let Value::Object(answer) = now
    {
        now = Value::Object(cancelled(id, answer));
    }
    Ok(ok(&cleaned(&now)))
}

fn cancelled(id: &str, answer: JsonMap) -> JsonMap {
    let head = Head {
        id: id.to_owned(),
        ..Head::default()
    };
    let mut answer = Answer::restored(head, answer, false);
    answer.set_end(&End::Cancelled, None);
    answer.stored()
}

/// Cancels an answer that no process of this sandbox writes.
fn end_saved(id: &str, answer: JsonMap) -> Answered {
    if let Some(refusal) = too_late(text(&answer, "status")) {
        return Err(refusal);
    }
    if orphan::is_open(&answer) {
        // Another sandbox can still write it, and only that one can stop it.
        return Err(Refusal::not_found(id));
    }

    Ok(ok(&public(answer)))
}

pub(super) async fn delete(
    State(server): State<Arc<Server>>,
    Path(id): Path<String>,
    parts: Parts,
) -> Response {
    let work = |caller| delete_one(&server, caller, &id);
    with_caller(&server, &parts, &id, work).await
}

async fn delete_one(server: &Arc<Server>, caller: Caller, id: &str) -> Answered {
    let in_flight = || Refusal::invalid("Cannot delete an in-flight response.", "response_id");
    if let Some(record) = server.record(&caller, id) {
        if !record.mode.stored || (!record.mode.background && !record.is_done()) {
            return Err(Refusal::not_found(id));
        }
        if !record.is_done() {
            let now = record.public();
            if now.as_ref().and_then(status_of) == Some("in_progress") {
                return Err(in_flight());
            }
            record.done().await;
        }
    } else {
        let answer = server.saved(&caller, id).await?;
        if orphan::is_open(&answer) {
            return Err(in_flight());
        }
    }
    let deleted = server.store.delete(&caller.owner, id).await;
    let deleted = deleted.map_err(|error| server.store_failed(error))?;
    server.records.forget(caller.owner.user.as_ref(), id);
    if !deleted {
        return Err(Refusal::not_found(id));
    }
    Ok(ok(
        &json!({"id": id, "object": "response", "deleted": true}),
    ))
}

pub(super) async fn input_items(
    State(server): State<Arc<Server>>,
    Path(id): Path<String>,
    Query(query): Query<Params>,
    parts: Parts,
) -> Response {
    let work = |caller| list_input(&server, caller, &id, &query);
    with_caller(&server, &parts, &id, work).await
}

async fn list_input(server: &Server, caller: Caller, id: &str, query: &Params) -> Answered {
    let limit = param(query, "limit").unwrap_or("20").trim().parse::<i64>();
    let limit = limit
        .map_err(|_| Refusal::invalid("limit must be an integer between 1 and 100", "limit"))?;
    let limit = usize::try_from(limit)
        .ok()
        .filter(|it| (1..=100).contains(it));
    let limit =
        limit.ok_or_else(|| Refusal::invalid("limit must be between 1 and 100", "limit"))?;
    let order = param(query, "order").unwrap_or("desc").to_ascii_lowercase();
    if order != "asc" && order != "desc" {
        return Err(Refusal::invalid("order must be 'asc' or 'desc'", "order"));
    }
    let mut page = ItemPage {
        limit,
        is_ascending: order == "asc",
        after: param(query, "after").map(str::to_owned),
        before: param(query, "before").map(str::to_owned),
    };
    let read = |page: ItemPage| async {
        let items = server.store.input_items(&caller.owner, id, page).await;
        let items = items.map_err(|error| server.store_failed(error))?;
        items.ok_or_else(|| Refusal::not_found(id))
    };
    let items = read(page.clone()).await?;
    let id_of = |item: Option<&JsonMap>| item.and_then(|it| text(it, "id")).map(str::to_owned);
    let (first, last) = (id_of(items.first()), id_of(items.last()));
    // One more look says whether there are more.
    let has_more = if items.len() == limit && last.is_some() {
        page.after.clone_from(&last);
        page.limit = 1;
        !read(page).await?.is_empty()
    } else {
        false
    };
    let items: Vec<Value> = items.into_iter().map(public).collect();
    Ok(ok(&json!({
        "object": "list",
        "data": items,
        "first_id": first,
        "last_id": last,
        "has_more": has_more,
    })))
}
