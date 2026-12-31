//! Follows labels through the tool calls of a conversation.

use std::sync::Arc;

use agent_framework_core::types::{Content, Error};
use agent_framework_core::{
    ArgumentError, ChatClient, Middleware, MiddlewareFuture, Next, Session, Tool, ToolCall,
    ToolContext, ToolError, share,
};

use crate::facts::{end_of, unsafe_run};
use crate::policy::ToolPolicy;
use crate::preflight::{Preflight, clear};
use crate::references::Resolved;
use crate::result::{Labeler, usual};
use crate::scope::{RunScopes, STANDALONE_KEY};
use crate::{
    CallLabels, Confidentiality, Integrity, Label, ResultLabels, Scope, Security, claim, combine,
    tools,
};

const NO_TEXT: &str = "The tool failed. Its error text is untrusted, so it is not shown.";

/// Follows labels through the tool calls of a conversation.
///
/// - It reads the labels of the arguments, also of the contents behind references, and publishes them as [`CallLabels`] in the
///   metadata of the call. A policy behind it decides with them.
/// - Only the tool gets the contents behind the references. All middleware sees the references.
/// - It gives each result a label. While the conversation is trusted, it hides untrusted results behind references, so the
///   conversation stays trusted.
///
/// The state is in the session. Install it outside of all middleware that must not see a result without a label, and before the
/// policy.
#[derive(Clone)]
pub struct LabelTracker {
    key: Arc<str>,
    /// The state of calls without a session.
    own: Scope,
    runs: Arc<RunScopes>,
    integrity: Integrity,
    confidentiality: Confidentiality,
    hides: bool,
    quarantine: Option<Arc<dyn ChatClient>>,
    tools: [Tool; 2],
}

impl std::fmt::Debug for LabelTracker {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LabelTracker")
            .field("key", &self.key)
            .field("integrity", &self.integrity)
            .field("confidentiality", &self.confidentiality)
            .field("hides", &self.hides)
            .field("has_quarantine", &self.quarantine.is_some())
            .finish_non_exhaustive()
    }
}

impl Default for LabelTracker {
    fn default() -> Self {
        Self::new()
    }
}

impl LabelTracker {
    /// A tracker that hides untrusted results. A tool without a policy gives untrusted and public results.
    #[must_use]
    pub fn new() -> Self {
        Self {
            key: STANDALONE_KEY.into(),
            own: Scope::standalone(),
            runs: Arc::default(),
            integrity: Integrity::Untrusted,
            confidentiality: Confidentiality::Public,
            hides: true,
            quarantine: None,
            tools: tools::security_tools(),
        }
    }

    /// Sets the key of the state in a session.
    #[must_use]
    pub fn session_key(mut self, key: impl Into<Arc<str>>) -> Self {
        self.key = key.into();
        self
    }

    /// Sets the integrity of the results of a tool that does not say its own.
    #[must_use]
    pub fn default_integrity(mut self, integrity: Integrity) -> Self {
        self.integrity = integrity;
        self
    }

    /// Sets the confidentiality of the results of a tool that does not say its own.
    #[must_use]
    pub fn default_confidentiality(mut self, confidentiality: Confidentiality) -> Self {
        self.confidentiality = confidentiality;
        self
    }

    /// Shows untrusted results to the model. Then the first one makes the conversation untrusted.
    #[must_use]
    pub fn show_untrusted(mut self) -> Self {
        self.hides = false;
        self
    }

    /// Sets the model that reads untrusted contents alone, without tools.
    #[must_use]
    pub fn quarantine_client(mut self, client: impl ChatClient + 'static) -> Self {
        self.quarantine = Some(share(client, |it| it));
        self
    }

    /// The state of a session, or the one of calls that have no session and no run. A run without a session has a state of its own.
    #[must_use]
    pub fn scope(&self, session: Option<&Session>) -> Scope {
        session.map_or_else(
            || self.own.clone(),
            |session| Scope::new(session, Arc::clone(&self.key)),
        )
    }

