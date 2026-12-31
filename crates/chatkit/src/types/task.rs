//! Steps that the assistant shows while it works.

use serde::{Deserialize, Serialize};

use super::Source;
use super::open::open_enum;

/// One step in a thread.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct TaskItem {
    /// The step.
    pub task: Task,
}

impl TaskItem {
    /// One step.
    #[must_use]
    pub fn new(task: Task) -> Self {
        Self { task }
    }
}

/// Some steps in a thread.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct WorkflowItem {
    /// The steps.
    pub workflow: Workflow,
}

impl WorkflowItem {
    /// Some steps.
    #[must_use]
    pub fn new(workflow: Workflow) -> Self {
        Self { workflow }
    }
}

/// Some steps with one title.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Workflow {
    /// `custom` or `reasoning`.
    #[serde(rename = "type")]
    pub kind: String,
    /// The steps.
    pub tasks: Vec<Task>,
    /// The title.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<WorkflowSummary>,
    /// The person sees the steps, not only the title.
    #[serde(default)]
    pub expanded: bool,
}

/// The title of some steps.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
#[non_exhaustive]
pub enum WorkflowSummary {
    /// A text.
    Custom {
        /// The text.
        title: String,
        /// The name of an icon.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        icon: Option<String>,
    },
    /// The time that the steps took.
    Duration {
        /// Seconds.
        duration: i64,
    },
}

open_enum! {
    /// One step.
    Task {
        /// A text of the program.
        Custom(CustomTask) = "custom",
        /// A search.
        Search(SearchTask) = "web_search",
        /// A thought of the model.
        Thought(ThoughtTask) = "thought",
        /// Some files.
        File(FileTask) = "file",
        /// An image.
        Image(ImageTask) = "image",
    }
}

fn none() -> String {
    "none".to_owned()
}

macro_rules! task {
    ($(#[$meta:meta])* $name:ident { $($(#[$field_meta:meta])* $field:ident: $type:ty,)* }) => {
        $(#[$meta])*
        #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
        pub struct $name {
            /// The mark in a list of steps: `none`, `loading` or `complete`.
            #[serde(default = "none")]
            pub status_indicator: String,
            /// The title.
            #[serde(default, skip_serializing_if = "Option::is_none")]
            pub title: Option<String>,
            $($(#[$field_meta])* pub $field: $type,)*
        }

        impl Default for $name {
            fn default() -> Self {
                Self {
                    status_indicator: none(),
                    title: None,
                    $($field: <$type>::default(),)*
                }
            }
        }
    };
}

task! {
    /// A text of the program.
    CustomTask {
        /// The name of an icon.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        icon: Option<String>,
        /// The text.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        content: Option<String>,
    }
}

task! {
    /// A search.
    SearchTask {
        /// The query in the title.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title_query: Option<String>,
        /// All queries.
        #[serde(default)]
        queries: Vec<String>,
        /// The pages.
        #[serde(default)]
        sources: Vec<Source>,
    }
}

task! {
    /// A thought of the model.
    ThoughtTask {
        /// The text.
        content: String,
    }
}

task! {
    /// Some files.
    FileTask {
        /// The files.
        #[serde(default)]
        sources: Vec<Source>,
    }
}

task! {
    /// An image.
    ImageTask {}
}
