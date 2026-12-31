//! The work of a plan with this framework, in this process.

use std::io::{Read as _, Write as _};
use std::net::TcpStream;
use std::time::{Duration, Instant};

use agent_framework_agent::ChatAgent;
use agent_framework_core::types::{AgentResponse, Content, Message, Role};
use agent_framework_core::{AgentExt as _, Session};
use futures_util::future::try_join_all;
use nix::sys::resource::{UsageWho, getrusage};
use nix::sys::time::TimeValLike as _;
use tokio::runtime::Builder;
use versus::Agent;

use super::{Plan, Used, Work};
use crate::tools::ToolLog;
use crate::{Failure, agent};

const QUESTION: &str = "What is the weather in Bern?";

/// Does the work of a plan with the model server at `url`.
///
/// # Errors
///
/// A run fails, or the plan is wrong.
pub fn work(plan: &Plan, url: &str) -> Result<Used, String> {
    let mut runtime = if plan.threads == 1 {
        Builder::new_current_thread()
    } else {
        let mut runtime = Builder::new_multi_thread();
        runtime.worker_threads(plan.threads);
        runtime
    };
    let runtime = runtime.enable_all().build().map_err(text)?;
    runtime.block_on(measured(plan, url))
}

async fn measured(plan: &Plan, url: &str) -> Result<Used, Failure> {
    let worker = Worker::new(plan, url)?;
    let until = Instant::now() + Duration::from_secs(600);
    worker.many(plan, until, plan.warm_up).await?;
    start_count(url).map_err(text)?;
    let (start, cpu) = (Instant::now(), cpu_time());
    let until = start + Duration::from_secs_f64(plan.seconds);
    let (runs, first) = worker.many(plan, until, plan.most_runs).await?;
    let (seconds, cpu) = (start.elapsed(), cpu_time().saturating_sub(cpu));
    let count = u32::try_from(runs.max(1)).map_err(text)?;
    Ok(Used {
        runs,
        seconds: seconds.as_secs_f64(),
        cpu_seconds: cpu.as_secs_f64(),
        first_text_seconds: plan.stream.then(|| (first / count).as_secs_f64()),
        peak_mb: peak_mb(),
    })
}

/// The agents of a plan. The second one takes over after a restart.
#[derive(Clone)]
struct Worker {
    agent: ChatAgent,
    after_restart: ChatAgent,
    /// The conversation that all runs share.
    session: Option<Session>,
    stream: bool,
    approve: bool,
}

impl Worker {
    fn new(plan: &Plan, url: &str) -> Result<Self, Failure> {
        let spec: Agent = serde_json::from_value(plan.agent.clone()).map_err(text)?;
        let build = || agent::build(&spec, url, &ToolLog::default());
        let session = match &plan.work {
            Work::Same(session) => Some(serde_json::from_value(session.clone()).map_err(text)?),
            Work::New | Work::Approve => None,
        };
        Ok(Self {
            agent: build()?,
            after_restart: build()?,
            session,
            stream: plan.stream,
            approve: matches!(plan.work, Work::Approve),
        })
    }

    /// Runs until the time or the number of runs is over. Returns the number of runs and the sum of the times to the first text.
    async fn many(
        &self,
        plan: &Plan,
        until: Instant,
        most: usize,
    ) -> Result<(usize, Duration), Failure> {
        let each = most.div_ceil(plan.at_once);
        let conversations = (0..plan.at_once).map(|_| {
            let worker = self.clone();
            // A task of its own can move to another thread.
            let runs = tokio::spawn(async move { worker.one_after_the_other(until, each).await });
            async move { runs.await.map_err(text)? }
        });
        let ends = try_join_all(conversations).await?;
        Ok(ends
            .into_iter()
            .fold((0, Duration::ZERO), |(runs, first), end| {
                (runs + end.0, first + end.1)
            }))
    }

