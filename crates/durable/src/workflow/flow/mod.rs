//! The code of a workflow as an orchestration: which executor runs, and who gets its messages.
//!
//! It works in waves. All that is ready starts together and sees the same shared state. When the whole wave is done, the changes of
//! the state count in the order in which the steps began, and the messages go on. An inner workflow is no part of a wave: it can wait
//! for a person for days, and the other executors go on.

mod results;

use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::rc::Rc;
use std::sync::Arc;

use agent_framework_core::types::{Error, ErrorKind, JsonMap, Result};
use agent_framework_workflows::{
    DataValue, Delivery, EdgeRunner, ErrorDetails, Executor, MessageKind, SubWorkflow, Workflow,
    WorkflowEvent, WorkflowMessage, internal_source,
};
use serde_json::Value;

use super::agents::{Agents, Reply, Turn};
use super::ledger::with_address;
use super::progress::{Progress, WorkflowPhase};
use super::questions::{Admitted, Questions};
use super::replay::{Replay, Start, Step, StepFailure, StepResult};
use super::wire::{
    InnerResult, Input, StepInput, StepOutput, WorkflowPlace, first_message, inner_input,
};
use crate::names::{AddressVersion, activity_name, child_instance_id, orchestration_name};

/// What does not change between the runs of a workflow.
pub(super) struct Plan {
    pub(super) workflow: Workflow,
    pub(super) version: String,
    pub(super) address: AddressVersion,
    pub(super) shows_events: bool,
}

/// The messages for one executor, in their order.
struct Lane {
    executor: Executor,
    waiting: VecDeque<Delivery>,
}

/// Lanes in the order in which their executors got the first message.
#[derive(Default)]
struct Wave(Vec<Lane>);

impl Wave {
    fn add(&mut self, executor: Executor, delivery: Delivery) {
        let lane = self
            .0
            .iter_mut()
            .find(|lane| lane.executor.id() == executor.id());
        match lane {
            Some(lane) => lane.waiting.push_back(delivery),
            None => self.0.push(Lane {
                executor,
                waiting: VecDeque::from([delivery]),
            }),
        }
    }

    fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

/// A step that runs now.
struct Job {
    /// Its lane, and its place there.
    place: (usize, usize),
    executor: Executor,
    delivery: Delivery,
    step: Step,
    turn: Option<Turn>,
}

/// A step that is done and not saved.
struct Finished {
    place: (usize, usize),
    executor: Executor,
    delivery: Delivery,
    result: Outcome,
}

enum Outcome {
    Agent(DataValue),
    /// The agent asks, so it has no answer yet.
    Asked,
    Step(StepOutput),
}

/// An inner workflow that runs.
struct Child {
    executor: Executor,
    data: DataValue,
    number: String,
    instance: String,
    step: Step,
}

/// What the lane of an executor with a memory knows.
struct LaneState {
    state: JsonMap,
    done: usize,
}

struct Flow<'a> {
    plan: &'a Plan,
    replay: Replay,
    place: WorkflowPlace,
    edges: Vec<EdgeRunner>,
    agents: Agents,
    questions: Questions,
    children: Vec<Child>,
    next_child: u64,
    /// The shared state.
    state: JsonMap,
    /// The own state of the executors that have one.
    memories: HashMap<String, JsonMap>,
    outputs: Vec<DataValue>,
    /// What an outer workflow sees of the way.
    shown: Vec<DataValue>,
    progress: Rc<RefCell<Progress>>,
}

