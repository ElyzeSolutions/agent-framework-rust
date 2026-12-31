//! Answers that a stopped process left open.
//!
//! The process can end at each moment. Its answer then says "in progress" in the store for ever. The next request that meets such an
//! answer ends it, or goes on with it when the agent can do that.

use std::sync::Arc;

use agent_framework_core::StopToken;
use agent_framework_core::types::JsonMap;
use agent_framework_foundry_hosting::{RequestScope, StoreResult};
use serde_json::Value;
use tracing::Instrument as _;

use super::create::head;
use super::exchange::{Exchange, Mode, Sink};
use super::job::{ITEMS, Job, REQUEST, SANDBOX, Start};
use super::records::Record;
use super::{Caller, Server, owner_scope};
use crate::answer::{Answer, End};
use crate::clean::PRIVATE;
use crate::convert::{filled, text};
use crate::failure::Failure;
use crate::store::{ItemPage, conversation_of};

const PAGE: usize = 100;

pub(super) fn is_open(answer: &JsonMap) -> bool {
    matches!(text(answer, "status"), Some("in_progress" | "queued"))
}

fn note<'a>(answer: &'a JsonMap, name: &str) -> Option<&'a Value> {
    answer.get(PRIVATE)?.get(name)
}

/// An answer that is open and that nobody in this sandbox writes. One of another sandbox can still work there.
fn is_orphan(server: &Server, answer: &JsonMap) -> bool {
    let sandbox = note(answer, SANDBOX).and_then(Value::as_str);
    is_open(answer) && sandbox == Some(&*server.config.now().session_id)
}

/// The saved answer. When it is an orphan, this ends it or starts it again before.
pub(super) async fn load(
    server: &Arc<Server>,
    caller: &Caller,
    id: &str,
) -> StoreResult<Option<JsonMap>> {
    let owner = &caller.owner;
    let Some(answer) = server.store.get(owner, id).await? else {
        return Ok(None);
    };
    if !is_orphan(server, &answer) || server.stopping.is_stopped() {
        return Ok(Some(answer));
    }
    // Two requests can meet the same orphan. Only one of them gets the place.
    let request = note(&answer, REQUEST).and_then(Value::as_object).cloned();
    let request = request.filter(|_| server.handler.can_resume());
    let mode = Mode {
        // The events from before are lost, so nobody can read the new ones from the start.
        stream: false,
        background: answer.get("background") == Some(&Value::Bool(true)),
        stored: true,
    };
    let record = Arc::new(Record::new(mode, StopToken::new()));
    let user = owner.user.as_ref();
    let Some(place) = server.records.reserve(user, &id.into(), record) else {
        return Ok(Some(answer));
    };
    // The run can have ended between the read and the reservation. It saves its end before it leaves its place.
    let Some(answer) = server.store.get(owner, id).await? else {
        return Ok(None);
    };
    if !is_orphan(server, &answer) {
        return Ok(Some(answer));
    }
    let Some(request) = request else {
        let ended = failed(id, answer);
        server.store.update(owner, ended.clone()).await?;
        return Ok(Some(ended));
    };
    tracing::info!("a hosted response goes on after a restart");
    let count = note(&answer, ITEMS).and_then(Value::as_u64);
    let count = usize::try_from(count.unwrap_or_default()).unwrap_or(usize::MAX);
    let input = input(server, caller, id, count).await?;
    let exchange = exchange(
        server,
        caller,
        id,
        request,
        input,
        &answer,
        mode,
        &place.record,
    );
    let head = head(&exchange.id, &exchange.session_id, &exchange.body, true);
    let job = Job {
        server: Arc::clone(server),
        exchange,
        head,
        start: Start::Restored(answer.clone()),
        sink: Sink::Nowhere,
        place,
        guard: None,
        created: None,
    };
    let span = tracing::info_span!("hosted_response", response_id = %id);
    tokio::spawn(job.run().instrument(span));
    Ok(Some(answer))
}

/// Nobody can say what the lost run did, so the answer says that it failed.
fn failed(id: &str, answer: JsonMap) -> JsonMap {
    let head = crate::answer::Head {
        id: id.to_owned(),
        ..crate::answer::Head::default()
    };
    let mut answer = Answer::restored(head, answer, false);
    answer.notes.remove(REQUEST);
    answer.notes.remove(ITEMS);
    let end = Failure::broken("the process stopped").to_end();
    debug_assert!(matches!(end, End::Failed { .. }));
    answer.set_end(&end, None);
    answer.stored()
}

/// The last items before the answer: its own input.
async fn input(
    server: &Server,
    caller: &Caller,
    id: &str,
    count: usize,
) -> StoreResult<Vec<JsonMap>> {
    let mut newest_first = Vec::new();
    let mut after = None;
    while newest_first.len() < count {
        let page = ItemPage {
            limit: PAGE.min(count - newest_first.len()),
            after: after.take(),
            ..ItemPage::default()
        };
        let page = server.store.input_items(&caller.owner, id, page).await?;
        let Some(page) = page.filter(|page| !page.is_empty()) else {
            break;
        };
        after = page.last().and_then(|it| text(it, "id")).map(str::to_owned);
        newest_first.extend(page);
        if after.is_none() {
            break;
        }
    }
    newest_first.reverse();
    Ok(newest_first)
}

#[expect(
    clippy::too_many_arguments,
    reason = "each one is a part of the saved request"
)]
fn exchange(
    server: &Server,
    caller: &Caller,
    id: &str,
    request: JsonMap,
    input: Vec<JsonMap>,
    answer: &JsonMap,
    mode: Mode,
    record: &Record,
) -> Exchange {
    let config = server.config.now();
    let id: Arc<str> = id.into();
    let mut context = caller.context.clone();
    let session_id = text(answer, "agent_session_id").unwrap_or(&config.session_id);
    let session_id: Arc<str> = session_id.into();
    context.session_id = Some(Arc::clone(&session_id));
    let scope = RequestScope::new(&config, &context, Some(&id));
    let scope = scope.map_err(|error| Arc::from(error.message()));
    let item_ids = input.iter().filter_map(|item| text(item, "id"));
    Exchange {
        owner_scope: owner_scope(&config, &context, scope.as_ref().ok()),
        item_ids: item_ids.map(str::to_owned).collect(),
        conversation: conversation_of(&request).map(Into::into),
        previous: filled(&request, "previous_response_id").map(Into::into),
        body: Arc::new(request),
        context,
        scope,
        owner: caller.owner.clone(),
        store: Arc::clone(&server.store),
        id,
        session_id,
        items: Arc::new(input),
        history: Vec::new(),
        mode,
        is_recovery: true,
        stop: record.stop.clone(),
        closing: server.open.closing().clone(),
    }
}