    async fn one_after_the_other(
        &self,
        until: Instant,
        most: usize,
    ) -> Result<(usize, Duration), Failure> {
        let (mut runs, mut first) = (0, Duration::ZERO);
        while runs < most && Instant::now() < until {
            first += self.once().await?;
            runs += 1;
        }
        Ok((runs, first))
    }

    async fn once(&self) -> Result<Duration, Failure> {
        let start = Instant::now();
        let session = self.session.clone().unwrap_or_default();
        let question = vec![Message::user(QUESTION)];
        let (mut answer, mut first) = self.ask(&self.agent, question, &session, start).await?;
        if self.approve {
            let contents = answer.messages.iter().flat_map(|message| &message.contents);
            let requests = contents.filter(|content| content.as_approval_request().is_some());
            let requests: Vec<&Content> = requests.collect();
            let stored = serde_json::to_string(&(&session, requests)).map_err(text)?;
            let (session, requests): (Session, Vec<Content>) =
                serde_json::from_str(&stored).map_err(text)?;
            let decisions = requests
                .iter()
                .map(|request| request.to_approval_response(true));
            let decisions = decisions.collect::<Result<Vec<_>, _>>().map_err(text)?;
            let decision = vec![Message::new(Role::USER, decisions)];
            (answer, first) = self
                .ask(&self.after_restart, decision, &session, start)
                .await?;
        }
        if answer.text().is_empty() {
            return Err("a run has no text".to_owned());
        }
        Ok(first)
    }

    async fn ask(
        &self,
        agent: &ChatAgent,
        input: Vec<Message>,
        session: &Session,
        start: Instant,
    ) -> Result<(AgentResponse, Duration), Failure> {
        let run = agent.run(input).session(session);
        if !self.stream {
            return Ok((run.await.map_err(text)?, Duration::ZERO));
        }
        let mut first = None;
        let mut stream = run.stream();
        while let Some(update) = stream.next().await {
            let update = update.map_err(text)?;
            if first.is_none() && !update.text().is_empty() {
                first = Some(start.elapsed());
            }
        }
        let answer = stream.finish().await.map_err(text)?;
        Ok((answer, first.unwrap_or_default()))
    }
}

/// Tells the server that the runs to warm up are over.
fn start_count(url: &str) -> std::io::Result<()> {
    let mut connection = TcpStream::connect(url.trim_start_matches("http://"))?;
    connection.write_all(b"POST /versus/start HTTP/1.1\r\ncontent-length: 0\r\n\r\n")?;
    connection.shutdown(std::net::Shutdown::Write)?;
    connection.read_to_end(&mut Vec::new()).map(drop)
}

/// The processor time of all threads of this process.
fn cpu_time() -> Duration {
    let used = getrusage(UsageWho::RUSAGE_SELF).ok();
    let used = used.map(|used| used.user_time() + used.system_time());
    let microseconds = used.map_or(0, |used| used.num_microseconds());
    Duration::from_micros(microseconds.try_into().unwrap_or_default())
}

/// The most memory at one time. A new process on Linux can start with the value of the one that started it, so `getrusage` is no help.
#[cfg(target_os = "linux")]
fn peak_mb() -> Option<f64> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    let line = status
        .lines()
        .find_map(|line| line.strip_prefix("VmHWM:"))?;
    let kilobytes: f64 = line.trim().trim_end_matches("kB").trim().parse().ok()?;
    Some(kilobytes / 1024.0)
}

/// The most memory at one time. Only macOS counts it in bytes.
#[cfg(target_os = "macos")]
fn peak_mb() -> Option<f64> {
    let used = getrusage(UsageWho::RUSAGE_SELF).ok()?;
    let kilobytes = u32::try_from(used.max_rss() / 1024).ok()?;
    Some(f64::from(kilobytes) / 1024.0)
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn peak_mb() -> Option<f64> {
    None
}

fn text(error: impl std::fmt::Display) -> Failure {
    error.to_string()
}
