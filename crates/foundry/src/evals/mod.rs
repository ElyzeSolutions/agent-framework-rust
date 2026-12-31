//! Evaluations by a Foundry project: its evaluators score the answers of an agent with a model.
//!
//! [`FoundryEvals`] is an [`Evaluator`], so it works with everything in [`agent_framework_evaluation`]. It can also score answers that the
//! project has already, and an agent that lives in the project.

mod builder;
mod convert;
mod criteria;
mod read;
mod run;
mod spec;

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::BoxFuture;
use agent_framework_core::telemetry::{features, mark_feature_used};
use agent_framework_core::types::{JsonMap, Result};
use agent_framework_evaluation::{
    ConversationSplitter, EvalContext, EvalItem, EvalResults, Evaluator,
};
use serde_json::{Value, json};

pub use builder::FoundryEvalsBuilder;
pub use spec::{EvaluatorSpec, builtin};

use crate::project::{FoundryProject, wrong};
use criteria::ItemFields;
use run::Plan;

/// The name of the provider in the results.
const PROVIDER: &str = "Microsoft Foundry";

/// Scores items with the evaluators of a Foundry project. A clone is the same object.
///
/// An evaluator that gives no number has the score `NaN` in the results, so a [`Gate`](agent_framework_evaluation::Gate) for a score
/// does not accept it by accident.
///
/// The project gets the texts of the items, the images and the results of the tools. It keeps them with the run.
///
/// ```no_run
/// use agent_framework_core::Agent;
/// use agent_framework_core::types::Result;
/// use agent_framework_evaluation::AgentEvaluation;
/// use agent_framework_foundry::evals::builtin;
/// use agent_framework_foundry::{FoundryChatClient, FoundryEvals};
///
/// # async fn show(client: &FoundryChatClient, agent: &dyn Agent) -> Result<()> {
/// let evals = FoundryEvals::builder().client(client).evaluator(builtin::RELEVANCE).build()?;
/// let results = AgentEvaluation::new(["What is the weather in Bern?"])
///     .agent(agent)
///     .evaluator(evals)
///     .run()
///     .await?;
/// for result in &results {
///     result.ensure_passed()?;
/// }
/// # Ok(())
/// # }
/// ```
#[derive(Clone)]
pub struct FoundryEvals(Arc<Inner>);

struct Inner {
    project: FoundryProject,
    model: String,
    evaluators: Vec<EvaluatorSpec>,
    split: Arc<dyn ConversationSplitter>,
    interval: Duration,
    limit: Duration,
}

/// Answers that the project knows already.
///
/// The ids of responses go before the traces. An agent alone means all its traces of the last hours.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TraceSelection {
    /// The ids of responses of the Responses API.
    pub response_ids: Vec<String>,
    /// The ids of traces in the Application Insights of the project.
    pub trace_ids: Vec<String>,
    /// The id of an agent.
    pub agent_id: Option<String>,
    /// How many hours to look back. The default is 24.
    pub lookback_hours: u32,
}

impl Default for TraceSelection {
    fn default() -> Self {
        Self {
            response_ids: Vec::new(),
            trace_ids: Vec::new(),
            agent_id: None,
            lookback_hours: 24,
        }
    }
}

impl FoundryEvals {
    /// Starts to make the evaluators.
    pub fn builder() -> FoundryEvalsBuilder {
        FoundryEvalsBuilder::default()
    }

    /// The deployment of the model that scores.
    #[must_use]
    pub fn model(&self) -> &str {
        &self.0.model
    }

    /// Scores answers that the project has already, by their ids or from the traces of an agent.
    ///
    /// # Errors
    ///
    /// Nothing is selected, the project does not answer or refuses the run, or somebody stopped it.
    pub async fn evaluate_traces(
        &self,
        selection: &TraceSelection,
        context: &EvalContext,
    ) -> Result<EvalResults> {
        let agent = selection.agent_id.as_deref().filter(|id| !id.is_empty());
        let (scenario, source) = if !selection.response_ids.is_empty() {
            let ids = selection.response_ids.iter();
            let rows = ids.map(|id| json!({"item": {"resp_id": id}}));
            let params = json!({
                "type": "response_retrieval",
                "data_mapping": {"response_id": "{{item.resp_id}}"},
                "source": {"type": "file_content", "content": rows.collect::<Value>()},
            });
            let source = json!({"type": "azure_ai_responses", "item_generation_params": params});
            ("responses", source)
        } else if !selection.trace_ids.is_empty() || agent.is_some() {
            let mut source = JsonMap::new();
            let mut set = |key: &str, value: Value| source.insert(key.to_owned(), value);
            set("type", "azure_ai_traces".into());
            set("lookback_hours", selection.lookback_hours.into());
            if !selection.trace_ids.is_empty() {
                set("trace_ids", selection.trace_ids.clone().into());
            }
            if let Some(agent) = agent {
                set("agent_id", agent.into());
            }
            ("traces", source.into())
        } else {
            return Err(wrong(
                "Provide at least one of: response_ids, trace_ids, or agent_id",
            ));
        };
        let name = name_of(context, "Agent Framework Trace Eval");
        self.of_project(name, scenario, source, context).await
    }