    fn scope_of(&self, call: &ToolCall) -> Scope {
        let ToolContext {
            session, run_id, ..
        } = &call.context;
        if session.is_none() && !run_id.is_empty() {
            return self.runs.of(run_id);
        }
        self.scope(session.as_ref())
    }

    /// The tools `quarantined_llm` and `inspect_variable` for the hidden contents. They work only with this tracker.
    #[must_use]
    pub fn security_tools(&self) -> Vec<Tool> {
        self.tools.to_vec()
    }

    /// Looks at the call, and publishes what the policy and the tool need. The answer is the label of a result without a claim.
    pub(crate) fn prepare(&self, call: &mut ToolCall) -> Result<(Arc<Preflight>, Label), Error> {
        let scope = self.scope_of(call);
        let tool = call.tool().clone();
        let policy = ToolPolicy::of(&tool, self.confidentiality);
        let is_security_tool = self.tools.iter().any(|own| own.is_same(&tool));
        let (arguments, values) = (&call.arguments, call.context.values.all_json());
        let resolved = if is_security_tool {
            Resolved::unchanged(arguments, values)
        } else {
            Resolved::of(&scope.variables(), arguments, values)?
        };
        let mut claims = claim::in_arguments(arguments);
        claims.extend(claim::in_arguments(values));

        let argument_label = combine(claims.iter().chain(&resolved.labels));
        let mut parts = Label::new(Integrity::Trusted, policy.confidentiality);
        if let Some(readers) = policy.readers(tool.name()) {
            parts = parts.only_for(readers);
        }
        let parts = combine([&parts, &argument_label]);
        let (integrity, source) = if let Some(integrity) = policy.source_integrity {
            (integrity, "source_integrity")
        } else if claims.is_empty() && resolved.labels.is_empty() {
            (self.integrity, "default")
        } else {
            // A claim in the arguments is a word of the model. Only an own content can say that the arguments are trusted.
            let own = if resolved.labels.is_empty() {
                self.integrity
            } else {
                combine(&resolved.labels).integrity
            };
            (own.max(combine(&claims).integrity), "input_labels_join")
        };
        let usual = usual(integrity, &parts, tool.name(), source);

        let labels = CallLabels {
            context: scope.context_label()?,
            arguments: argument_label,
            result: None,
        };
        let published = labels.clone();
        let security = Security {
            scope,
            labels: ResultLabels::default(),
            quarantine: self.quarantine.clone(),
            tool: tool.clone(),
        };
        let preflight = Preflight::new(call, security, policy, resolved, labels, is_security_tool);
        let metadata = call.metadata.typed_mut();
        metadata.insert(published);
        metadata.insert(Arc::clone(&preflight));
        Ok((preflight, usual))
    }

    /// Labels an answer that somebody gave in the place of the tool, before all middleware.
    pub(crate) fn label_answer(
        &self,
        call: &mut ToolCall,
        contents: Vec<Content>,
    ) -> Result<Vec<Content>, Error> {
        let (preflight, usual) = self.prepare(call)?;
        let labeler = Labeler {
            scope: &preflight.security.scope,
            tool: call.tool().name(),
            usual: &usual,
            arguments: &preflight.labels.arguments,
            known: &preflight.security.labels,
            guidance: &[],
            hides: self.hides,
            before: &preflight.labels.context,
        };
        Ok(labeler.label(contents)?.0)
    }