/// Runs a workflow from its start to its end, and gives its outputs as JSON text.
pub(super) async fn run(plan: Arc<Plan>, replay: Replay, start: Start) -> Result<String> {
    let progress = Rc::new(RefCell::new(Progress {
        shows_events: plan.shows_events,
        ..Progress::default()
    }));
    let status = Rc::clone(&progress);
    replay.show(move || status.borrow().to_json());
    let result = async {
        let (data, place) = match Input::read(&start)? {
            Input::Outer(input) => {
                let place = WorkflowPlace {
                    instance: start.instance.clone(),
                    workflow: plan.workflow.name().to_owned(),
                    path: String::new(),
                };
                (first_message(&plan.workflow, input)?, place)
            }
            Input::Inner(data, place) => (with_address(data), place),
        };
        let is_inner = !place.path.is_empty();
        let mut flow = Flow::new(&plan, replay.clone(), place, Rc::clone(&progress))?;
        flow.run(data).await?;
        let result = if is_inner {
            serde_json::to_string(&InnerResult::new(flow.outputs, flow.shown))
        } else {
            serde_json::to_string(&flow.outputs)
        };
        Ok(result?)
    };
    let result = result.await;
    let mut progress = progress.borrow_mut();
    // Nobody can answer a run that ended.
    progress.requests.clear();
    progress.inside.clear();
    progress.phase = match result {
        Ok(_) => WorkflowPhase::Completed,
        Err(_) => WorkflowPhase::Failed,
    };
    result
}

impl<'a> Flow<'a> {
    fn new(
        plan: &'a Plan,
        replay: Replay,
        place: WorkflowPlace,
        progress: Rc<RefCell<Progress>>,
    ) -> Result<Self> {
        let graph = plan.workflow.graph();
        let edges = graph.groups().iter();
        let edges = edges.map(|group| EdgeRunner::new(group.clone(), graph));
        let instance = replay.instance();
        Ok(Self {
            edges: edges.collect::<Result<_>>()?,
            agents: Agents::new(plan.workflow.name(), plan.address, instance),
            questions: Questions::default(),
            children: Vec::new(),
            next_child: 0,
            state: JsonMap::new(),
            memories: HashMap::new(),
            outputs: Vec::new(),
            shown: Vec::new(),
            plan,
            replay,
            place,
            progress,
        })
    }

    async fn run(&mut self, data: DataValue) -> Result<()> {
        let start = self.executor(self.plan.workflow.start_id())?;
        let message = WorkflowMessage::new(data, internal_source(start.id()));
        let mut wave = Wave::default();
        wave.add(start, Delivery::new(message));
        let most = self.plan.workflow.max_iterations();
        loop {
            if wave.is_empty() {
                match self.wait().await? {
                    Some(next) => wave = next,
                    None => return Ok(()),
                }
                continue;
            }
            // Only a wave that has work counts. To wait for a person costs nothing.
            let iteration = self.progress.borrow().iteration;
            if iteration >= most {
                let text = format!("Workflow did not converge after {most} iterations.");
                return Err(Error::new(ErrorKind::Workflow, text));
            }
            let (next, did_work) = self.work(wave).await?;
            wave = next;
            if did_work {
                self.progress.borrow_mut().iteration += 1;
            }
        }
    }

    fn executor(&self, id: &str) -> Result<Executor> {
        let executor = self.plan.workflow.graph().executor(id);
        executor.cloned().ok_or_else(|| {
            let text = format!("The workflow has no executor '{id}'.");
            Error::new(ErrorKind::Workflow, text)
        })
    }

    fn tell(&self, event: WorkflowEvent) -> Result<()> {
        self.progress.borrow_mut().add(event)
    }

    /// The status has only so much room, so this event has no message.
    fn invoked(&self, executor: &str) -> Result<()> {
        self.tell(WorkflowEvent::ExecutorInvoked {
            executor_id: executor.into(),
            data: DataValue::json(Value::Null),
        })
    }

    /// Brings the status to the present state.
    fn show(&self, is_busy: bool) {
        let mut progress = self.progress.borrow_mut();
        progress.requests = self.questions.shown();
        progress.phase = if self.questions.is_empty() || is_busy {
            WorkflowPhase::Running
        } else {
            WorkflowPhase::WaitingForHumanInput
        };
        progress.inside.clear();
        for child in &self.children {
            let of_executor = progress.inside.entry(child.executor.id().to_owned());
            let of_executor = of_executor.or_default();
            of_executor.insert(child.number.clone(), child.instance.clone());
        }
    }

