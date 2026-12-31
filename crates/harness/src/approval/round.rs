//! The rounds of one run: the answers go in, the requests come out.

use std::collections::BTreeSet;

use agent_framework_core::Delivery;
use agent_framework_core::types::{
    AgentResponse, AgentResponseUpdate, Content, Error, ErrorKind, Message, Result, Role,
};
use futures_util::StreamExt as _;

use super::answer::without_scope;
use super::state::{OneBudget, State, request_id};
use super::taken::{Asked, Taken};
use super::{ToolApproval, ToolApprovalRule};
use crate::rounds::{Keep, Opened, Rounds, Total};

/// Runs the agent until its answer has no request that the rules allow alone.
pub(super) async fn run(
    approval: ToolApproval,
    state: State,
    mut rounds: Rounds,
) -> Result<AgentResponse> {
    // Another run of this session would mix its answers with the ones of this run.
    drop(state.session.begin_run()?);
    let mut input = take_answers(&state, std::mem::take(&mut rounds.request.input))?;
    approve_queue(&approval, &state, &rounds).await?;
    if let Some(mut request) = state.next_request(&mut input)? {
        // The model hears nothing before each request has an answer.
        without_scope(&mut request);
        let message = Message::new(Role::ASSISTANT, vec![request]);
        let mut update = AgentResponseUpdate::new(message.contents.clone());
        update.role = Some(Role::ASSISTANT);
        rounds.send(update).await;
        return Ok(AgentResponse::new(vec![message]));
    }
    let _budget = OneBudget::begin(&state.session);
    let mut total = Total::new(match rounds.request.delivery {
        Delivery::Streamed => Keep::All,
        Delivery::Whole => Keep::Last,
    });
    loop {
        let mut taken = state.take(rounds.metadata().get().cloned())?;
        let messages = taken.messages(std::mem::take(&mut input));
        let end = match rounds.open(messages).await {
            Ok(opened) => finish(&approval, &state, &mut rounds, opened, &mut taken).await,
            Err(error) => Err(error),
        };
        let (answer, goes_on) =
            end.inspect_err(|error| taken.has_failed(error, rounds.stop_token()))?;
        drop(taken);
        total.add(answer);
        if !goes_on {
            return Ok(total.finish());
        }
    }
}

/// Takes the answers of the caller out of the messages. Nobody else decides whether they count.
///
/// What stands beside a new answer goes into the session together with it: when the run breaks, both are there or none.
fn take_answers(state: &State, input: Vec<Message>) -> Result<Vec<Message>> {
    let mut rest = Vec::with_capacity(input.len());
    let mut all = Vec::new();
    let mut has_new = false;
    for mut message in input {
        let is_answer = |content: &Content| content.as_approval_response().is_some();
        if !message.contents.iter().any(is_answer) {
            rest.push(message);
            continue;
        }
        let contents = std::mem::take(&mut message.contents);
        let (answers, others): (Vec<_>, Vec<_>) = contents.into_iter().partition(is_answer);
        for answer in &answers {
            has_new |= state.collect(answer)?;
        }
        all.extend(answers);
        if !others.is_empty() {
            message.contents = others;
            rest.push(message);
        }
    }
    if has_new {
        let asked = Asked::of(&all);
        // With the requests, the input is the whole conversation. It also has what waits from the last time.
        let is_whole = rest.iter().any(|message| asked.is_in(message));
        state.keep_input(rest, is_whole)?;
        return Ok(Vec::new());
    }
    if !all.is_empty() {
        return state.without_waiting(rest);
    }
    Ok(rest)
}

/// A new rule can also allow requests that wait in the queue.
async fn approve_queue(approval: &ToolApproval, state: &State, rounds: &Rounds) -> Result<()> {
    let queued = state.queued()?;
    if queued.is_empty() {
        return Ok(());
    }
    let decided = decide(approval, state, rounds, &queued).await?;
    let approved: Vec<_> = decided.into_iter().filter_map(|(_, yes)| yes).collect();
    if approved.is_empty() {
        return Ok(());
    }
    state.sort(approved, Vec::new())
}

/// Each request with the yes of a rule, or without one.
async fn decide<'a>(
    approval: &ToolApproval,
    state: &State,
    rounds: &Rounds,
    requests: &'a [Content],
) -> Result<Vec<(&'a Content, Option<Content>)>> {
    let rules = state.rules()?;
    let mut decided = Vec::with_capacity(requests.len());
    for request in requests {
        let is_allowed = rounds.until_stopped(allows(approval, &rules, request));
        let answer = if is_allowed.await? {
            state.yes_to(request)?
        } else {
            None
        };
        decided.push((request, answer));
    }
    Ok(decided)
}

