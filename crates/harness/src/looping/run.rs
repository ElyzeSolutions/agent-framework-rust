//! The rounds of one run.

use agent_framework_agent::{OwnKeys, Providers, RunEnd};
use agent_framework_core::telemetry::log_text;
use agent_framework_core::types::{
    AgentResponse, AgentResponseUpdate, Content, Error, ErrorKind, Message, Result,
    merge_properties,
};
use agent_framework_core::{AgentStream, ContextProvider, Delivery, FinishedTurn, StopToken};
use agent_framework_engine::SaveGate;
use futures_util::StreamExt as _;
use tokio::time::{Instant, sleep_until};

use super::meter::Meter;
use super::restore::Snapshot;
use super::{AgentLoop, Decision, EXIT_REASON, GO_ON, LAST_ROUND, LoopRound, TIME_OVER};
use crate::rounds::{Keep, Opened, Rounds, Total};

/// What became of one round.
enum Played {
    /// It has an answer. The second value: a middleware inside ended the run on purpose.
    Answer(Box<AgentResponse>, bool),
    /// A middleware inside ended the run without an answer.
    Nothing,
    /// The time was over before the round began.
    TooLate,
}

/// Messages for the next round.
struct NextInput {
    /// What the agent gets.
    all: Vec<Message>,
    /// The ones that the loop wrote. The caller sees them.
    new: Vec<Message>,
}

struct Run {
    setup: AgentLoop,
    rounds: Rounds,
    round: LoopRound,
    meter: Option<Meter>,
    snapshot: Option<Snapshot>,
    total: Total,
    /// The caller sees these before the next answer.
    unseen: Vec<Message>,
    /// The messages of the loop that belong between the last answer and the next one.
    between: Vec<Message>,
    is_streamed: bool,
    /// The last round has a note.
    has_new_note: bool,
}

/// Runs the agent until a condition, a limit, or a question to the caller ends the loop.
pub(super) async fn run(setup: AgentLoop, mut rounds: Rounds) -> Result<AgentResponse> {
    let meter = setup.budget.clone().map(Meter::start);
    if let Some(meter) = &meter
        && let Some(reason) = meter.exit_reason()
    {
        // Earlier runs used everything.
        let mut answer = AgentResponse::default();
        end_with(&mut answer, reason);
        meter.report().write(&mut answer.additional_properties);
        return Ok(answer);
    }
    let is_streamed = rounds.request.delivery == Delivery::Streamed;
    let mut input: Vec<Message> = setup.instructions.iter().map(Message::system).collect();
    input.append(&mut rounds.request.input);
    let session = rounds.request.session.clone();
    let snapshot = session.as_ref().filter(|_| setup.is_fresh);
    let snapshot = snapshot.map(|session| {
        let live = setup.conditions.iter().flat_map(|it| it.live_keys());
        let own = rounds.metadata().get::<OwnKeys>();
        let approvals = own.into_iter().flat_map(|own| own.approvals.clone());
        Snapshot::of(session, live.chain(approvals).collect())
    });
    let mut round = LoopRound::new(rounds.agent().clone(), session.clone());
    round.input.clone_from(&input);
    round.original_input = input;
    // A loop around this one ends the turn, not this one.
    let is_inside = rounds.request.values.get::<RunEnd>() == Some(&RunEnd::Iteration);
    let values = std::mem::take(&mut rounds.request.values);
    rounds.request.values = values.with(RunEnd::Iteration);
    let mut run = Run {
        snapshot: snapshot.transpose()?,
        total: Total::new(if setup.is_only_last || is_streamed {
            Keep::Last
        } else {
            Keep::All
        }),
        setup,
        rounds,
        round,
        meter,
        unseen: Vec::new(),
        between: Vec::new(),
        is_streamed,
        has_new_note: false,
    };
    let has_answer = run.play_all().await?;
    let mut answer = run.finish();
    if has_answer && !is_inside {
        run.end_turn(&answer).await?;
    }
    if let Some(meter) = &run.meter {
        meter.report().write(&mut answer.additional_properties);
    }
    Ok(answer)
}

