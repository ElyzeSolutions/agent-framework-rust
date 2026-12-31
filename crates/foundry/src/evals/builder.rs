//! The settings of the evaluators.

use std::fmt;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::Environment;
use agent_framework_core::types::Result;
use agent_framework_evaluation::{ConversationSplit, ConversationSplitter};
use agent_framework_openai::client::TokenCredential;

use super::{EvaluatorSpec, FoundryEvals, Inner};
use crate::chat::FoundryChatClient;
use crate::project::{FoundryProject, FoundryProjectBuilder, setting, settings, wrong};

/// The model that scores, when a program names none and the environment neither.
const MODEL: &str = "gpt-4o";

/// Makes [`FoundryEvals`].
///
/// Give a chat client, a project, or the address and the credential of one. A setting that you do not give comes from the file of
/// [`env_file`](Self::env_file), and then from the environment.
#[must_use = "`build` makes the evaluators"]
pub struct FoundryEvalsBuilder {
    evaluators: Vec<EvaluatorSpec>,
    model: Option<String>,
    split: Arc<dyn ConversationSplitter>,
    interval: Duration,
    limit: Duration,
    given: Option<FoundryProject>,
    project: FoundryProjectBuilder,
}

impl Default for FoundryEvalsBuilder {
    fn default() -> Self {
        Self {
            evaluators: Vec::new(),
            model: None,
            split: Arc::new(ConversationSplit::LastTurn),
            interval: Duration::from_secs(5),
            limit: Duration::from_secs(180),
            given: None,
            project: FoundryProjectBuilder::default(),
        }
    }
}

impl FoundryEvalsBuilder {
    /// Adds an evaluator: a name of [`builtin`](super::builtin), or a
    /// [`GeneratedEvaluatorRef`](agent_framework_evaluation::GeneratedEvaluatorRef).
    ///
    /// Without any, it is `relevance`, `coherence` and `task_adherence`, and for items with tools `tool_call_accuracy` too.
    pub fn evaluator(mut self, evaluator: impl Into<EvaluatorSpec>) -> Self {
        self.evaluators.push(evaluator.into());
        self
    }

    /// Adds several evaluators.
    pub fn evaluators<E: Into<EvaluatorSpec>>(
        mut self,
        evaluators: impl IntoIterator<Item = E>,
    ) -> Self {
        self.evaluators
            .extend(evaluators.into_iter().map(Into::into));
        self
    }

    /// The deployment of the model that scores. Without it, it is the model of the client. A project that this builder opens takes the
    /// variable `FOUNDRY_MODEL`, and then `gpt-4o`.
    pub fn model(mut self, model: impl Into<String>) -> Self {
        self.model = Some(model.into());
        self
    }

    /// Where the answer starts in a conversation, for items that do not say it. The default is the last turn.
    pub fn split(mut self, split: impl ConversationSplitter + 'static) -> Self {
        self.split = Arc::new(split);
        self
    }

    /// How long to wait before the next question whether the run is complete. The default is 5 seconds.
    pub fn poll_interval(mut self, interval: Duration) -> Self {
        self.interval = interval;
        self
    }

    /// The longest time to wait for a run. The default is 3 minutes. After it the results have the status `timeout`, and the service
    /// can still finish the run.
    pub fn timeout(mut self, limit: Duration) -> Self {
        self.limit = limit;
        self
    }

    /// Uses the project of this client, and its model when [`model`](Self::model) names no other one.
    pub fn client(mut self, client: &FoundryChatClient) -> Self {
        self.given = Some(client.project().clone());
        let model = || client.model().to_owned();
        self.model.get_or_insert_with(model);
        self
    }

    /// Uses a project that exists already. Then the address and the credential of this builder do not count, and [`model`](Self::model)
    /// is necessary.
    pub fn project(mut self, project: FoundryProject) -> Self {
        self.given = Some(project);
        self
    }

    /// The address of the project. Its variable is `FOUNDRY_PROJECT_ENDPOINT`.
    pub fn project_endpoint(mut self, endpoint: impl Into<String>) -> Self {
        self.project = self.project.endpoint(endpoint);
        self
    }

    /// Signs in with tokens for Foundry, see [`FoundryProjectBuilder::credential`].
    pub fn credential(mut self, credential: impl TokenCredential + 'static) -> Self {
        self.project = self.project.credential(credential);
        self
    }

    /// A file with lines like `FOUNDRY_MODEL=...`. It wins over the environment.
    pub fn env_file(mut self, path: impl Into<PathBuf>) -> Self {
        self.project = self.project.env_file(path);
        self
    }

    /// Other variables than the ones of the process.
    pub fn environment(mut self, environment: Environment) -> Self {
        self.project = self.project.environment(environment);
        self
    }

    /// Makes the evaluators. No request is sent.
    ///
    /// # Errors
    ///
    /// The address, the credential or the model is missing, nobody knows the name of an evaluator, or a time is zero.
    pub fn build(self) -> Result<FoundryEvals> {
        for evaluator in &self.evaluators {
            evaluator.service_name()?;
        }
        if self.interval.is_zero() || self.limit.is_zero() {
            return Err(wrong(
                "The poll interval and the timeout must be longer than zero.",
            ));
        }
        let is_set = |model: &String| !model.trim().is_empty();
        let (project, model) = if let Some(project) = self.given {
            let model = self.model.filter(is_set).ok_or_else(|| {
                wrong(
                    "Model is required. Set 'model', or use a FoundryChatClient that has a model.",
                )
            })?;
            (project, model)
        } else {
            let settings = settings(self.project.env_file.as_deref(), &self.project.environment)?;
            let model = setting(self.model, &settings, "FOUNDRY_MODEL").filter(is_set);
            let project = self.project.open(&settings)?;
            (project, model.unwrap_or_else(|| MODEL.to_owned()))
        };
        Ok(FoundryEvals(Arc::new(Inner {
            project,
            model,
            evaluators: self.evaluators,
            split: self.split,
            interval: self.interval,
            limit: self.limit,
        })))
    }
}

impl fmt::Debug for FoundryEvalsBuilder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FoundryEvalsBuilder")
            .field("evaluators", &self.evaluators)
            .field("model", &self.model)
            .finish_non_exhaustive()
    }
}
