//! Lets a tool run only when the labels allow it.

use std::collections::BTreeSet;
use std::fmt;
use std::num::NonZeroUsize;
use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::types::{ApprovalRequest, Content, JsonMap};
use agent_framework_core::{
    Clock, Middleware, MiddlewareFuture, Next, Session, SystemClock, ToolCall, ToolError,
};
use serde_json::{Value, json};

use crate::Scope;
use crate::approval::{self, Binding, Limits};
use crate::facts::{end_of, unsafe_run};
use crate::preflight::{Preflight, preflight_of};
use crate::scope::STANDALONE_KEY;
use crate::violation::{Violation, entry, find};

const NO_TRACKER: &str = "The policy found no labels for this call. Install the label tracker before it, with the same session key.";
const UNSAFE: &str = "Policy violation: approval cannot be safely bound to this invocation";

const DEFAULT_PENDING: usize = 256;
const DEFAULT_LIFETIME: Duration = Duration::from_hours(1);

/// What happens to a call that is against the rules.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Answer {
    /// The run ends with an error text.
    Block,
    /// A person decides.
    Ask,
    /// The tool runs, and the log has a warning.
    Warn,
}

/// Lets a tool run only when the labels of the conversation and of the arguments allow it.
///
/// - An untrusted conversation or argument may start only a tool that accepts it.
/// - Private data may go only to a tool with a high enough limit, and the data of certain persons only to these persons.
///
/// Install it behind the [`LabelTracker`](crate::LabelTracker). Without a tracker each call stops the run. A tool with a policy that
/// cannot be read never runs.
///
/// Middleware is only around the tools that the loop runs. [`SecureAgent`](crate::SecureAgent) asks the policy about the tools of the
/// caller too, before the caller gets the call.
#[derive(Clone)]
pub struct PolicyEnforcer {
    key: Arc<str>,
    allowed: BTreeSet<String>,
    /// The two tools of the tracker may always run. A tool with the same name is not one of them.
    allows_own_tools: bool,
    answer: Answer,
    has_log: bool,
    limits: Limits,
    clock: Arc<dyn Clock>,
}

impl fmt::Debug for PolicyEnforcer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PolicyEnforcer")
            .field("key", &self.key)
            .field("allowed", &self.allowed)
            .field("answer", &self.answer)
            .field("has_log", &self.has_log)
            .field("limits", &self.limits)
            .finish_non_exhaustive()
    }
}

impl Default for PolicyEnforcer {
    fn default() -> Self {
        Self::new()
    }
}

impl PolicyEnforcer {
    /// A policy that blocks each call against the rules. The run ends then.
    #[must_use]
    pub fn new() -> Self {
        Self {
            key: STANDALONE_KEY.into(),
            allowed: BTreeSet::new(),
            allows_own_tools: false,
            answer: Answer::Block,
            has_log: true,
            limits: Limits {
                count: DEFAULT_PENDING,
                lifetime: Some(DEFAULT_LIFETIME),
            },
            clock: Arc::new(SystemClock),
        }
    }

    /// Names tools that may run in an untrusted conversation and with untrusted arguments.
    #[must_use]
    pub fn allow_untrusted<T: Into<String>>(mut self, tools: impl IntoIterator<Item = T>) -> Self {
        self.allowed.extend(tools.into_iter().map(Into::into));
        self
    }

    /// Lets the tools for hidden contents always run. They protect the contents themselves.
    pub(crate) fn allow_own_tools(mut self) -> Self {
        self.allows_own_tools = true;
        self
    }

    /// Asks a person in the place of a block. The question names all broken rules, and the answer counts one time for exactly this
    /// call.
    #[must_use]
    pub fn ask_person(mut self) -> Self {
        self.answer = Answer::Ask;
        self
    }

    /// Lets the tool run and only writes a warning. It is for a test of the rules, and it protects nothing.
    #[must_use]
    pub fn only_warn(mut self) -> Self {
        self.answer = Answer::Warn;
        self
    }

    /// Writes no log of the violations into the session.
    #[must_use]
    pub fn without_audit_log(mut self) -> Self {
        self.has_log = false;
        self
    }