impl Run {
    /// All rounds. The answer: at least one of them had an answer.
    async fn play_all(&mut self) -> Result<bool> {
        let mut input = NextInput {
            all: self.round.input.clone(),
            new: Vec::new(),
        };
        loop {
            let is_later = self.round.number > 0;
            if is_later && self.is_time_over() {
                end_with(&mut self.round.answer, TIME_OVER);
                return Ok(true);
            }
            if is_later && let Some(snapshot) = &self.snapshot {
                snapshot.restore()?;
                self.leave_out_rounds();
            }
            self.show(input.new);
            self.round.input.clone_from(&input.all);
            let (answer, is_ended) = match self.play(input.all).await? {
                Played::Answer(answer, is_ended) => (*answer, is_ended),
                Played::Nothing => return Ok(is_later),
                Played::TooLate => {
                    end_with(&mut self.round.answer, TIME_OVER);
                    return Ok(is_later);
                }
            };
            let last = std::mem::replace(&mut self.round.answer, answer);
            if is_later {
                self.total.add(last);
                self.total.add_messages(std::mem::take(&mut self.between));
            }
            let Some(next) = self.look(is_ended).await? else {
                return Ok(true);
            };
            input = next;
        }
    }

    /// The saves of the earlier rounds can wait for a check around the loop. A round with a fresh context does not see these rounds.
    fn leave_out_rounds(&self) {
        let request = &self.rounds.request;
        if let (Some(gate), Some(session)) = (request.values.get::<SaveGate>(), &request.session) {
            gate.leave_out(session);
        }
    }

    /// Keeps the messages that the loop wrote for the caller. A reader of a stream sees them together with the first part of the round
    /// that they start: when the time is over before, the agent never got them.
    fn show(&mut self, messages: Vec<Message>) {
        if self.setup.hides_input {
            return;
        }
        if self.is_streamed {
            self.unseen.clone_from(&messages);
        }
        self.between = messages;
    }

    /// Gives the kept messages to the reader. They belong to the answer with this id.
    async fn show_unseen(&mut self, response_id: Option<&str>) {
        if self.unseen.is_empty() {
            return;
        }
        let response_id = response_id.map_or_else(new_id, str::to_owned);
        for message in std::mem::take(&mut self.unseen) {
            let mut update = update_of(message);
            update.message_id.get_or_insert_with(new_id);
            update.response_id = Some(response_id.clone());
            self.rounds.send(update).await;
        }
    }

    /// One run of the agent.
    async fn play(&mut self, input: Vec<Message>) -> Result<Played> {
        let deadline = self.deadline();
        if is_over(deadline) {
            return Ok(Played::TooLate);
        }
        let stop = self.rounds.stop_token().clone();
        let opened = {
            let mut work = std::pin::pin!(self.rounds.open(input));
            tokio::select! {
                biased;
                opened = &mut work => opened?,
                () = until(deadline) => {
                    let error = stop_late(&stop, self.meter.as_ref());
                    // The work hears the stop, and ends in order.
                    if let Ok(Opened { reply: Some(mut reply), .. }) = work.await {
                        close(&mut reply).await;
                    }
                    return Err(error);
                }
            }
        };
        let Some(mut reply) = opened.reply else {
            return Ok(Played::Nothing);
        };
        loop {
            let update = if is_over(deadline) {
                None
            } else {
                tokio::select! {
                    biased;
                    update = reply.next() => Some(update),
                    () = until(deadline) => None,
                }
            };
            match update {
                None => {
                    let error = stop_late(&stop, self.meter.as_ref());
                    close(&mut reply).await;
                    return Err(error);
                }
                Some(None) => break,
                Some(Some(update)) => self.pass_on(update?, deadline.is_some()).await,
            }
        }
        let answer = {
            let mut work = std::pin::pin!(reply.finish());
            tokio::select! {
                biased;
                answer = &mut work => answer?,
                () = until(deadline) => {
                    let error = stop_late(&stop, self.meter.as_ref());
                    drop(work.await);
                    return Err(error);
                }
            }
        };
        self.show_unseen(answer.response_id.as_deref()).await;
        Ok(Played::Answer(Box::new(answer), opened.is_ended))
    }