    /// Runs a wave, and gives the next one. The second value is `false` when no executor did anything.
    async fn work(&mut self, wave: Wave) -> Result<(Wave, bool)> {
        let children_before = self.next_child;
        let mut lanes = wave.0;
        let mut states: Vec<LaneState> = Vec::new();
        for _ in &lanes {
            states.push(LaneState {
                state: self.state.clone(),
                done: 0,
            });
        }
        let mut jobs: Vec<Job> = Vec::new();
        for (number, (lane, state)) in lanes.iter_mut().zip(&mut states).enumerate() {
            self.start(number, lane, state, &mut jobs)?;
        }
        let mut finished: Vec<Finished> = Vec::new();
        while !jobs.is_empty() {
            self.show(true);
            let steps: Vec<Step> = jobs.iter().map(|job| job.step.clone()).collect();
            let index = self.replay.first(&steps).await;
            let job = jobs.remove(index);
            let number = job.place.0;
            let done = self.finish(job)?;
            if let (Some(lane), Some(state)) = (lanes.get_mut(number), states.get_mut(number)) {
                // The next message of the lane sees what this one changed.
                if let Outcome::Step(output) = &done.result {
                    output.apply(&mut state.state);
                }
                self.start(number, lane, state, &mut jobs)?;
            }
            finished.push(done);
        }
        // Not the order in which the steps ended: that would let the speed of a machine decide.
        finished.sort_by_key(|done| done.place);
        let rejected =
            |done: &Finished| matches!(&done.result, Outcome::Step(output) if !output.is_admitted);
        let did_work = self.next_child > children_before || !finished.iter().all(rejected);
        for done in &finished {
            if let Outcome::Step(output) = &done.result {
                output.apply(&mut self.state);
            }
        }
        let mut next = Wave::default();
        for done in finished {
            self.settle(done, &mut next)?;
        }
        // A child that ended until now is a part of this wave.
        while let Some(index) = {
            let mut children = self.children.iter();
            children.position(|child| self.replay.is_done(&child.step))
        } {
            let child = self.children.remove(index);
            self.settle_child(&child, &mut next)?;
        }
        Ok((next, did_work))
    }

    /// Starts what can run now in a lane.
    fn start(
        &mut self,
        number: usize,
        lane: &mut Lane,
        state: &mut LaneState,
        jobs: &mut Vec<Job>,
    ) -> Result<()> {
        let executor = &lane.executor;
        // An agent and an executor with a memory do one message after the other. All others do them together.
        let is_single = executor.agent_view().is_some() || executor.keeps_state();
        while let Some(delivery) = lane.waiting.pop_front() {
            let place = (number, state.done);
            state.done += 1;
            if let Some(inner) = executor.sub_workflow() {
                self.start_child(executor, inner, delivery)?;
                continue;
            }
            let (step, turn) = if let Some(view) = executor.agent_view() {
                let started = self.agents.start(&self.replay, executor, view, &delivery)?;
                let Some((turn, step)) = started else {
                    continue;
                };
                (step, Some(turn))
            } else {
                (self.start_step(executor, &delivery, &state.state)?, None)
            };
            // Whether an answer reaches its handler is known only after the step.
            if delivery.message.kind == MessageKind::Standard {
                self.invoked(executor.id())?;
            }
            jobs.push(Job {
                place,
                executor: executor.clone(),
                delivery,
                step,
                turn,
            });
            if is_single {
                break;
            }
        }
        Ok(())
    }

    fn start_step(
        &self,
        executor: &Executor,
        delivery: &Delivery,
        state: &JsonMap,
    ) -> Result<Step> {
        let input = StepInput {
            delivery: delivery.clone(),
            state: state.clone(),
            memory: self.memories.get(executor.id()).cloned(),
            place: self.place.clone(),
        };
        let name = activity_name(self.plan.workflow.name(), executor.id());
        let input = serde_json::to_value(input)?;
        Ok(self.replay.activity(&name, &self.plan.version, &input))
    }

    fn start_child(
        &mut self,
        executor: &Executor,
        inner: &SubWorkflow,
        delivery: Delivery,
    ) -> Result<()> {
        let number = self.next_child;
        self.next_child += 1;
        let instance = child_instance_id(&self.replay.instance(), executor.id(), number)?;
        let name = orchestration_name(inner.workflow().name(), self.plan.address)?;
        let place = self.place.inside(executor.id(), number);
        let input = inner_input(&delivery.message.data, &place)?;
        let step = self
            .replay
            .child(&name, &self.plan.version, &instance, &input);
        self.invoked(executor.id())?;
        self.children.push(Child {
            executor: executor.clone(),
            data: delivery.message.data,
            number: number.to_string(),
            instance,
            step,
        });
        Ok(())
    }

