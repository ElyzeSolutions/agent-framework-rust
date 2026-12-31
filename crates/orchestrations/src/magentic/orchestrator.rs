//! The executor in the middle of a Magentic team.

use std::sync::Arc;

use agent_framework_core::types::{Error, ErrorKind, Message, Result};
use agent_framework_workflows::{
    AgentExecutorRequest, AgentExecutorResponse, BoxError, Executor, HandlerResult, Memory,
    WorkflowData as _,
};
use serde::{Deserialize, Serialize};
use tracing::{info, warn};

use super::MAGENTIC_MANAGER_NAME;
use super::ledger::MagenticProgressLedger;
use super::manager::MagenticManager;
use super::types::{
    MAGENTIC_ORCHESTRATOR_EVENT, MagenticContext, MagenticOrchestratorEvent,
    MagenticPlanReviewRequest, MagenticPlanReviewResponse, MagenticResetSignal,
};
use crate::conversation::{from_person, shared_answer, yield_message};
use crate::input::on_input;
use crate::invalid;
use crate::leader::Leader;
use crate::team::{
    GROUP_CHAT_EVENT, GroupChatEvent, GroupChatParticipantMessage, GroupChatRequestMessage,
    GroupChatResponseMessage, Team, TeamContext,
};

/// So many failed looks at the progress in a row end the run. Else a broken service would begin again for ever.
const MAX_FAILURES: usize = 3;

/// The messages from the orchestrator to its participants.
type Sent = (
    AgentExecutorRequest,
    GroupChatRequestMessage,
    GroupChatParticipantMessage,
    MagenticResetSignal,
);
type TaskContext = TeamContext<Sent>;

/// The rules of one team.
pub(super) struct Orchestrator {
    pub(super) team: Team,
    /// The participants with a handler for the reset.
    pub(super) resettable: Vec<String>,
    pub(super) manager: Leader<dyn MagenticManager>,
    pub(super) limits: Limits,
    pub(super) plan_review: bool,
    pub(super) memory: Memory<Option<Task>>,
}

/// When the work must end or begin again.
#[derive(Debug, Clone, Copy)]
pub(super) struct Limits {
    pub(super) rounds: Option<usize>,
    pub(super) stalls: usize,
    pub(super) resets: Option<usize>,
}

/// What a checkpoint keeps.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct Task {
    context: MagenticContext,
    plan: Message,
    progress: Option<MagenticProgressLedger>,
    phase: Phase,
    /// The failed looks at the progress in a row.
    failures: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Phase {
    /// A person looks at the plan.
    Review,
    /// The orchestrator decides.
    Deciding,
    /// This participant has the turn.
    Speaking(String),
    Done,
}

impl Orchestrator {
    pub(super) fn executor(self, id: &str) -> Result<Executor> {
        let build = Executor::builder(id)
            .kind("MagenticOrchestrator")
            .holds_agents(self.manager.get().agents())
            .keep("magentic", &self.memory);
        let one = Arc::new(self);
        let (saved, restored) = (Arc::clone(&one), Arc::clone(&one));
        let build = build
            .on_save(move || {
                let state = saved.manager.get().save().map_err(BoxError::from);
                let state =
                    state.map(|state| [("manager".to_owned(), state)].into_iter().collect());
                std::future::ready(state)
            })
            .on_restore(move |mut values| {
                let state = values.remove("manager").unwrap_or_default();
                std::future::ready(
                    restored
                        .manager
                        .get()
                        .restore(state)
                        .map_err(BoxError::from),
                )
            });
        let forgetful = Arc::clone(&one);
        let build = build.on_forget(move || {
            forgetful.memory.set(None);
            forgetful.manager.renew();
        });
        let started = Arc::clone(&one);
        let build = on_input(build, move |messages, ctx: TaskContext| {
            let one = Arc::clone(&started);
            async move { one.start(messages, &ctx).await }
        });
        let (agent, own) = (Arc::clone(&one), Arc::clone(&one));
        build
            .on(move |answer: AgentExecutorResponse, ctx| {
                let one = Arc::clone(&agent);
                async move { one.take_answer(answer.agent_response.messages, &ctx).await }
            })
            .on(move |answer: GroupChatResponseMessage, ctx| {
                let one = Arc::clone(&own);
                async move { one.take_answer(vec![answer.message], &ctx).await }
            })
            .on_answer(
                move |question: MagenticPlanReviewRequest,
                      answer: MagenticPlanReviewResponse,
                      ctx| {
                    let one = Arc::clone(&one);
                    let review = from_person(answer.review);
                    async move { one.take_review(&question, review, &ctx).await }
                },
            )
            .build()
    }

    /// Changes the task. There is one, as soon as the manager made a plan.
    fn with<R>(&self, change: impl FnOnce(&mut Task) -> R) -> Result<R> {
        self.memory.with(|task| match task {
            Some(task) => Ok(change(task)),
            None => Err(Error::new(
                ErrorKind::Workflow,
                "Context or task ledger not initialized",
            )),
        })
    }

    /// What the manager gets.
    fn context(&self) -> Result<MagenticContext> {
        self.with(|task| MagenticContext {
            participants: Arc::clone(&self.team.members),
            ..task.context.clone()
        })
    }

