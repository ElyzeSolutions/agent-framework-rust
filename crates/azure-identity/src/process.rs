//! Starts `az` and `azd`.

use std::ffi::OsStr;
use std::io;
use std::process::{Output, Stdio};

use azure_identity::Executor;

/// Runs a program that ends together with the request: when somebody drops the request, the program stops.
#[derive(Debug)]
pub(crate) struct Programs;

#[async_trait::async_trait]
impl Executor for Programs {
    async fn run(&self, program: &OsStr, arguments: &[&OsStr]) -> io::Result<Output> {
        let mut command = tokio::process::Command::new(program);
        // Without an input, the program cannot wait for a person.
        command
            .args(arguments)
            .stdin(Stdio::null())
            .kill_on_drop(true);
        command.output().await
    }
}