    async fn track(&self, call: &mut ToolCall, next: Next<'_, ToolCall>) -> Result<(), ToolError> {
        if call.hidden.is_some() {
            return Err(unsafe_run(
                "A tool call has two label trackers. Each one would hide contents from the other.",
            ));
        }
        call.output = None;
        let (preflight, usual) = self.prepare(call).map_err(end_of)?;
        // The state of the call is complete now, so a change after this point is an error.
        call.hidden = Some(Arc::clone(&preflight) as _);
        let end = next.run(call).await;
        clear(call);

        // A middleware can answer without the tool. The answer must be for the arguments that the policy saw.
        let has_answer = matches!(end, Ok(()) | Err(ToolError::EndRun(_)));
        if has_answer && !preflight.is_open() {
            preflight.check(call).inspect_err(|_| call.output = None)?;
        }
        let tool = call.tool().clone();
        let known = &preflight.security.labels;
        let failure = known.of_failure(&usual, &preflight.labels.arguments);
        let usual = known.of_other(&usual);
        let labeler = Labeler {
            scope: &preflight.security.scope,
            tool: tool.name(),
            usual: &usual,
            arguments: &preflight.labels.arguments,
            known,
            guidance: &preflight.policy.guidance,
            hides: self.hides,
            before: &preflight.labels.context,
        };
        // Nobody may see a result without a label, also when the state cannot be read now.
        let output = call.output.take();
        let end = match end.map_err(|error| preflight.without_values(error, &tool)) {
            // The text of a failed tool can be one of a stranger, or it can show a hidden content.
            Err(error) if preflight.is_open() && has_text(&error) => {
                if failure.is_trusted() && preflight.resolved.labels.is_empty() {
                    labeler.restrict(&failure).map_err(end_of)?;
                    Err(error)
                } else {
                    Err(without_text(error))
                }
            }
            other => other,
        };
        let (output, end) = settle(&labeler, output, end)?;
        let result = output.as_ref().map(|(_, label)| label.clone());
        call.output = output.map(|(contents, _)| contents);
        let mut labels = preflight.labels.clone();
        labels.result = result;
        call.metadata.typed_mut().insert(labels);
        end
    }
}

type Labeled = Option<(Vec<Content>, Label)>;

/// Labels what the call gives.
fn settle(
    labeler: &Labeler<'_>,
    output: Option<Vec<Content>>,
    end: Result<(), ToolError>,
) -> Result<(Labeled, Result<(), ToolError>), ToolError> {
    // A person reads a question, and the model does not.
    let is_question =
        |contents: &[Content]| matches!(contents, [one] if one.as_approval_request().is_some());
    let (contents, end) = match end {
        Ok(()) => (Some(output.unwrap_or_default()), Ok(())),
        Err(ToolError::EndRun(Some(own))) if is_question(&own) => {
            return Ok((None, Err(ToolError::EndRun(Some(own)))));
        }
        // The engine takes the output first, and then the contents of the signal.
        Err(ToolError::EndRun(own)) => (output.or(own), Err(ToolError::EndRun(None))),
        Err(ToolError::NeedsInput(contents)) => {
            let contents = labeler.beside_question(contents).map_err(end_of)?;
            return Ok((None, Err(ToolError::NeedsInput(contents))));
        }
        Err(error) => return Ok((None, Err(error))),
    };
    let labeled = match contents {
        None => None,
        Some(contents) if is_question(&contents) => Some((contents, labeler.usual.clone())),
        Some(contents) => Some(labeler.label(contents).map_err(end_of)?),
    };
    Ok((labeled, end))
}

/// The error with a fixed text. The program finds the first one as the source.
fn without_text(error: ToolError) -> ToolError {
    match error {
        ToolError::Failed(error) => {
            ToolError::Failed(Error::new(error.kind(), NO_TEXT).with_source(error))
        }
        ToolError::InvalidArguments(_) => ArgumentError::new("*", "does not fit", NO_TEXT).into(),
        _ => ToolError::Refused(NO_TEXT.to_owned()),
    }
}

/// True when a program can give the text of the error to the model.
const fn has_text(error: &ToolError) -> bool {
    matches!(
        error,
        ToolError::Failed(_) | ToolError::Refused(_) | ToolError::InvalidArguments(_)
    )
}

impl Middleware<ToolCall> for LabelTracker {
    fn handle<'a>(
        &'a self,
        call: &'a mut ToolCall,
        next: Next<'a, ToolCall>,
    ) -> MiddlewareFuture<'a, ToolCall> {
        Box::pin(self.track(call, next))
    }

    fn session_keys(&self) -> Vec<String> {
        vec![self.key.as_ref().to_owned()]
    }
}
