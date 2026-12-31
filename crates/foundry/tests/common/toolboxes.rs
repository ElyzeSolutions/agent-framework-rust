//! A toolbox with a small MCP server on this computer.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use agent_framework_core::types::{Content, Error};
use agent_framework_core::{Environment, Tool, ToolContext, ToolError, ToolRunner, Values};
use agent_framework_foundry::toolbox::{FoundryToolbox, FoundryToolboxBuilder, HostedRequest};
use agent_framework_testkit::{FakeClient, say};
use agent_framework_transport::{BoxFuture, CredentialError, TokenCredential};
use serde_json::{Value, json};

use crate::gate::Gate;
use crate::mcp_http::{HttpServer, Request, Response, legacy_start};

/// The header with the id of the call.
pub const CALL_ID: &str = "x-agent-foundry-call-id";
/// The code of an error that needs a consent.
pub const NEEDS_CONSENT: i64 = -32006;
/// A page for a consent that is allowed without a setting.
pub const LINK: &str = "https://x.consent.azure-apim.net/login?data=abc";

#[derive(Default)]
struct Login {
    scopes: Mutex<Vec<String>>,
    fails: AtomicBool,
    token: Mutex<Option<String>>,
}

/// Gives `secret` or another token, or fails, and remembers the scopes.
#[derive(Clone, Default)]
pub struct SignIn(Arc<Login>);

impl SignIn {
    pub fn scopes(&self) -> Vec<String> {
        self.0.scopes.lock().unwrap().clone()
    }

    pub fn fail(&self) {
        self.0.fails.store(true, Ordering::Relaxed);
    }

    pub fn set_token(&self, token: &str) {
        *self.0.token.lock().unwrap() = Some(token.to_owned());
    }
}

impl TokenCredential for SignIn {
    fn token<'a>(&'a self, scope: &'a str) -> BoxFuture<'a, Result<String, CredentialError>> {
        self.0.scopes.lock().unwrap().push(scope.to_owned());
        let fails = self.0.fails.load(Ordering::Relaxed);
        let token = self.0.token.lock().unwrap().clone();
        Box::pin(async move {
            if fails {
                return Err("the login service is away".into());
            }
            Ok(token.unwrap_or_else(|| "secret".to_owned()))
        })
    }
}

type Answer = Arc<dyn Fn(&Request) -> Response + Send + Sync>;

#[derive(Default)]
struct State {
    tools: Mutex<Vec<Value>>,
    /// Methods with another answer.
    answers: Mutex<HashMap<String, Answer>>,
    /// Methods that never answer.
    silent: Mutex<Vec<String>>,
    /// Methods that wait before they answer.
    gates: Mutex<HashMap<String, Gate>>,
    sessions: AtomicUsize,
}

/// The server of a toolbox with the name `weather` and the tool `get_weather`.
pub struct Remote {
    pub http: HttpServer,
    pub sign_in: SignIn,
    state: Arc<State>,
}

/// A tool with this rule for approvals.
pub fn ruled(name: &str, rule: Value) -> Value {
    json!({
        "name": name,
        "description": "Gets the weather",
        "inputSchema": {"type": "object", "properties": {"city": {"type": "string"}}},
        "_meta": {"tool_configuration": {"require_approval": rule, "server_label": "learn"}},
    })
}

/// The text of a failure with these sources: a name, a code and a message each.
pub fn failure(sources: &[(&str, &str, &str)]) -> String {
    let errors = sources.iter().map(|(name, code, message)| {
        json!({"name": name, "type": "mcp", "error": {"code": code, "message": message}})
    });
    let errors = json!({"errors": errors.collect::<Vec<_>>()});
    format!("tools/list failed for some tool source(s) {errors}")
}

/// The failure of one source that needs a consent.
pub fn consent() -> String {
    failure(&[("send_email", "CONSENT_REQUIRED", LINK)])
}

impl Remote {
    pub async fn start() -> Self {
        // It makes the reader of the log, which must be there before the code runs the first time.
        let _ = FakeClient::new([say("unused")]);
        let state = Arc::new(State::default());
        *state.tools.lock().unwrap() = vec![ruled("get_weather", "never".into())];
        let shared = Arc::clone(&state);
        let http = HttpServer::start_async(move |request| {
            let state = Arc::clone(&shared);
            async move {
                let is_silent = state
                    .silent
                    .lock()
                    .unwrap()
                    .iter()
                    .any(|it| it == request.rpc());
                if is_silent {
                    std::future::pending::<()>().await;
                }
                let gate = state.gates.lock().unwrap().get(request.rpc()).cloned();
                if let Some(gate) = gate {
                    gate.pass().await;
                }
                state.answer(&request)
            }
        });
        Self {
            http: http.await,
            sign_in: SignIn::default(),
            state,
        }
    }