    /// Sets how many questions of a session wait. The oldest one does not count any more when a new one has no place.
    #[must_use]
    pub fn max_pending_approvals(mut self, count: NonZeroUsize) -> Self {
        self.limits.count = count.get();
        self
    }

    /// Sets how long an answer to a question counts. `None` is for ever.
    #[must_use]
    pub fn approval_lifetime(mut self, lifetime: Option<Duration>) -> Self {
        self.limits.lifetime = lifetime;
        self
    }

    /// Sets the key of the state in a session. It must be the one of the tracker.
    #[must_use]
    pub fn session_key(mut self, key: impl Into<Arc<str>>) -> Self {
        self.key = key.into();
        self
    }

    /// Sets the clock for the age of a question.
    #[must_use]
    pub fn clock(mut self, clock: Arc<dyn Clock>) -> Self {
        self.clock = clock;
        self
    }

    /// True when the tool may run. When not, the output of the call has a question for a person.
    pub(crate) fn check(&self, call: &mut ToolCall) -> Result<bool, ToolError> {
        let preflight =
            preflight_of(call).filter(|preflight| preflight.security.scope.has_key(&self.key));
        let preflight = preflight.ok_or_else(|| unsafe_run(NO_TRACKER))?;
        // A middleware between the tracker and the policy can have changed the call.
        preflight.check(call)?;
        let tool = call.tool().name().to_owned();
        let errors = &preflight.policy.errors;
        if !errors.is_empty() {
            let reason = errors.join("; ");
            self.log(
                &preflight,
                &entry(&preflight, &tool, "invalid_policy", &reason),
            )?;
            let error = format!("Invalid FIDES tool policy: {reason}");
            return Err(block(call, &preflight, &error, Some("invalid_policy"), &[]));
        }
        let accepts_untrusted = preflight.policy.accepts_untrusted
            || self.allowed.contains(&tool)
            || (self.allows_own_tools && preflight.is_security_tool);
        let violations = find(&preflight, &tool, accepts_untrusted);
        let [first, ..] = violations.as_slice() else {
            return Ok(true);
        };
        for violation in &violations {
            self.log(&preflight, &violation.entry(&preflight, &tool))?;
        }
        match self.answer {
            Answer::Warn => {
                tracing::warn!(
                    tool,
                    "A call is against the policy. It runs, because the policy only warns."
                );
                Ok(true)
            }
            Answer::Block => {
                let kinds: Vec<&str> = violations.iter().map(|one| one.kind).collect();
                Err(block(
                    call,
                    &preflight,
                    &first.error,
                    first.shown_kind,
                    &kinds,
                ))
            }
            Answer::Ask => self.ask(call, &preflight, &violations),
        }
    }

    /// Looks for the answer of a person, or makes the question.
    fn ask(
        &self,
        call: &mut ToolCall,
        preflight: &Preflight,
        violations: &[Violation],
    ) -> Result<bool, ToolError> {
        // An old provider gives no framework id. Without any id, nobody could find the question again.
        let ids = [&call.context.id, &call.context.call_id];
        let id = ids.into_iter().find(|id| !id.is_empty()).cloned();
        let binding = Binding::of(call, preflight, violations);
        let Some((id, binding)) = id.zip(binding) else {
            let kind = Some("unsafe_approval_binding");
            return Err(block(call, preflight, UNSAFE, kind, &[]));
        };
        let (scope, now) = (&preflight.security.scope, self.clock.wall());
        let answered = call.request_id();
        if let Some(request_id) = answered
            && approval::take(scope, &id, request_id, &binding, self.limits, now).map_err(end_of)?
        {
            preflight.approve();
            tracing::warn!(
                tool = call.tool().name(),
                "A person approved a call against the policy."
            );
            let mark = ("user_approved_violation".to_owned(), Value::Bool(true));
            call.metadata.all_json_mut().extend([mark]);
            return Ok(true);
        }
        // An answer that does not fit must not fit the new question either.
        let is_replacement = call.is_approved();
        let request_id = if is_replacement {
            format!("{id}:replacement:{}", uuid::Uuid::new_v4().simple())
        } else {
            id.clone()
        };
        approval::store(scope, &id, &request_id, binding, self.limits, now).map_err(end_of)?;
        tracing::info!(
            tool = call.tool().name(),
            "A call against the policy waits for a person."
        );
        let own = question(call, preflight, violations, request_id, is_replacement);
        call.output = Some(vec![own]);
        Ok(false)
    }

