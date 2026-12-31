//! Runs the code in a new Python program and answers its calls of tools.

use std::path::PathBuf;
use std::pin::{Pin, pin};

use agent_framework_core::types::JsonMap;
use agent_framework_core::{ResultProperties, Tool, ToolContext, ToolError};
use serde_json::{Value, json};
use tokio::io::{AsyncWriteExt, BufReader};
use tokio::process::{ChildStdin, ChildStdout};
use tokio::time::timeout;

use super::message::{CodeResult, Message};
use super::python::{Script, line};
use super::{CodeActError, CodeActLimits};
use crate::process::{GRACE, Pipes, Process};
use crate::shell::capture::{read, within};
use crate::shell::host::Variables;
use crate::shell::parts::OutputBuffer;

/// How to start the program.
pub(super) struct Runner {
    pub(super) python: PathBuf,
    pub(super) script: Script,
    pub(super) limits: CodeActLimits,
    pub(super) variables: Variables,
    pub(super) workdir: Option<PathBuf>,
    pub(super) detailed_errors: bool,
}

/// What belongs to one run of the code.
#[derive(Clone, Copy)]
pub(super) struct Run<'a> {
    pub(super) runner: &'a Runner,
    pub(super) tools: &'a [Tool],
    pub(super) context: &'a ToolContext,
}

impl Run<'_> {
    /// Runs the code. At the end, nothing that it started is alive. A drop of this future ends everything too.
    pub(super) async fn run(self, code: &str) -> Result<CodeResult, ToolError> {
        let Runner { limits, .. } = self.runner;
        let mut command = self.runner.script.command(&self.runner.python);
        command.env_clear().envs(&self.runner.variables);
        if let Some(workdir) = &self.runner.workdir {
            command.current_dir(workdir);
        }
        // Python ends when its input closes. It must live until everything that it started is found. So this value goes last, also in a drop.
        let mut stdin;
        let start = Process::start(command);
        let (process, mut pipes) = start.map_err(CodeActError::io("Python did not start"))?;
        stdin = pipes.stdin.take();
        let talk = self.talk(code, stdin.as_mut(), pipes);
        let result = within(Some(limits.timeout), talk).await;
        process.kill(GRACE).await;
        result.unwrap_or_else(|| Err(CodeActError::Timeout(limits.timeout).into()))
    }

    /// Reads the error output beside the messages: a full pipe would stop the program.
    async fn talk(
        self,
        code: &str,
        stdin: Option<&mut ChildStdin>,
        pipes: Pipes,
    ) -> Result<CodeResult, ToolError> {
        let mut errors = OutputBuffer::new(self.runner.limits.stderr);
        let answer = {
            let mut errors = pin!(read(pipes.stderr, &mut errors));
            let mut answer = pin!(self.answer(code, stdin, pipes.stdout));
            let mut is_open = true;
            let answer = loop {
                tokio::select! {
                    biased;
                    answer = &mut answer => break answer?,
                    _ = &mut errors, if is_open => is_open = false,
                }
            };
            if answer.is_none() && is_open {
                let _ = timeout(GRACE, errors).await;
            }
            answer
        };
        answer.ok_or_else(|| CodeActError::NoResult(errors.format().0).into())
    }

    /// Gives the code to the program and answers until the result comes. `None` when the program ended without one.
    async fn answer(
        self,
        code: &str,
        stdin: Option<&mut ChildStdin>,
        stdout: Option<ChildStdout>,
    ) -> Result<Option<CodeResult>, ToolError> {
        let (Some(stdin), Some(stdout)) = (stdin, stdout) else {
            return Ok(None);
        };
        let mut stdout = pin!(BufReader::new(stdout));
        let limits = &self.runner.limits;
        let names: Vec<_> = self.tools.iter().map(Tool::name).collect();
        let request = json!({
            "code": code,
            "tool_names": names,
            "max_stdout_bytes": limits.stdout,
            "max_stderr_bytes": limits.stderr,
        });
        send(stdin, &self.runner.script.input(&request)).await;
        let mut calls = 0_u64;
        while let Some(message) = Message::read(stdout.as_mut(), limits).await? {
            match message.text("type").as_deref() {
                Some("complete") => {
                    let result = message.result(limits)?;
                    // Python still ends its open tasks. They can write files.
                    let _ = timeout(GRACE, end(stdout, limits)).await;
                    return Ok(Some(result));
                }
                Some("error") => return Err(message.error().into()),
                Some("tool_call") => {
                    calls += 1;
                    let answer = self.call(&message, calls).await?;
                    send(stdin, &line(&answer)).await;
                }
                // A newer program can say more.
                _ => {}
            }
        }
        Ok(None)
    }

    /// Calls a tool for the code. The code gets each failure as an exception. Only an error that must stop the whole run is an error here.
    async fn call(self, message: &Message, number: u64) -> Result<Value, ToolError> {
        let id = message.value("call_id").unwrap_or_default();
        let failed = |kind: &str, text: &str| json!({"call_id": id, "ok": false, "exc_type": kind, "message": text});
        let name = message.text("name").unwrap_or_default();
        if name.is_empty() {
            return Ok(failed("ToolError", "Tool call missing 'name'."));
        }
        let Some(tool) = self.tools.iter().find(|tool| tool.name() == name) else {
            return Ok(failed("UnknownTool", &format!("Unknown tool: {name}")));
        };
        let arguments = match message.value("kwargs") {
            Some(Value::Object(arguments)) => arguments,
            _ => JsonMap::new(),
        };
        let context = ToolContext {
            id: format!("{}/{number}", self.context.id),
            result_properties: ResultProperties::default(),
            ..self.context.clone()
        };
        match tool.invoke_raw(arguments, context).await {
            Ok(result) => Ok(json!({"call_id": id, "ok": true, "result": result})),
            Err(error @ ToolError::Abort(_)) => Err(error),
            // This text names the place and the rule, and no value. With it the code can do better.
            Err(ToolError::InvalidArguments(error)) if !self.runner.detailed_errors => {
                Ok(failed("ValueError", &error.to_string()))
            }
            Err(error) if self.runner.detailed_errors => {
                let (kind, text) = describe(&error);
                Ok(failed(&kind, &text))
            }
            Err(_) => Ok(failed("RuntimeError", "Host tool execution failed.")),
        }
    }
}