    /// Gives an update of the agent to the caller. A request for an approval waits until the round has ended, when a limit of the time
    /// can still take it back.
    async fn pass_on(&mut self, mut update: AgentResponseUpdate, has_deadline: bool) {
        if let Some(meter) = &mut self.meter {
            meter.see(&update);
        }
        self.show_unseen(update.response_id.as_deref()).await;
        if let Some(properties) = &mut update.additional_properties {
            properties.remove(EXIT_REASON);
        }
        if has_deadline {
            update.contents.retain(|content| !is_request(content));
        }
        self.rounds.send(update).await;
    }

    /// Looks at a round that ended. `None`: the loop ends.
    async fn look(&mut self, is_ended: bool) -> Result<Option<NextInput>> {
        let is_waiting = self.round.answer.user_input_requests().next().is_some();
        self.round.answer.additional_properties.remove(EXIT_REASON);
        self.round.number = self.round.number.saturating_add(1);
        self.round.feedback = None;
        if let Some(meter) = &mut self.meter {
            meter.count(&self.round.answer, is_waiting)?;
        }
        if is_waiting {
            if self.deadline().is_some() {
                self.show_requests().await;
            }
            return Ok(None);
        }
        if is_ended {
            return Ok(None);
        }
        let mut decision = self.decide().await?;
        if decision.goes_on {
            decision.properties.remove(EXIT_REASON);
        }
        let properties = &mut self.round.answer.additional_properties;
        merge_properties(properties, decision.properties, true);
        self.round.feedback = decision.feedback;
        self.note_progress().await?;
        if !decision.goes_on {
            return Ok(None);
        }
        self.next_input(decision.input).await.map(Some)
    }

    /// First the limits, so nobody asks a judge for nothing.
    async fn decide(&self) -> Result<Decision> {
        if let Some(reason) = self.meter.as_ref().and_then(Meter::exit_reason) {
            return Ok(Decision::stop().because(reason));
        }
        if self
            .setup
            .max_rounds
            .is_some_and(|limit| self.round.number >= limit)
        {
            tracing::info!(rounds = self.round.number, "the loop had its last round");
            return Ok(Decision::stop().because(LAST_ROUND));
        }
        let mut all = Decision::stop();
        for condition in &self.setup.conditions {
            let decided = self.rounds.until_stopped(condition.decide(&self.round));
            let decided = decided.await??;
            merge_properties(&mut all.properties, decided.properties, true);
            if decided.goes_on {
                all.goes_on = true;
                all.feedback = decided.feedback;
                all.input = decided.input;
                break;
            }
            all.feedback = all.feedback.or(decided.feedback);
        }
        Ok(all)
    }

    async fn note_progress(&mut self) -> Result<()> {
        let note = match &self.setup.progress {
            Some(progress) => self.rounds.until_stopped(progress(&self.round)).await??,
            None => Some(self.round.answer.text().trim().to_owned()),
        };
        let note = note.filter(|note| !note.is_empty());
        self.has_new_note = note.is_some();
        self.round.progress.extend(note);
        Ok(())
    }

    async fn next_input(&self, decided: Option<Vec<Message>>) -> Result<NextInput> {
        let given = match &self.setup.next_input {
            Some(next) => {
                let given = self.rounds.until_stopped(next(&self.round)).await??;
                if given.is_none() && !self.setup.is_fresh {
                    return Ok(NextInput {
                        all: self.round.input.clone(),
                        new: Vec::new(),
                    });
                }
                given
            }
            None => decided,
        };
        let mut new = Vec::new();
        new.extend(self.progress_message());
        new.extend(given.unwrap_or_else(|| vec![Message::user(GO_ON)]));
        let status = self.meter.as_ref().and_then(Meter::status);
        new.extend(status.map(Message::user));
        if let Some(author) = &self.setup.input_author {
            for message in &mut new {
                message.author_name.get_or_insert_with(|| author.clone());
            }
        }
        let mut all = Vec::new();
        if self.setup.is_fresh {
            all.clone_from(&self.round.original_input);
        }
        all.extend(new.iter().cloned());
        Ok(NextInput { all, new })
    }