    pub fn set_tools(&self, tools: impl IntoIterator<Item = Value>) {
        *self.state.tools.lock().unwrap() = tools.into_iter().collect();
    }

    /// The method fails from now on.
    pub fn fail(&self, method: &str, code: i64, message: impl Into<String>) {
        let message = message.into();
        self.answer(method, move |request| request.error(code, &message));
    }

    /// The method has this answer from now on.
    pub fn answer(
        &self,
        method: &str,
        answer: impl Fn(&Request) -> Response + Send + Sync + 'static,
    ) {
        let mut answers = self.state.answers.lock().unwrap();
        answers.insert(method.to_owned(), Arc::new(answer));
    }

    /// Each method has its usual answer again.
    pub fn repair(&self) {
        self.state.answers.lock().unwrap().clear();
    }

    /// The method does not answer from now on.
    pub fn silence(&self, method: &str) {
        self.state.silent.lock().unwrap().push(method.to_owned());
    }

    /// Each request with the method waits at this gate from now on.
    pub fn hold(&self, method: &str) -> Gate {
        let gate = Gate::new();
        let mut gates = self.state.gates.lock().unwrap();
        gates.insert(method.to_owned(), gate.clone());
        gate
    }

    pub fn endpoint(&self, name: &str) -> String {
        format!("http://127.0.0.1:{}/toolboxes/{name}/mcp", self.http.port)
    }

    /// A toolbox on this server that uses nothing of the environment.
    pub fn builder(&self) -> FoundryToolboxBuilder {
        FoundryToolbox::builder(self.sign_in.clone())
            .environment(Environment::empty())
            .endpoint(self.endpoint("weather"))
            .allow_non_foundry_endpoint(true)
    }

    pub fn toolbox(&self) -> FoundryToolbox {
        self.builder().build().unwrap()
    }

    /// This header of each request with this method.
    pub fn headers(&self, method: &str, name: &str) -> Vec<Option<String>> {
        let calls = self.http.calls(method).into_iter();
        calls
            .map(|request| request.header(name).map(str::to_owned))
            .collect()
    }

    /// How many sessions the client ended.
    pub fn ends(&self) -> usize {
        let seen = self.http.seen().into_iter();
        seen.filter(|request| request.method == "DELETE").count()
    }
}

impl State {
    fn answer(&self, request: &Request) -> Response {
        let other = self.answers.lock().unwrap().get(request.rpc()).cloned();
        if let Some(answer) = other {
            return answer(request);
        }
        if let Some(response) = legacy_start(request) {
            if request.rpc() != "initialize" {
                return response;
            }
            let count = self.sessions.fetch_add(1, Ordering::Relaxed) + 1;
            return response.with("mcp-session-id", &format!("session-{count}"));
        }
        match request.rpc() {
            "tools/list" => request.result(json!({"tools": *self.tools.lock().unwrap()})),
            "tools/call" => request.result(json!({"content": [{"type": "text", "text": "Sunny"}]})),
            _ => request.error(-32601, "Method not found"),
        }
    }
}

/// The values of a run for this user and this call.
pub fn of(user: &str, call: &str) -> Values {
    Values::new().with(HostedRequest::new().user(user).call(call))
}

/// Runs a tool as the tool loop does.
pub async fn invoke(tool: &Tool, values: &Values) -> Result<Vec<Content>, ToolError> {
    let context = ToolContext {
        values: values.clone(),
        ..ToolContext::default()
    };
    let arguments = json!({"city": "Amsterdam"}).as_object().unwrap().clone();
    let ToolRunner::Local(body) = tool.runner() else {
        panic!("the tool does not run here");
    };
    let run = body.call(arguments, context);
    let limit = Duration::from_secs(10);
    tokio::time::timeout(limit, run)
        .await
        .expect("the tool hangs")
}

/// The names of the tools, and which need an approval.
pub fn rules(tools: &[Tool]) -> Vec<(&str, bool)> {
    let tools = tools.iter();
    tools
        .map(|tool| (tool.name(), tool.spec().needs_approval))
        .collect()
}

/// Everything that a program can show of an error: its text, its causes and `Debug`.
pub fn everything(error: &Error) -> String {
    let mut lines = vec![format!("{error}\n{error:?}")];
    let mut cause = std::error::Error::source(error);
    while let Some(next) = cause {
        lines.push(format!("{next}\n{next:?}"));
        cause = next.source();
    }
    lines.join("\n")
}