    /// Takes the result of a step. Its requests are open from now on, and all else counts at the end of the wave.
    fn finish(&mut self, job: Job) -> Result<Finished> {
        let result = self.replay.result(&job.step);
        let id = job.executor.id().to_owned();
        let result = match job.turn {
            Some(turn) => {
                let reply = self.agents.finish(&id, turn, result);
                match reply.map_err(|error| self.failed(&id, error))? {
                    Reply::Answer(answer) => Outcome::Agent(answer),
                    Reply::Questions(contents) => {
                        for request in self.questions.ask_all(&id, contents)? {
                            self.tell(WorkflowEvent::Request(request))?;
                        }
                        Outcome::Asked
                    }
                }
            }
            None => {
                let output = StepOutput::read(self.succeeded(&id, result)?.as_deref())?;
                if output.is_admitted {
                    if let Some(request) = &job.delivery.message.request {
                        self.questions.close(&request.request_id);
                    }
                    if let Some(memory) = &output.memory {
                        self.memories.insert(id, memory.clone());
                    }
                    for event in &output.events {
                        if let WorkflowEvent::Request(request) = event {
                            self.questions.ask(request.clone())?;
                        }
                    }
                }
                Outcome::Step(output)
            }
        };
        Ok(Finished {
            place: job.place,
            executor: job.executor,
            delivery: job.delivery,
            result,
        })
    }

    fn succeeded(&self, executor: &str, result: StepResult) -> Result<Option<String>> {
        result.map_err(|StepFailure { kind, message }| {
            let text = format!("Executor '{executor}' failed: {message}");
            tracing::debug!(executor, kind, "a step of a durable workflow failed");
            self.failed(executor, Error::new(ErrorKind::Workflow, text))
        })
    }

    fn failed(&self, executor: &str, error: Error) -> Error {
        let mut details = ErrorDetails::new(&error, false);
        details.executor_id = Some(executor.to_owned());
        let event = WorkflowEvent::ExecutorFailed {
            executor_id: executor.into(),
            details,
        };
        // The run ends with this error, and the event is only for its reader.
        self.tell(event).err().unwrap_or(error)
    }

    /// Waits for an answer from outside or for the end of an inner workflow. `None`: the run is at its end.
    async fn wait(&mut self) -> Result<Option<Wave>> {
        loop {
            self.show(false);
            let mut steps: Vec<Step> = self
                .children
                .iter()
                .map(|child| child.step.clone())
                .collect();
            let children = steps.len();
            steps.extend(self.questions.waits(&self.replay));
            if steps.is_empty() {
                return Ok(None);
            }
            let index = self.replay.first(&steps).await;
            let mut next = Wave::default();
            if index < children {
                let child = self.children.remove(index);
                self.settle_child(&child, &mut next)?;
            } else if let Some(step) = steps.get(index) {
                let answer = self.replay.result(step).unwrap_or_default();
                self.admit(index - children, answer.as_deref(), &mut next)?;
            }
            if !next.is_empty() {
                return Ok(Some(next));
            }
        }
    }

    fn admit(&mut self, place: usize, answer: Option<&str>, next: &mut Wave) -> Result<()> {
        match self.questions.admit(place, answer) {
            Admitted::Nothing => {}
            Admitted::Agent(agent, messages) => {
                self.agents.drop_quiet(&agent);
                let message = WorkflowMessage::new(DataValue::new(messages), agent.as_str());
                next.add(self.executor(&agent)?, Delivery::new(message));
            }
            Admitted::Executor(request, answer) => {
                let executor = self.executor(&request.source_executor_id)?;
                let data = DataValue::typed_json(request.response_type.clone(), answer);
                next.add(
                    executor,
                    Delivery::new(WorkflowMessage::answer(request, data)),
                );
            }
        }
        Ok(())
    }
}