    /// A person gave a task.
    async fn start(&self, messages: Vec<Message>, ctx: &TaskContext) -> HandlerResult {
        match self
            .memory
            .with(|task| task.as_ref().map(|task| task.phase.clone()))
        {
            None => {}
            Some(Phase::Done) => {
                let text = "This Magentic workflow has already been completed. No further messages can be processed. \
                    Use the builder to create a new workflow instance to handle additional tasks.";
                return Err(Error::new(ErrorKind::Workflow, text).into());
            }
            Some(phase) => {
                // A second task would mix with the first one, and with the question that is still open.
                let waits_for = match phase {
                    Phase::Review => "the review of its plan",
                    _ => "a participant",
                };
                ctx.warn(format!(
                    "The Magentic orchestrator waits for {waits_for}. The new message was ignored."
                ));
                return Ok(());
            }
        }
        let mut messages = messages.into_iter();
        let Some(message) = messages.next() else {
            let text = "Magentic orchestrator requires at least one message to start the workflow.";
            return Err(invalid(text).into());
        };
        if messages.next().is_some() {
            let text = "Magentic only support a single task message to start the workflow.";
            return Err(invalid(text).into());
        }
        let text = message.text();
        if text.trim().is_empty() {
            return Err(invalid("Magentic task message must contain non-empty text.").into());
        }
        let mut context = MagenticContext::new(text, Arc::clone(&self.team.members));
        context.add([message]);
        let manager = self.manager.get();
        let plan = manager.plan(context.clone(), &ctx.cast()).await?;
        let event = MagenticOrchestratorEvent::PlanCreated(plan.clone());
        ctx.emit(MAGENTIC_ORCHESTRATOR_EVENT, event);
        self.memory.set(Some(Task {
            context,
            plan,
            progress: None,
            phase: Phase::Deciding,
            failures: 0,
        }));
        if self.plan_review {
            return Ok(self.ask_person(false, ctx)?);
        }
        self.accept_plan()?;
        self.go_on(ctx).await
    }

    /// A participant answered.
    async fn take_answer(&self, messages: Vec<Message>, ctx: &TaskContext) -> HandlerResult {
        let speaker = ctx.source_id()?;
        let messages = shared_answer(messages, speaker);
        let (round, had_turn) = self.with(|task| {
            let had_turn = matches!(&task.phase, Phase::Speaking(name) if name == speaker);
            if had_turn {
                task.phase = Phase::Deciding;
            }
            if task.phase != Phase::Done {
                task.context.add(messages.iter().cloned());
            }
            (task.context.round_count, had_turn)
        })?;
        let event = GroupChatEvent::ResponseReceived {
            round_index: round,
            participant_name: speaker.to_owned(),
        };
        ctx.emit(GROUP_CHAT_EVENT, event);
        for member in self.team.members.iter() {
            if member.name != speaker && !messages.is_empty() {
                let messages = messages.clone();
                self.team.tell(&member.name, messages, ctx);
            }
        }
        if had_turn {
            self.go_on(ctx).await
        } else {
            // Else a second answer would give the turn to two participants.
            // Safe in a log: `speaker` is the name of a participant.
            info!(speaker, "a participant spoke without the turn");
            Ok(())
        }
    }

    /// A person looked at the plan.
    async fn take_review(
        &self,
        question: &MagenticPlanReviewRequest,
        review: Vec<Message>,
        ctx: &TaskContext,
    ) -> HandlerResult {
        let is_open = self.with(|task| {
            let is_open = task.phase == Phase::Review;
            if is_open {
                task.phase = Phase::Deciding;
                task.context.add(review.iter().cloned());
            }
            is_open
        })?;
        if !is_open {
            let text = "This Magentic orchestration is not waiting for a plan review response.";
            return Err(Error::new(ErrorKind::Workflow, text).into());
        }
        if review.is_empty() {
            self.accept_plan()?;
            return self.go_on(ctx).await;
        }
        self.make_better_plan(ctx).await?;
        Ok(self.ask_person(question.is_stalled, ctx)?)
    }

    fn ask_person(&self, is_stalled: bool, ctx: &TaskContext) -> Result<()> {
        let question = self.with(|task| {
            task.phase = Phase::Review;
            MagenticPlanReviewRequest {
                plan: task.plan.clone(),
                current_progress: task.progress.clone(),
                is_stalled,
            }
        })?;
        ctx.ask::<_, MagenticPlanReviewResponse>(question);
        Ok(())
    }

    /// From now on, the plan is a part of the history.
    fn accept_plan(&self) -> Result<()> {
        self.with(|task| task.context.add([task.plan.clone()]))
    }

    async fn make_better_plan(&self, ctx: &TaskContext) -> HandlerResult {
        let manager = self.manager.get();
        let plan = manager.replan(self.context()?, &ctx.cast()).await?;
        let event = MagenticOrchestratorEvent::Replanned(plan.clone());
        ctx.emit(MAGENTIC_ORCHESTRATOR_EVENT, event);
        Ok(self.with(|task| task.plan = plan)?)
    }

