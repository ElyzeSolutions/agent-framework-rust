//! Starts a run at the service and waits for its end.

use std::collections::HashSet;

use agent_framework_core::telemetry::log_text;
use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_core::{StopReason, StopToken};
use agent_framework_evaluation::{EvalItemResult, EvalResults, RunStatus};
use agent_framework_transport::encoded;
use http::Method;
use serde_json::{Value, json};
use tokio::time::{Instant, sleep, timeout};

use super::{Inner, PROVIDER, read};
use crate::chat::FOLDER;

/// The most pages of results that are read. The service decides how many there are, and without a limit it could hold a program for ever.
const MOST_PAGES: usize = 1000;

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
            // A service that does not answer must not hold the program longer than the limit.
            let left = self.limit.saturating_sub(start.elapsed());
            let Ok(run) = timeout(left, self.get(path)).await else {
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
            tracing::debug!(
                run = results.run_id,
                status,
                "the evaluation is not complete"
            );
            let left = self.limit.saturating_sub(start.elapsed());
            sleep(self.interval.min(left)).await;
            // No time is left for another question.
            if start.elapsed() >= self.limit {
                results.status = RunStatus::TIMEOUT;
                return Ok(());
            }
        }
        if results.status == RunStatus::COMPLETED {
            let (items, problem) = self.items(path).await;
            if let Some(problem) = problem {
                tracing::warn!(
                    run = results.run_id,
                    problem = %log_text(&problem),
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

    /// The results of all items. The error says why some are missing. The run is complete and was paid for, so it never gets lost.
    async fn items(&self, run: &str) -> (Vec<EvalItemResult>, Option<Error>) {
        let mut items = Vec::new();
        let mut after: Option<String> = None;
        let mut seen = HashSet::new();
        for _ in 0..MOST_PAGES {
            let path = match &after {
                None => format!("{run}/output_items"),
                Some(id) => format!("{run}/output_items?after={}", encoded(id)),
            };
            let page = match self.get(&path).await {
                Ok(page) => page,
                Err(error) => return (items, Some(error)),
            };
            let Some(Value::Array(found)) = page.get("data") else {
                return (items, Some(missing("the service gave no list")));
            };
            items.extend(found.iter().map(read::item));
            if page.get("has_more").and_then(Value::as_bool) != Some(true) {
                return (items, None);
            }
            let last = || read::owned(found.last()?, "id");
            let next = read::owned(&page, "last_id").or_else(last);
            // Else the same pages would come again without an end.
            let is_new = next.as_ref().is_some_and(|next| seen.insert(next.clone()));
            if !is_new {
                let text = "the service does not say where the next ones are";
                return (items, Some(missing(text)));
            }
            after = next;
        }
        (items, Some(missing("there are more pages than the limit")))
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
        self.project
            .ask(&path, &[], self.interval, self.limit)
            .await
    }
}

fn missing(text: &str) -> Error {
    Error::new(ErrorKind::IntegrationInvalidResponse, text)
}

fn stopped(reason: StopReason) -> Error {
    let text = format!("The evaluation was stopped: {}.", reason.as_str());
    Error::new(ErrorKind::Cancelled, text).with_detail(reason)
}
