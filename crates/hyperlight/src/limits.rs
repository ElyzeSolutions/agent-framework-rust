//! What the code can use.

use std::time::Duration;

use super::HyperlightError;

/// The limits of the sandbox itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SandboxLimits {
    /// The most files that the code can give back.
    pub max_output_files: usize,
    /// The most bytes of one file.
    pub max_output_file_bytes: u64,
    /// The most bytes of all files.
    pub max_output_total_bytes: u64,
    /// The memory for the data of the code. `None` is the usual size of the sandbox: a virtual machine always has a fixed size.
    pub heap_bytes: Option<u64>,
    /// The memory for calls inside of each other. `None` is the usual size of the sandbox.
    pub stack_bytes: Option<u64>,
}

impl Default for SandboxLimits {
    /// 20 files, 5 MiB for one and 20 MiB for all.
    fn default() -> Self {
        Self {
            max_output_files: 20,
            max_output_file_bytes: 5 * 1024 * 1024,
            max_output_total_bytes: 20 * 1024 * 1024,
            heap_bytes: None,
            stack_bytes: None,
        }
    }
}

/// All limits for one run of the code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HyperlightLimits {
    /// The time for one run, with the start of the sandbox and with the tools. The time in the queue does not count.
    pub execution_time: Duration,
    /// The most calls of tools.
    pub max_tool_calls: u32,
    /// The most printed letters that the model gets, for the normal output and for the errors.
    pub max_printed_letters: usize,
    /// The most bytes of files that the code gets.
    pub max_input_bytes: u64,
    /// The limits of the sandbox itself.
    pub sandbox: SandboxLimits,
}

impl Default for HyperlightLimits {
    /// 30 seconds, 1000 calls of tools, 65536 printed letters and 256 MiB of files.
    fn default() -> Self {
        Self {
            execution_time: Duration::from_secs(30),
            max_tool_calls: 1000,
            max_printed_letters: 65_536,
            max_input_bytes: 256 * 1024 * 1024,
            sandbox: SandboxLimits::default(),
        }
    }
}

impl HyperlightLimits {
    /// A limit of zero is a mistake: no code could give a result.
    pub(crate) fn check(&self) -> Result<(), HyperlightError> {
        let sandbox = &self.sandbox;
        for (name, is_fine) in [
            ("execution_time", !self.execution_time.is_zero()),
            ("max_output_files", sandbox.max_output_files > 0),
            ("max_output_file_bytes", sandbox.max_output_file_bytes > 0),
            ("max_output_total_bytes", sandbox.max_output_total_bytes > 0),
            ("heap_bytes", sandbox.heap_bytes != Some(0)),
            ("stack_bytes", sandbox.stack_bytes != Some(0)),
        ] {
            if !is_fine {
                let text = format!("{name} must be more than zero.");
                return Err(HyperlightError::Options(text));
            }
        }
        Ok(())
    }
}