async fn allows(approval: &ToolApproval, rules: &[ToolApprovalRule], request: &Content) -> bool {
    let body = request.as_approval_request();
    match body.and_then(|body| body.function_call.as_function_call()) {
        Some(call) => approval.allows(rules, call).await,
        None => false,
    }
}

/// Reads one round to its end, and gives the caller what it may see. The second value: all requests have a yes, so the run goes on.
///
/// From the first request on, the updates wait until the round ends. Only then it is clear which request the caller sees.
async fn finish(
    approval: &ToolApproval,
    state: &State,
    rounds: &mut Rounds,
    opened: Opened,
    taken: &mut Taken,
) -> Result<(AgentResponse, bool)> {
    let Some(mut reply) = opened.reply else {
        taken.is_answered();
        return Ok((AgentResponse::default(), false));
    };
    let mut held = Vec::new();
    while let Some(update) = reply.next().await {
        let update = update?;
        if held.is_empty() && !update.contents.iter().any(is_request) {
            rounds.send(update).await;
        } else {
            held.push(update);
        }
    }
    let mut answer = reply.finish().await?;
    taken.is_answered();
    let requests: Vec<Content> = requests_of(&answer).cloned().collect();
    refuse_double_ids(&requests)?;
    let has_other = answer
        .user_input_requests()
        .any(|content| !is_request(content));
    let mut approved = Vec::new();
    let mut open = Vec::new();
    if opened.is_ended {
        open = requests;
    } else {
        for (request, answer) in decide(approval, state, rounds, &requests).await? {
            match answer {
                Some(answer) => approved.push(answer),
                None => open.push(request.detached()),
            }
        }
    }
    let goes_on = !approved.is_empty() && open.is_empty() && !has_other;
    // The host answers its calls all at the same time, so there is only one pause for all.
    let count = if has_other || opened.is_ended {
        open.len()
    } else {
        1
    };
    let shown: Vec<String> = open
        .iter()
        .take(count)
        .map(request_id)
        .map(str::to_owned)
        .collect();
    let shown: BTreeSet<&str> = shown.iter().map(String::as_str).collect();
    if !approved.is_empty() || !open.is_empty() {
        state.sort(approved, open)?;
    }
    for update in held {
        if let Some(update) = visible(update, &shown) {
            // No wait is between the two steps. So a request is out of the queue exactly when the caller has it.
            let ids = update.contents.iter().filter(|content| is_request(content));
            state.show(&ids.map(request_id).collect())?;
            rounds.send(update).await;
        }
    }
    answer.messages.retain_mut(|message| {
        if message.contents.is_empty() {
            return true;
        }
        message.contents.retain_mut(|content| keep(content, &shown));
        !message.contents.is_empty()
    });
    state.show(&shown)?;
    Ok((answer, goes_on))
}

fn is_request(content: &Content) -> bool {
    content.as_approval_request().is_some()
}

fn requests_of(answer: &AgentResponse) -> impl Iterator<Item = &Content> {
    let contents = answer.messages.iter().flat_map(|message| &message.contents);
    contents.filter(|content| is_request(content))
}

/// Two requests with one id: nobody could say which call an answer means.
fn refuse_double_ids(requests: &[Content]) -> Result<()> {
    let mut seen = BTreeSet::new();
    let mut double = BTreeSet::new();
    for id in requests.iter().map(request_id) {
        if !seen.insert(id) {
            double.insert(id);
        }
    }
    if double.is_empty() {
        return Ok(());
    }
    let ids: Vec<_> = double.into_iter().collect();
    let text = format!("Duplicate approval request id: {}.", ids.join(", "));
    Err(Error::new(ErrorKind::AgentInvalidResponse, text))
}

/// Removes the requests that the caller must not see. `None`: nothing is left.
fn visible(mut update: AgentResponseUpdate, shown: &BTreeSet<&str>) -> Option<AgentResponseUpdate> {
    if update.contents.is_empty() {
        return Some(update);
    }
    update.contents.retain_mut(|content| keep(content, shown));
    if !update.contents.is_empty() {
        return Some(update);
    }
    let has_data = update
        .additional_properties
        .as_ref()
        .is_some_and(|properties| !properties.is_empty());
    if !has_data && update.operation_state.is_none() {
        return None;
    }
    // Only data of the whole answer is left. It must not begin a message.
    update.role = None;
    update.author_name = None;
    update.message_id = None;
    update.merge_mode = None;
    Some(update)
}

fn keep(content: &mut Content, shown: &BTreeSet<&str>) -> bool {
    if !is_request(content) {
        return true;
    }
    without_scope(content);
    shown.contains(request_id(content))
}