    /// The notes for the model. A session that goes on has the older ones already, so it gets only the one of this round.
    fn progress_message(&self) -> Option<Message> {
        let notes = &self.round.progress;
        let is_known = self.round.session.is_some() && !self.setup.is_fresh;
        let first = if is_known {
            notes.len().saturating_sub(self.has_new_note.into())
        } else {
            0
        };
        let notes = notes.get(first..).filter(|notes| !notes.is_empty())?;
        if !self.setup.shows_progress {
            return None;
        }
        let lines: Vec<String> = notes.iter().map(|note| format!("- {note}")).collect();
        let text = format!("Progress so far:\n{}", lines.join("\n"));
        Some(Message::user(text))
    }

    /// The approval requests of the answer that were held back.
    async fn show_requests(&mut self) {
        let answer = &self.round.answer;
        let updates: Vec<_> = answer
            .messages
            .iter()
            .filter_map(|message| {
                let requests = message
                    .contents
                    .iter()
                    .filter(|content| is_request(content));
                let mut update = AgentResponseUpdate::new(requests.cloned().collect());
                update.role = Some(message.role.clone());
                update.author_name.clone_from(&message.author_name);
                update.message_id.clone_from(&message.message_id);
                update.response_id.clone_from(&answer.response_id);
                update.model.clone_from(&answer.model);
                (!update.contents.is_empty()).then_some(update)
            })
            .collect();
        for update in updates {
            self.rounds.send(update).await;
        }
    }

    /// The answer of the whole run.
    fn finish(&mut self) -> AgentResponse {
        let last = std::mem::take(&mut self.round.answer);
        let is_own = (self.setup.is_only_last || self.is_streamed) && !self.setup.counts_all_rounds;
        if is_own {
            return last;
        }
        self.total.add(last);
        std::mem::replace(&mut self.total, Total::new(Keep::Last)).finish()
    }

    /// The providers that work one time for each turn work now.
    async fn end_turn(&self, answer: &AgentResponse) -> Result<()> {
        let Some(providers) = self.rounds.metadata().get::<Providers>() else {
            return Ok(());
        };
        if !providers.iter().any(ContextProvider::once_per_turn) {
            return Ok(());
        }
        let mut values = self.rounds.request.values.clone();
        // A provider can start an agent with these values, and that run has an end and saves of its own.
        values.typed_mut().remove::<RunEnd>();
        let gate = values.typed_mut().remove::<SaveGate>();
        let turn = FinishedTurn {
            agent: self.round.agent.clone(),
            session: self.round.session.clone().unwrap_or_default(),
            values,
            context: Vec::new(),
            input: self.round.original_input.clone(),
            answer: answer.clone(),
        };
        let work = providers.finish(turn, RunEnd::Turn, gate.as_ref());
        self.rounds.until_stopped(work).await?
    }

    fn is_time_over(&self) -> bool {
        self.meter.as_ref().is_some_and(Meter::is_time_over)
    }

    /// A round that works stops only in a stream.
    fn deadline(&self) -> Option<Instant> {
        self.meter.as_ref().filter(|_| self.is_streamed)?.deadline()
    }
}

/// Waits for this time, or for ever.
async fn until(deadline: Option<Instant>) {
    match deadline {
        Some(end) => sleep_until(end).await,
        None => std::future::pending().await,
    }
}

fn is_over(deadline: Option<Instant>) -> bool {
    deadline.is_some_and(|end| Instant::now() >= end)
}

/// Stops the round because the time is over. The answer is the error of the run.
fn stop_late(stop: &StopToken, meter: Option<&Meter>) -> Error {
    let without_meter = || Error::new(ErrorKind::TimedOut, "The time of the loop is over.");
    let error = meter.map_or_else(without_meter, Meter::time_is_over);
    stop.stop(&error);
    error
}

async fn close(reply: &mut AgentStream) {
    if let Err(error) = reply.close().await {
        tracing::warn!(error = %log_text(&error), "a round did not end well after the time of the loop was over");
    }
}

fn end_with(answer: &mut AgentResponse, reason: &str) {
    let properties = &mut answer.additional_properties;
    properties.insert(EXIT_REASON.to_owned(), reason.into());
}

fn is_request(content: &Content) -> bool {
    content.as_approval_request().is_some()
}

fn new_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

fn update_of(message: Message) -> AgentResponseUpdate {
    let mut update = AgentResponseUpdate::new(message.contents);
    update.role = Some(message.role);
    update.author_name = message.author_name;
    update.message_id = message.message_id;
    update
}
