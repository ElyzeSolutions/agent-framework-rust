//! What the program decides about code in Hyperlight.

use std::path::PathBuf;

use agent_framework_core::types::JsonMap;
use agent_framework_core::{DescriptionFormat, ParameterFormat, Tool};
use agent_framework_tools::code_act::CodeActApproval;

use super::{AllowedDomain, FileMount, HyperlightLimits};

/// Options for [`HyperlightCodeActProvider`](super::HyperlightCodeActProvider) and [`execute_code`](super::execute_code).
pub struct HyperlightOptions {
    /// The tools that the code can call.
    pub tools: Vec<Tool>,
    /// JSON of the program for the tool `execute_code` itself, for example a security label for its whole result.
    pub additional_properties: JsonMap,
    /// When a person must say yes.
    pub approval: CodeActApproval,
    /// A folder whose copy the code can read as `/input`. A link in it is an error.
    pub workspace_root: Option<PathBuf>,
    /// More files and folders.
    pub file_mounts: Vec<FileMount>,
    /// The places in the network that the code can reach. Without one, there is no network.
    pub allowed_domains: Vec<AllowedDomain>,
    /// The limits.
    pub limits: HyperlightLimits,
    /// How the model reads about the parameters of the tools.
    pub description_format: DescriptionFormat,
    /// Whether the code and the model see why something failed. The text can hold data of the program, so the usual answer is only that it
    /// failed.
    pub detailed_errors: bool,
}

impl Default for HyperlightOptions {
    /// No tools, no files, no network, and the usual limits.
    fn default() -> Self {
        Self {
            tools: Vec::new(),
            additional_properties: JsonMap::new(),
            approval: CodeActApproval::default(),
            workspace_root: None,
            file_mounts: Vec::new(),
            allowed_domains: Vec::new(),
            limits: HyperlightLimits::default(),
            description_format: DescriptionFormat::All(ParameterFormat::Compact),
            detailed_errors: false,
        }
    }
}
