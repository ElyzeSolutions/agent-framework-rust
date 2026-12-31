//! An interpreter that asks prepared questions.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use agent_framework_core::BoxFuture;
use agent_framework_monty::{
    Answer, MontyError, MontyRuntime, MontySession, Program, ResourceLimits, Started, Step,
};
use serde_json::Value;

/// One line of a script.
pub enum Play {
    Print(&'static str),
    Step(Step),
    Fail(MontyError),
}

/// The programs that it got, and the answers to its questions.
#[derive(Clone, Default)]
pub struct Script {
    left: Arc<Mutex<VecDeque<Play>>>,
    programs: Arc<Mutex<Vec<Program>>>,
    answers: Arc<Mutex<Vec<Answer>>>,
}

impl Script {
    pub fn new(plays: impl IntoIterator<Item = Play>) -> Self {
        let script = Self::default();
        script.play(plays);
        script
    }

    pub fn steps(steps: impl IntoIterator<Item = Step>) -> Self {
        Self::new(steps.into_iter().map(Play::Step))
    }

    pub fn play(&self, plays: impl IntoIterator<Item = Play>) {
        self.left.lock().unwrap().extend(plays);
    }

    pub fn answers(&self) -> Vec<Answer> {
        self.answers.lock().unwrap().clone()
    }

    pub fn last_program(&self) -> Program {
        self.programs.lock().unwrap().last().cloned().unwrap()
    }

    pub fn last_limits(&self) -> ResourceLimits {
        self.last_program().limits
    }

    /// The next question. Without one, the program is done.
    fn next(&self) -> Result<Step, MontyError> {
        loop {
            match self.left.lock().unwrap().pop_front() {
                Some(Play::Print(text)) => self.last_program().output.write(text),
                Some(Play::Step(step)) => return Ok(step),
                Some(Play::Fail(error)) => return Err(error),
                None => return Ok(Step::Done(Value::Null)),
            }
        }
    }
}

impl MontyRuntime for Script {
    fn start(&self, program: Program) -> BoxFuture<'_, Result<Started, MontyError>> {
        Box::pin(async move {
            self.programs.lock().unwrap().push(program);
            let step = self.next()?;
            let session: Box<dyn MontySession> = Box::new(self.clone());
            Ok((session, step))
        })
    }
}

impl MontySession for Script {
    fn resume(&mut self, answer: Answer) -> BoxFuture<'_, Result<Step, MontyError>> {
        Box::pin(async move {
            self.answers.lock().unwrap().push(answer);
            self.next()
        })
    }
}