    /// Looks at the progress until a participant has the turn, a person has a question, or the work is done.
    async fn go_on(&self, ctx: &TaskContext) -> HandlerResult {
        loop {
            if let Some(limit) = self.reached_limit()? {
                warn!(limit, "the Magentic team has reached a limit");
                let text = format!("Workflow terminated due to reaching maximum {limit} count.");
                return self.end(
                    Message::assistant(text).with_author(MAGENTIC_MANAGER_NAME),
                    ctx,
                );
            }
            self.with(|task| task.context.round_count += 1)?;
            let context = self.context()?;
            let manager = self.manager.get();
            let progress = manager.create_progress_ledger(context, &ctx.cast()).await;
            let must_begin_again = match progress {
                Ok(progress) => {
                    let event = MagenticOrchestratorEvent::ProgressLedgerUpdated(progress.clone());
                    ctx.emit(MAGENTIC_ORCHESTRATOR_EVENT, event);
                    if progress.is_request_satisfied.answer {
                        return self.finish(ctx).await;
                    }
                    if !self.is_stalled(&progress)? {
                        return self.give_turn(progress, ctx).await;
                    }
                    true
                }
                Err(error) => self.can_try_again(error, ctx)?,
            };
            if must_begin_again && !self.begin_again(ctx).await? {
                return Ok(());
            }
        }
    }

    fn reached_limit(&self) -> Result<Option<&'static str>> {
        let context = self.with(|task| (task.context.round_count, task.context.reset_count))?;
        let (rounds, resets) = context;
        let is_reached = |limit: Option<usize>, count| limit.is_some_and(|limit| count >= limit);
        Ok(if is_reached(self.limits.rounds, rounds) {
            Some("round")
        } else if is_reached(self.limits.resets, resets) {
            Some("reset")
        } else {
            None
        })
    }

    /// Counts a round with or without progress.
    fn is_stalled(&self, progress: &MagenticProgressLedger) -> Result<bool> {
        self.with(|task| {
            task.failures = 0;
            task.progress = Some(progress.clone());
            let stalls = &mut task.context.stall_count;
            *stalls = if progress.is_in_loop.answer || !progress.is_progress_being_made.answer {
                *stalls + 1
            } else {
                stalls.saturating_sub(1)
            };
            *stalls > self.limits.stalls
        })
    }

    /// The manager could not look at the progress.
    fn can_try_again(&self, error: BoxError, ctx: &TaskContext) -> Result<bool, BoxError> {
        let kind = error.downcast_ref::<Error>().map(Error::kind);
        let failures = self.with(|task| {
            task.failures += 1;
            task.failures
        })?;
        if failures >= MAX_FAILURES || kind == Some(ErrorKind::Cancelled) {
            return Err(error);
        }
        warn!(
            ?kind,
            failures, "the manager could not look at the progress"
        );
        ctx.warn("Magentic Orchestrator: Progress ledger creation failed, triggering reset.");
        Ok(true)
    }

    /// Clears everything and makes a new plan. It is false when a person must look at the plan first.
    async fn begin_again(&self, ctx: &TaskContext) -> Result<bool, BoxError> {
        self.with(|task| task.context.reset())?;
        for name in &self.resettable {
            ctx.send_to(name.as_str(), MagenticResetSignal {});
        }
        self.make_better_plan(ctx).await?;
        if self.plan_review {
            self.ask_person(true, ctx)?;
            return Ok(false);
        }
        self.accept_plan()?;
        Ok(true)
    }

    async fn give_turn(
        &self,
        progress: MagenticProgressLedger,
        ctx: &TaskContext,
    ) -> HandlerResult {
        let mut name = progress.next_speaker.answer;
        if name.is_empty() {
            ctx.warn("Next speaker answer empty; selecting first participant as fallback");
            let first = self.team.members.first();
            name = first.map_or_default(|one| one.name.clone());
        }
        if !self.team.has(&name) {
            ctx.warn(format!("Invalid next speaker: {name}"));
            return self.finish(ctx).await;
        }
        let instruction = progress.instruction_or_question.answer;
        let round = self.with(|task| {
            let instruction = Message::assistant(instruction.as_str());
            let instruction = instruction.with_author(MAGENTIC_MANAGER_NAME);
            task.context.add([instruction]);
            task.phase = Phase::Speaking(name.clone());
            task.context.round_count.saturating_sub(1)
        })?;
        self.team.ask(&name, Some(instruction), round, ctx);
        Ok(())
    }

    async fn finish(&self, ctx: &TaskContext) -> HandlerResult {
        let context = self.context()?;
        let manager = self.manager.get();
        let answer = manager.prepare_final_answer(context, &ctx.cast()).await?;
        self.end(answer, ctx)
    }

    fn end(&self, message: Message, ctx: &TaskContext) -> HandlerResult {
        self.with(|task| task.phase = Phase::Done)?;
        yield_message(ctx, message);
        Ok(())
    }
}

/// True when the executor has a handler for the reset.
pub(super) fn is_resettable(executor: &Executor) -> bool {
    let types = executor.input_types();
    types.contains(&MagenticResetSignal::data_type())
}