    /// Lets the project ask an agent or a model of its own, and scores the answers.
    ///
    /// The target is in the form of the service, for example `{"type": "azure_ai_agent", "name": "guide"}`.
    ///
    /// # Errors
    ///
    /// The target has no type, there is no question, the project does not answer or refuses the run, or somebody stopped it.
    pub async fn evaluate_target(
        &self,
        target: &JsonMap,
        queries: &[&str],
        context: &EvalContext,
    ) -> Result<EvalResults> {
        if !target.contains_key("type") {
            return Err(wrong(
                "The target must include a 'type' key, for example 'azure_ai_agent'.",
            ));
        }
        if queries.is_empty() {
            return Err(wrong("Provide at least one question for the target."));
        }
        let rows = queries
            .iter()
            .map(|query| json!({"item": {"query": query}}));
        let source = json!({
            "type": "azure_ai_target_completions",
            "target": target,
            "source": {"type": "file_content", "content": rows.collect::<Value>()},
        });
        let name = name_of(context, "Agent Framework Target Eval");
        self.of_project(name, "target_completions", source, context)
            .await
    }

    /// A run with data that the project finds itself.
    async fn of_project(
        &self,
        name: String,
        scenario: &str,
        source: Value,
        context: &EvalContext,
    ) -> Result<EvalResults> {
        let inner = &*self.0;
        let evaluators = criteria::choose(&inner.evaluators, false);
        let plan = Plan {
            name,
            config: json!({"type": "azure_ai_source", "scenario": scenario}),
            criteria: criteria::criteria(&evaluators, &inner.model, None)?,
            source,
        };
        mark_feature_used(features::FOUNDRY_EVALS);
        inner.run(plan, &context.stop).await
    }

    /// A run with these items.
    fn plan(&self, items: &[EvalItem], context: &EvalContext) -> Result<Plan> {
        if items.is_empty() {
            return Err(wrong("There is no item to evaluate."));
        }
        let inner = &*self.0;
        let rows = items.iter().map(|item| convert::row(item, &*inner.split));
        let rows: Vec<_> = rows.collect();
        let has = |key: &str| rows.iter().any(|row| row.contains_key(key));
        let fields = ItemFields {
            context: has("context"),
            ground_truth: has("ground_truth"),
            tools: has("tool_definitions"),
        };
        let mut evaluators = criteria::choose(&inner.evaluators, fields.tools);
        if !fields.tools {
            evaluators = criteria::without_tools(evaluators)?;
        }
        let compares = |it: &EvaluatorSpec| it.is_builtin(builtin::SIMILARITY);
        if evaluators.iter().any(compares) {
            let open = rows.iter().filter(|row| !row.contains_key("ground_truth"));
            let open = open.count();
            if open > 0 {
                // Safe in a log: `open` is a number.
                tracing::warn!(
                    items = open,
                    "the evaluator 'similarity' needs an expected output, and some items have none"
                );
            }
        }
        let rows = rows.into_iter().map(|row| json!({ "item": row }));
        Ok(Plan {
            name: name_of(context, "Agent Framework Eval"),
            config: json!({
                "type": "custom",
                "item_schema": criteria::item_schema(fields),
                "include_sample_schema": true,
            }),
            criteria: criteria::criteria(&evaluators, &inner.model, Some(fields))?,
            source: json!({
                "type": "jsonl",
                "source": {"type": "file_content", "content": rows.collect::<Value>()},
            }),
        })
    }
}

fn name_of(context: &EvalContext, default: &str) -> String {
    let name = context.name.trim();
    if name.is_empty() { default } else { name }.to_owned()
}

impl Evaluator for FoundryEvals {
    fn name(&self) -> &str {
        PROVIDER
    }

    fn evaluate<'a>(
        &'a self,
        items: &'a [EvalItem],
        context: &'a EvalContext,
    ) -> BoxFuture<'a, Result<EvalResults>> {
        Box::pin(async move {
            let plan = self.plan(items, context)?;
            mark_feature_used(features::FOUNDRY_EVALS);
            self.0.run(plan, &context.stop).await
        })
    }
}

impl fmt::Debug for FoundryEvals {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FoundryEvals")
            .field("model", &self.0.model)
            .field("evaluators", &self.0.evaluators)
            .field("project", &self.0.project)
            .finish_non_exhaustive()
    }
}
