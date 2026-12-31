//! The programs `az` and `docker` for tests. Nothing starts and nothing goes to the network.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use agent_framework_core::BoxFuture;
use agent_framework_core::types::Result;
use agent_framework_program::{Launcher, Program, ProgramCommand, RunningProgram};

pub const URL: &str = "https://test-app.kindfield-12345.eastus.azurecontainerapps.io";

/// What the programs were asked, and what they answer.
#[derive(Clone)]
pub struct FakeAzure {
    /// The words of each program, with its name.
    pub calls: Arc<Mutex<Vec<Vec<String>>>>,
    /// The environment for apps in the resource group.
    environment: &'static str,
    /// The output of `az containerapp up`. `TOKEN` becomes the token of the call.
    output: &'static str,
    code: i32,
    /// The folder of the build, and the files that were in it.
    pub source: Arc<Mutex<(PathBuf, BTreeSet<String>)>>,
}

struct Ended(i32);

impl RunningProgram for Ended {
    fn wait(&mut self) -> BoxFuture<'_, Option<i32>> {
        Box::pin(std::future::ready(Some(self.0)))
    }

    fn terminate(&mut self) {}

    fn kill(&mut self) {}
}

impl FakeAzure {
    pub fn new(environment: &'static str, output: &'static str, code: i32) -> Self {
        Self {
            calls: Arc::default(),
            environment,
            output,
            code,
            source: Arc::default(),
        }
    }

    /// The words of the only `az containerapp up`.
    pub fn up(&self) -> Vec<String> {
        let calls = self.calls.lock().unwrap();
        let mut calls = calls
            .iter()
            .filter(|call| call.get(2).is_some_and(|word| word == "up"));
        let call = calls.next().unwrap().clone();
        assert!(calls.next().is_none());
        call
    }

    /// The token that the app got.
    pub fn token(&self) -> String {
        token_of(&self.up())
    }
}

fn files(root: &Path, folder: &Path) -> BTreeSet<String> {
    let mut all = BTreeSet::new();
    for entry in std::fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            all.extend(files(root, &path));
        } else {
            let place = path.strip_prefix(root).unwrap();
            all.insert(place.to_str().unwrap().replace('\\', "/"));
        }
    }
    all
}

fn token_of(call: &[String]) -> String {
    let mut words = call.iter();
    let token = words.find_map(|word| word.strip_prefix("DEVUI_AUTH_TOKEN="));
    token.unwrap().to_owned()
}

impl Launcher for FakeAzure {
    fn launch(&self, command: ProgramCommand) -> BoxFuture<'_, Result<Program>> {
        // The first words start a shell that joins both outputs.
        let call: Vec<String> = command.arguments.into_iter().skip(2).collect();
        let words: Vec<&str> = call.iter().map(String::as_str).collect();
        let (output, code) = match words.as_slice() {
            ["az", "containerapp", "up", ..] => {
                let mut words = call.iter().skip_while(|word| *word != "--source");
                let source = PathBuf::from(words.nth(1).unwrap());
                let files = files(&source, &source);
                *self.source.lock().unwrap() = (source, files);
                (self.output.replace("TOKEN", &token_of(&call)), self.code)
            }
            ["az", "containerapp", "env", ..] => (self.environment.to_owned(), 0),
            ["az", "provider", ..] => {
                let names = ["App", "ContainerRegistry", "OperationalInsights"];
                let names = names.map(|name| format!("Microsoft.{name}"));
                (serde_json::to_string(&names).unwrap(), 0)
            }
            _ => ("ok".to_owned(), 0),
        };
        self.calls.lock().unwrap().push(call);
        let program = Program {
            output: Box::new(std::io::Cursor::new(output.into_bytes())),
            input: Box::new(tokio::io::sink()),
            running: Box::new(Ended(code)),
        };
        Box::pin(std::future::ready(Ok(program)))
    }
}
