//! What the program decides about code in Monty.

use std::path::PathBuf;

use agent_framework_core::types::JsonMap;
use agent_framework_core::{DescriptionFormat, ParameterFormat, Tool};
use agent_framework_tools::code_act::CodeActApproval;

use super::capture::CaptureLimits;
use super::gate::Turns;
use super::{FileMount, ResourceLimits};

/// Options for [`MontyCodeActProvider`](super::MontyCodeActProvider) and [`execute_code`](super::execute_code).
pub struct MontyOptions {
    /// The tools that the code can call.
    pub tools: Vec<Tool>,
    /// JSON of the program for the tool `execute_code` itself, for example a security label for its whole result.
    pub additional_properties: JsonMap,
    /// When a person must say yes.
    pub approval: CodeActApproval,
    /// A folder that the code can read and write below `/input`. A mount with this path takes its place.
    pub workspace_root: Option<PathBuf>,
    /// More folders.
    pub file_mounts: Vec<FileMount>,
    /// The limits of the interpreter.
    pub limits: ResourceLimits,
    /// The most calls of tools in one run of the code.
    pub max_tool_calls: u32,
    /// The most printed letters that the model gets.
    pub max_output_letters: usize,
    /// The most letters of the value of the last line, as JSON.
    pub max_value_letters: usize,
    /// The limits for written files.
    pub capture: CaptureLimits,
    /// How the model reads about the parameters of the tools.
    pub description_format: DescriptionFormat,
    /// Whether the code and the model see why something failed. The text can hold data of the program, so the usual answer is only that it
    /// failed.
    pub detailed_errors: bool,
    /// How calls that write into the same folders wait for each other. All runs of a provider share it. Two providers with the same folder do
    /// not know of each other, so give each one its own folder.
    pub turns: Turns,
}

impl Default for MontyOptions {
    /// No tools and no files. 1000 calls of tools, 8192 printed letters, and 65536 letters of a value.
    fn default() -> Self {
        Self {
            tools: Vec::new(),
            additional_properties: JsonMap::new(),
            approval: CodeActApproval::default(),
            workspace_root: None,
            file_mounts: Vec::new(),
            limits: ResourceLimits::default(),
            max_tool_calls: 1000,
            max_output_letters: 8192,
            max_value_letters: 65_536,
            capture: CaptureLimits::default(),
            description_format: DescriptionFormat::All(ParameterFormat::Compact),
            detailed_errors: false,
            turns: Turns::default(),
        }
    }
}
