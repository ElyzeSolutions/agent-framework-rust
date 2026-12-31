//! The settings that all orchestrations have.

use std::collections::BTreeSet;
use std::sync::Arc;

use agent_framework_core::types::Result;
use agent_framework_workflows::{CheckpointStorage, Executor, HistoryKeeper, WorkflowBuilder};

use crate::{ParticipantName, invalid};

/// Which participants a setting means.
#[derive(Debug, Clone, Default)]
pub(crate) enum Chosen {
    /// The program did not say it.
    #[default]
    Unset,
    All,
    /// All that are no output. Only for progress.
    Others,
    These(Vec<ParticipantName>),
}

impl Chosen {
    pub(crate) fn these<N: Into<ParticipantName>>(names: impl IntoIterator<Item = N>) -> Self {
        Self::These(names.into_iter().map(Into::into).collect())
    }

    const fn is_empty(&self) -> bool {
        match self {
            Self::Unset => true,
            Self::These(names) => names.is_empty(),
            Self::All | Self::Others => false,
        }
    }

    /// The executors of an explicit list.
    fn find(&self, kind: &str, participants: &[Executor]) -> Result<Vec<Executor>> {
        let Self::These(names) = self else {
            return Ok(Vec::new());
        };
        let mut seen = BTreeSet::new();
        let mut found = Vec::with_capacity(names.len());
        for name in names {
            if !seen.insert(name) {
                let text = format!("Duplicate {kind} participant '{name}' in {kind}_participants.");
                return Err(invalid(text));
            }
            let mut all = participants.iter();
            let Some(one) = all.find(|one| one.id() == name.as_str()) else {
                let known: BTreeSet<&str> = participants.iter().map(Executor::id).collect();
                let text =
                    format!("Unknown {kind} participant '{name}'. Known participants: {known:?}");
                return Err(invalid(text));
            };
            found.push(one.clone());
        }
        Ok(found)
    }
}

/// The settings that all builders share. [`shared_settings`] writes the methods for them.
#[derive(Clone, Default)]
pub(crate) struct Settings {
    pub(crate) name: Option<String>,
    pub(crate) description: Option<String>,
    pub(crate) storage: Option<Arc<dyn CheckpointStorage>>,
    pub(crate) max_iterations: Option<usize>,
    pub(crate) sensitive: bool,
    pub(crate) outputs: Chosen,
    pub(crate) intermediates: Chosen,
}

/// Which participants are outputs when the program does not say it.
#[derive(Clone, Copy)]
pub(crate) enum Usual {
    None,
    Last,
    All,
}

impl Settings {
    /// Starts the workflow with everything that is not an edge. The build counts as this feature. `extra` always gives outputs of the workflow.
    pub(crate) fn start(
        &self,
        (feature, default_name, conversation): (u8, &str, HistoryKeeper),
        start: &Executor,
        participants: &[Executor],
        default_outputs: Usual,
        extra: &[Executor],
    ) -> Result<WorkflowBuilder> {
        let name = self.name.as_deref().filter(|name| !name.is_empty());
        let mut builder = WorkflowBuilder::new(start)
            .feature(feature)
            .conversation(conversation)
            .name(name.unwrap_or(default_name))
            .sensitive_data(self.sensitive);
        if let Some(description) = &self.description {
            builder = builder.description(description);
        }
        if let Some(storage) = &self.storage {
            builder = builder.checkpoints(Arc::clone(storage));
        }
        if let Some(rounds) = self.max_iterations {
            builder = builder.max_iterations(rounds);
        }
        let (outputs, intermediates) = self.designations(participants, default_outputs)?;
        Ok(builder
            .output_from(extra.iter().chain(&outputs))
            .intermediate_from(&intermediates))
    }