    fn log(&self, preflight: &Preflight, entry: &JsonMap) -> Result<(), ToolError> {
        let part = |name| entry.get(name).and_then(Value::as_str);
        let (tool, kind) = (part("function"), part("type"));
        tracing::warn!(tool, kind, "A call is against the policy.");
        if self.has_log {
            preflight
                .security
                .scope
                .add_to_audit_log(entry)
                .map_err(end_of)?;
        }
        Ok(())
    }
}

/// Makes the text of a block. The framework wrote all of it, and the notes of the label stay out: they can be a text of a stranger.
fn block(
    call: &ToolCall,
    preflight: &Preflight,
    error: &str,
    kind: Option<&str>,
    violations: &[&str],
) -> ToolError {
    let mut answer = JsonMap::from_iter([
        ("error".to_owned(), Value::from(error)),
        ("function".to_owned(), call.tool().name().into()),
        (
            "context_label".to_owned(),
            json!(preflight.labels.context.without_metadata()),
        ),
    ]);
    if let Some(kind) = kind {
        answer.insert("violation_type".to_owned(), kind.into());
    }
    if violations.len() > 1 {
        answer.insert("violations".to_owned(), violations.into());
    }
    let answer = Content::text(Value::Object(answer).to_string());
    preflight.security.labels.own(&answer);
    ToolError::EndRun(Some(vec![answer]))
}

/// One question about all broken rules, so nobody approves something that is not on the screen.
fn question(
    call: &ToolCall,
    preflight: &Preflight,
    violations: &[Violation],
    request_id: String,
    is_replacement: bool,
) -> Content {
    let context = &call.context;
    let arguments = call.arguments.clone();
    let mut own = Content::function_call(&context.call_id, call.tool().name(), arguments);
    if let Some(own) = own.as_function_call_mut()
        && !context.id.is_empty()
    {
        own.id = Some(context.id.clone());
    }
    let reasons: Vec<&str> = violations.iter().map(|one| one.question.as_str()).collect();
    let kind = violations.first().map(|one| one.kind);
    let mut request = Content::from(ApprovalRequest {
        id: request_id.clone(),
        function_call: Box::new(own),
    });
    let label = json!(preflight.labels.context.without_metadata());
    request.additional_properties = JsonMap::from_iter([
        ("_approval_request_id".to_owned(), request_id.into()),
        (
            "_replacement_approval_request".to_owned(),
            is_replacement.into(),
        ),
        ("policy_violation".to_owned(), true.into()),
        ("violation_type".to_owned(), kind.into()),
        ("reason".to_owned(), reasons.join(" ").into()),
        ("context_label".to_owned(), label),
    ]);
    if violations.len() > 1 {
        let all = violations.iter();
        let all = all.map(|one| json!({"violation_type": one.kind, "reason": one.question}));
        let all = ("violations".to_owned(), all.collect());
        request.additional_properties.extend([all]);
    }
    request
}

impl Middleware<ToolCall> for PolicyEnforcer {
    fn handle<'a>(
        &'a self,
        call: &'a mut ToolCall,
        next: Next<'a, ToolCall>,
    ) -> MiddlewareFuture<'a, ToolCall> {
        Box::pin(async move {
            if self.check(call)? {
                next.run(call).await?;
            }
            Ok(())
        })
    }

    fn on_rejected(&self, session: &Session, request_ids: &[&str]) {
        let scope = Scope::new(session, Arc::clone(&self.key));
        if approval::forget(&scope, request_ids).is_err() {
            // The next call with this state fails, so the refused question opens nothing.
            tracing::error!("The security state of the session cannot be read.");
        }
    }

    fn session_keys(&self) -> Vec<String> {
        vec![self.key.as_ref().to_owned()]
    }
}