/// Reads until the program says that it is done, or until it is gone.
async fn end(mut stdout: Pin<&mut BufReader<ChildStdout>>, limits: &CodeActLimits) {
    while let Ok(Some(message)) = Message::read(stdout.as_mut(), limits).await {
        if message.text("type").as_deref() == Some("end") {
            return;
        }
    }
}

/// When the program is gone, the next read says so. So an error here says nothing new.
async fn send(stdin: &mut ChildStdin, text: &str) {
    if stdin.write_all(text.as_bytes()).await.is_ok() {
        let _ = stdin.flush().await;
    }
}

/// The kind and the text of a failure, with all its causes.
fn describe(error: &ToolError) -> (String, String) {
    match error {
        ToolError::Failed(error) | ToolError::Abort(error) => {
            let mut texts = vec![error.to_string()];
            let mut cause = std::error::Error::source(error);
            while let Some(error) = cause {
                let text = error.to_string();
                // Some errors have the text of their cause.
                if texts.last().is_none_or(|last| !last.contains(&text)) {
                    texts.push(text);
                }
                cause = error.source();
            }
            (format!("{:?}", error.kind()), texts.join(": "))
        }
        ToolError::InvalidArguments(error) => ("ValueError".to_owned(), error.detail.clone()),
        ToolError::Refused(text) => ("Refused".to_owned(), text.clone()),
        _ => {
            let text =
                "the tool needs a person or wants to end the run, and code cannot wait for that";
            ("RuntimeError".to_owned(), text.to_owned())
        }
    }
}
