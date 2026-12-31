//! An interpreter whose programs are Rust functions. They do what the Python code in a comment or in the call would do.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use agent_framework_core::BoxFuture;
use agent_framework_core::types::JsonMap;
use agent_framework_monty::{
    Answer, CallAnswer, HostFailure, MontyError, MontyRuntime, MontySession, Program, Started, Step,
};
use serde_json::Value;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

/// An exception that the program did not catch.
pub type GuestError = HostFailure;
type Run = dyn Fn(Guest) -> BoxFuture<'static, Result<Value, GuestError>> + Send + Sync;

/// What a program can do.
pub struct Guest {
    pub program: Program,
    steps: mpsc::Sender<Result<Step, MontyError>>,
    answers: mpsc::Receiver<Answer>,
    calls: u32,
}

impl Guest {
    #[expect(clippy::needless_pass_by_value, reason = "the calls are shorter")]
    pub fn print(&self, text: impl ToString) {
        self.program.output.write(&(text.to_string() + "\n"));
    }

    async fn ask(&mut self, step: Step) -> Answer {
        self.steps.send(Ok(step)).await.unwrap();
        // The host is gone when the run was dropped. Then this program ends here.
        match self.answers.recv().await {
            Some(answer) => answer,
            None => std::future::pending().await,
        }
    }

    /// `await name(...)`
    pub async fn call(&mut self, name: &str, arguments: Value) -> CallAnswer {
        self.gather(vec![(name, vec![], arguments)]).await.remove(0)
    }

    /// `await call_tool("name", ...)`
    pub async fn call_tool(&mut self, name: &str, arguments: Value) -> CallAnswer {
        self.gather(vec![("call_tool", vec![name.into()], arguments)])
            .await
            .remove(0)
    }

    /// `await asyncio.gather(...)`: all calls start before the first result.
    pub async fn gather(&mut self, calls: Vec<(&str, Vec<Value>, Value)>) -> Vec<CallAnswer> {
        let mut answers = Vec::new();
        let mut later = Vec::new();
        for (name, args, kwargs) in calls {
            self.calls += 1;
            let id = self.calls;
            let kwargs: JsonMap = kwargs.as_object().cloned().unwrap_or_default();
            let name = name.to_owned();
            let step = Step::Call {
                id,
                name,
                args,
                kwargs,
            };
            match self.ask(step).await {
                Answer::Later => {
                    later.push(id);
                    answers.push((id, None));
                }
                Answer::Raise(failure) => answers.push((id, Some(Err(failure)))),
                other => panic!("{other:?}"),
            }
        }
        if !later.is_empty() {
            let Answer::Results(results) = self.ask(Step::Wait(later)).await else {
                panic!("the calls need results");
            };
            for (id, result) in results {
                let place = answers.iter_mut().find(|(known, _)| *known == id);
                place.unwrap().1 = Some(result);
            }
        }
        answers
            .into_iter()
            .map(|(_, answer)| answer.unwrap())
            .collect()
    }

    /// The real path of a file, when the host lets the interpreter use its mounts.
    pub async fn file(&mut self, path: &str) -> Result<PathBuf, GuestError> {
        let name = "open".to_owned();
        match self.ask(Step::System { name }).await {
            Answer::FromMounts => {}
            Answer::Raise(failure) => return Err(failure),
            other => panic!("{other:?}"),
        }
        let mounts = self.program.mounts.iter();
        let mut found = mounts.filter_map(|mount| {
            let rest = Path::new(path).strip_prefix(mount.mount_path()).ok()?;
            Some(mount.host_path().join(rest))
        });
        Ok(found.next().unwrap())
    }
}

struct Interpreter(Arc<Run>);

/// An interpreter that runs this program for each code.
pub fn guest<F, B>(run: F) -> Arc<dyn MontyRuntime>
where
    F: Fn(Guest) -> B + Send + Sync + 'static,
    B: Future<Output = Result<Value, GuestError>> + Send + 'static,
{
    Arc::new(Interpreter(Arc::new(move |guest| Box::pin(run(guest)))))
}

impl MontyRuntime for Interpreter {
    fn start(&self, program: Program) -> BoxFuture<'_, Result<Started, MontyError>> {
        let (steps, asked) = mpsc::channel(1);
        let (answers, given) = mpsc::channel(1);
        let last = steps.clone();
        let work = (self.0)(Guest {
            program,
            steps,
            answers: given,
            calls: 0,
        });
        let task = tokio::spawn(async move {
            let done = match work.await {
                Ok(value) => Ok(Step::Done(value)),
                Err(HostFailure { kind, message, .. }) => {
                    Err(MontyError::Raised(format!("{kind}: {message}")))
                }
            };
            let _ = last.send(done).await;
        });
        let mut session = Session {
            asked,
            answers,
            task,
        };
        Box::pin(async move {
            let step = session.next().await?;
            let session: Box<dyn MontySession> = Box::new(session);
            Ok((session, step))
        })
    }
}

struct Session {
    asked: mpsc::Receiver<Result<Step, MontyError>>,
    answers: mpsc::Sender<Answer>,
    task: JoinHandle<()>,
}

impl Session {
    async fn next(&mut self) -> Result<Step, MontyError> {
        let gone = || Err(MontyError::Runtime("the program is gone".to_owned()));
        self.asked.recv().await.unwrap_or_else(gone)
    }
}

impl MontySession for Session {
    fn resume(&mut self, answer: Answer) -> BoxFuture<'_, Result<Step, MontyError>> {
        Box::pin(async move {
            self.answers.send(answer).await.unwrap();
            self.next().await
        })
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.task.abort();
    }
}
