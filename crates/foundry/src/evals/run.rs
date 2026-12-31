//! Starts a run at the service and waits for its end.

use std::time::Duration;

use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_core::{StopReason, StopToken};
use agent_framework_evaluation::{EvalItemResult, EvalResults, RunStatus};
use agent_framework_openai::response::ServiceError;
use agent_framework_transport::{TransportError, TransportErrorKind};
use http::Method;
use serde_json::{Value, json};
use tokio::time::{Instant, sleep, timeout};

use super::{Inner, PROVIDER, read};
use crate::chat::FOLDER;
use crate::project::encoded;

/// How often one question is asked again when the service has a short problem.
const TRIES: u32 = 3;

/// What a run measures and the data for it.
pub(super) struct Plan {
    pub(super) name: String,
    /// The form of the data.
    pub(super) config: Value,
    pub(super) criteria: Vec<Value>,
    pub(super) source: Value,
}

impl Inner {
    /// Runs the plan to its end, or until the program stops it.
    pub(super) async fn run(&self, plan: Plan, stop: &StopToken) -> Result<EvalResults> {
        // The stop comes first, so nothing starts after it.
        tokio::select! {
            biased;
            reason = stop.stopped() => Err(stopped(reason)),
            results = self.run_to_end(plan) => results,
        }
    }

    async fn run_to_end(&self, plan: Plan) -> Result<EvalResults> {
        let definition = json!({
            "name": plan.name,
            "data_source_config": plan.config,
            "testing_criteria": plan.criteria,
        });
        let eval_id = self.create("evals", &definition).await?;
        let runs = format!("evals/{}/runs", encoded(&eval_id));
        let start = json!({"name": format!("{} Run", plan.name), "data_source": plan.source});
        let run_id = self.create(&runs, &start).await?;
        let path = format!("{runs}/{}", encoded(&run_id));
        let mut results = EvalResults::new(PROVIDER);
        results.eval_id = eval_id;
        results.run_id = run_id;
        self.follow(&path, &mut results).await?;
        Ok(results)
    }

    /// Asks for the run until it ends.
    async fn follow(&self, path: &str, results: &mut EvalResults) -> Result<()> {
        let start = Instant::now();
        loop {
            let left = self.limit.saturating_sub(start.elapsed());
            // A service that does not answer must not hold the program longer than the limit. The last question gets a little time.
            let Ok(run) = timeout(left.max(self.interval), self.get(path)).await else {
                results.status = RunStatus::TIMEOUT;
                return Ok(());
            };
            let run = run?;
            let status = run.get("status").and_then(Value::as_str);
            let end = match status.unwrap_or_default() {
                "completed" => Some(RunStatus::COMPLETED),
                "failed" => Some(RunStatus::FAILED),
                "canceled" | "cancelled" => Some(RunStatus::CANCELED),
                _ => None,
            };
            if let Some(end) = end {
                results.status = end;
                results.counts = read::counts(&run);
                results.report_url = read::owned(&run, "report_url");
                results.per_evaluator = read::per_evaluator(&run);
                results.error = read::error(&run);
                break;
            }
            let left = self.limit.saturating_sub(start.elapsed());
            if left.is_zero() {
                results.status = RunStatus::TIMEOUT;
                return Ok(());
            }
            tracing::debug!(
                run = results.run_id,
                status,
                "the evaluation is not complete"
            );
            sleep(self.interval.min(left)).await;
        }
        if results.status == RunStatus::COMPLETED {
            let (items, problem) = self.items(path).await?;
            if let Some(problem) = problem {
                tracing::warn!(
                    run = results.run_id,
                    problem,
                    "could not read the results of all items"
                );
                results.error = Some(format!(
                    "Could not read the results of all items: {problem}"
                ));
            }
            results.items = items;
        }
        Ok(())
    }

    /// The results of all items. The text says why some are missing.
    async fn items(&self, run: &str) -> Result<(Vec<EvalItemResult>, Option<&'static str>)> {
        let mut items = Vec::new();
        let mut after: Option<String> = None;
        loop {
            let path = match &after {
                None => format!("{run}/output_items"),
                Some(id) => format!("{run}/output_items?after={}", encoded(id)),
            };
            let page = self.get(&path).await?;
            let Some(Value::Array(found)) = page.get("data") else {
                return Ok((items, Some("the service gave no list")));
            };
            items.extend(found.iter().map(read::item));
            if page.get("has_more").and_then(Value::as_bool) != Some(true) {
                return Ok((items, None));
            }
            let last = || read::owned(found.last()?, "id");
            let next = read::owned(&page, "last_id").or_else(last);
            // Else the same page would come again without an end.
            if next.is_none() || next == after {
                return Ok((
                    items,
                    Some("the service does not say where the next ones are"),
                ));
            }
            after = next;
        }
    }

    async fn create(&self, path: &str, body: &Value) -> Result<String> {
        let path = format!("{FOLDER}{path}");
        let made = self.project.call(Method::POST, &path, Some(body), &[]);
        read::owned(&made.await?, "id").ok_or_else(|| {
            let text = "The Foundry project started an evaluation and gave no id.";
            Error::new(ErrorKind::IntegrationInvalidResponse, text)
        })
    }

    /// Reads from the service. A run takes minutes and costs money, so a short problem of the connection does not end it.
    async fn get(&self, path: &str) -> Result<Value> {
        let path = format!("{FOLDER}{path}");
        let mut tries = 1;
        loop {
            let error = match self.project.call(Method::GET, &path, None, &[]).await {
                Ok(found) => return Ok(found),
                Err(error) if tries < TRIES && is_short(&error) => error,
                Err(error) => return Err(error),
            };
            tracing::debug!(%error, tries, "the service has a problem, so the same question comes again");
            tries += 1;
            let wanted = error.downcast_ref::<ServiceError>();
            let wanted = wanted
                .and_then(ServiceError::retry_after)
                .unwrap_or(Duration::ZERO);
            sleep(self.interval.max(wanted).min(self.limit)).await;
        }
    }
}

/// True for a problem that can be gone a moment later.
fn is_short(error: &Error) -> bool {
    if let Some(error) = error.downcast_ref::<ServiceError>() {
        let status = error.status.map(|status| status.as_u16());
        return matches!(status, Some(408 | 429 | 500..=599));
    }
    let kind = error
        .downcast_ref::<TransportError>()
        .map(TransportError::kind);
    matches!(
        kind,
        Some(
            TransportErrorKind::Connect
                | TransportErrorKind::Interrupted
                | TransportErrorKind::TimedOut
                | TransportErrorKind::Busy
        )
    )
}

fn stopped(reason: StopReason) -> Error {
    let text = format!("The evaluation was stopped: {}.", reason.as_str());
    Error::new(ErrorKind::Cancelled, text).with_detail(reason)
}