    /// The participants that give outputs, and the ones that show progress.
    fn designations(
        &self,
        participants: &[Executor],
        default_outputs: Usual,
    ) -> Result<(Vec<Executor>, Vec<Executor>)> {
        let is_unset = |chosen: &Chosen| matches!(chosen, Chosen::Unset);
        let is_explicit = !(is_unset(&self.outputs) && is_unset(&self.intermediates));
        if is_explicit && self.outputs.is_empty() && self.intermediates.is_empty() {
            return Err(invalid(
                "output_from and intermediate_output_from cannot both be empty.",
            ));
        }
        let without = |taken: &[Executor]| {
            let is_free = |one: &&Executor| !taken.iter().any(|other| other.id() == one.id());
            participants.iter().filter(is_free).cloned().collect()
        };
        let named = self.intermediates.find("intermediate", participants)?;
        let outputs: Vec<Executor> = match (&self.outputs, &self.intermediates) {
            (Chosen::All, _) => participants.to_vec(),
            (Chosen::These(_), _) => self.outputs.find("output", participants)?,
            (_, Chosen::All | Chosen::Others) => Vec::new(),
            // A participant that shows progress leaves the usual outputs.
            _ => {
                let mut usual: Vec<Executor> = without(&named);
                match default_outputs {
                    Usual::None => usual.clear(),
                    Usual::All => {}
                    Usual::Last => {
                        let last = participants.last().map(Executor::id);
                        usual.retain(|one| Some(one.id()) == last);
                    }
                }
                usual
            }
        };
        let intermediates = match &self.intermediates {
            Chosen::All => participants.to_vec(),
            Chosen::Others => without(&outputs),
            Chosen::These(_) | Chosen::Unset => named,
        };
        let output_ids: BTreeSet<&str> = outputs.iter().map(Executor::id).collect();
        let progress_ids: BTreeSet<&str> = intermediates.iter().map(Executor::id).collect();
        let both: Vec<_> = output_ids.intersection(&progress_ids).collect();
        if !both.is_empty() {
            let text =
                format!("Participants cannot be both output and intermediate designated: {both:?}");
            return Err(invalid(text));
        }
        Ok((outputs, intermediates))
    }
}

/// Writes the methods for the settings that all builders share.
macro_rules! shared_settings {
    ($builder:ident) => {
        impl $builder {
            /// The name of the workflow. A checkpoint belongs to a name.
            pub fn name(mut self, name: impl Into<String>) -> Self {
                self.settings.name = Some(name.into());
                self
            }

            /// What the workflow is for.
            pub fn description(mut self, description: impl Into<String>) -> Self {
                self.settings.description = Some(description.into());
                self
            }

            /// Saves a checkpoint after each round of the workflow.
            pub fn checkpoints(
                mut self,
                storage: std::sync::Arc<dyn agent_framework_workflows::CheckpointStorage>,
            ) -> Self {
                self.settings.storage = Some(storage);
                self
            }

            /// The most rounds of the workflow in one run, see
            /// [`WorkflowBuilder::max_iterations`](agent_framework_workflows::WorkflowBuilder::max_iterations). A run that needs more
            /// is an error.
            pub fn max_iterations(mut self, rounds: usize) -> Self {
                self.settings.max_iterations = Some(rounds);
                self
            }

            /// Puts the texts of errors into the events of failures, see
            /// [`WorkflowBuilder::sensitive_data`](agent_framework_workflows::WorkflowBuilder::sensitive_data).
            pub fn sensitive_data(mut self, allowed: bool) -> Self {
                self.settings.sensitive = allowed;
                self
            }

            /// The answers of these participants are outputs of the workflow.
            pub fn output_from<N: Into<$crate::ParticipantName>>(
                mut self,
                participants: impl IntoIterator<Item = N>,
            ) -> Self {
                self.settings.outputs = $crate::settings::Chosen::these(participants);
                self
            }

            /// The answers of all participants are outputs of the workflow.
            pub fn output_from_all(mut self) -> Self {
                self.settings.outputs = $crate::settings::Chosen::All;
                self
            }

            /// The answers of these participants are progress, and no outputs of the workflow.
            pub fn intermediate_from<N: Into<$crate::ParticipantName>>(
                mut self,
                participants: impl IntoIterator<Item = N>,
            ) -> Self {
                self.settings.intermediates = $crate::settings::Chosen::these(participants);
                self
            }

            /// The answers of all participants are progress. Then the participants give no output of the workflow.
            pub fn intermediate_from_all(mut self) -> Self {
                self.settings.intermediates = $crate::settings::Chosen::All;
                self
            }

            /// The answers of all participants that are no outputs are progress.
            ///
            /// Name the outputs too, with `output_from`. Alone, this call makes the answers of **all** participants progress, and the
            /// participants give no output of the workflow. To see the steps before the usual output, use `intermediate_from` with the names.
            pub fn intermediate_from_others(mut self) -> Self {
                self.settings.intermediates = $crate::settings::Chosen::Others;
                self
            }
        }
    };
}
pub(crate) use shared_settings;
