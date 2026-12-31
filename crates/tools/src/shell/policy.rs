//! Rules that a command must pass before it runs.

use agent_framework_core::telemetry::log_text;
use std::fmt;
use std::sync::Arc;

use fancy_regex::{Error, RuntimeError};

use super::ShellError;

/// How many steps back a pattern can go. This is far more than a real rule needs, and it takes less than a second.
const STEPS: usize = 1_000_000;

/// A command that waits for a decision.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShellRequest {
    /// The command.
    pub command: String,
    /// The working directory of the tool, when the program set one.
    pub workdir: Option<String>,
}

impl ShellRequest {
    /// A command without a working directory.
    pub fn new(command: impl Into<String>) -> Self {
        Self {
            command: command.into(),
            workdir: None,
        }
    }
}

/// The answer of a policy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ShellDecision {
    /// The command can go on to the approval.
    Allow,
    /// The command does not run. The model gets this reason.
    Deny(String),
}

impl ShellDecision {
    /// Whether the command can go on.
    #[must_use]
    pub const fn is_allowed(&self) -> bool {
        matches!(self, Self::Allow)
    }

    /// Why the command does not run.
    #[must_use]
    pub fn reason(&self) -> Option<&str> {
        match self {
            Self::Allow => None,
            Self::Deny(reason) => Some(reason),
        }
    }
}

/// A pattern of a policy. A text ignores large and small letters. A pattern that the program built itself keeps its own options.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub enum Pattern {
    /// A pattern as Python and .NET write it. It can look ahead and back. It is stopped when it takes too long.
    Text(String),
    /// A pattern that always needs only one pass.
    Regex(regex::Regex),
    /// A pattern with its own limit of steps.
    FancyRegex(fancy_regex::Regex),
}

impl From<&str> for Pattern {
    fn from(text: &str) -> Self {
        Self::Text(text.to_owned())
    }
}

impl From<String> for Pattern {
    fn from(text: String) -> Self {
        Self::Text(text)
    }
}

impl From<regex::Regex> for Pattern {
    fn from(regex: regex::Regex) -> Self {
        Self::Regex(regex)
    }
}

impl From<fancy_regex::Regex> for Pattern {
    fn from(regex: fancy_regex::Regex) -> Self {
        Self::FancyRegex(regex)
    }
}

/// A pattern that is ready.
#[derive(Debug, Clone)]
enum Rule {
    Plain(regex::Regex),
    Fancy(fancy_regex::Regex),
}

/// The pattern had no answer in time.
struct TooLong;

impl Rule {
    fn new(pattern: Pattern) -> Result<Self, ShellError> {
        let text = match pattern {
            Pattern::Regex(regex) => return Ok(Self::Plain(regex)),
            Pattern::FancyRegex(regex) => return Ok(Self::Fancy(regex)),
            Pattern::Text(text) => text,
        };
        let mut builder = fancy_regex::RegexBuilder::new(&text);
        let regex = builder
            .case_insensitive(true)
            .backtrack_limit(STEPS)
            .build();
        regex.map(Self::Fancy).map_err(|error| {
            ShellError::Options(format!("the policy pattern {text} is wrong: {error}"))
        })
    }

    fn matches(&self, command: &str) -> Result<bool, TooLong> {
        match self {
            Self::Plain(regex) => Ok(regex.is_match(command)),
            Self::Fancy(regex) => regex.is_match(command).map_err(|error| {
                if !matches!(
                    error,
                    Error::RuntimeError(RuntimeError::BacktrackLimitExceeded)
                ) {
                    // Safe in a log: `regex` is a pattern of the program.
                    tracing::warn!(pattern = regex.as_str(), error = %log_text(&error), "a policy pattern failed");
                }
                TooLong
            }),
        }
    }

    fn as_str(&self) -> &str {
        match self {
            Self::Plain(regex) => regex.as_str(),
            Self::Fancy(regex) => regex.as_str(),
        }
    }
}

type Custom = Arc<dyn Fn(&ShellRequest) -> Option<ShellDecision> + Send + Sync>;

/// Rules for commands. The first one that has an answer decides:
///
/// 1. an empty command is denied,
/// 2. a command that matches the deny list is denied,
/// 3. a command that does not match the allow list is denied, when there is such a list,
/// 4. the function of the program can allow or deny,
/// 5. every other command is allowed.
///
/// **This is no protection.** It gives a friendly answer for commands that a program does not want. It only sees the letters of a
/// command, and not what the shell makes of them: `r\m -rf /`, `$(echo rm) -rf /` or a short Python program pass each such rule. So there
/// are no built-in patterns. The protection is a person who approves each command, or a container.
///
/// ```
/// use agent_framework_tools::shell::{ShellPolicy, ShellRequest};
///
/// # fn main() -> Result<(), agent_framework_tools::shell::ShellError> {
/// let policy = ShellPolicy::new().with_denylist([r"^ssh\b"])?;
/// assert!(!policy.evaluate(&ShellRequest::new("ssh host")).is_allowed());
/// assert!(policy.evaluate(&ShellRequest::new("ls")).is_allowed());
/// # Ok(())
/// # }
/// ```
#[derive(Clone, Default)]
pub struct ShellPolicy {
    denies: Vec<Rule>,
    allows: Option<Vec<Rule>>,
    custom: Option<Custom>,
}

impl ShellPolicy {
    /// A policy that allows every command that is not empty.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Denies commands that match one of these patterns.
    ///
    /// # Errors
    ///
    /// A pattern is wrong.
    pub fn with_denylist<P: Into<Pattern>>(
        mut self,
        patterns: impl IntoIterator<Item = P>,
    ) -> Result<Self, ShellError> {
        self.denies = rules(patterns)?;
        Ok(self)
    }

    /// Denies commands that match none of these patterns. An empty list denies everything.
    ///
    /// # Errors
    ///
    /// A pattern is wrong.
    pub fn with_allowlist<P: Into<Pattern>>(
        mut self,
        patterns: impl IntoIterator<Item = P>,
    ) -> Result<Self, ShellError> {
        self.allows = Some(rules(patterns)?);
        Ok(self)
    }

    /// Asks a function about commands that the lists let through. `None` allows the command.
    #[must_use]
    pub fn with_custom(
        mut self,
        decide: impl Fn(&ShellRequest) -> Option<ShellDecision> + Send + Sync + 'static,
    ) -> Self {
        self.custom = Some(Arc::new(decide));
        self
    }

    /// Decides about a command.
    ///
    /// A pattern that takes too long has no answer. Then the command is denied: a rule that nobody could check never lets a command
    /// through.
    #[must_use]
    pub fn evaluate(&self, request: &ShellRequest) -> ShellDecision {
        let command = request.command.trim();
        if command.is_empty() {
            return ShellDecision::Deny("command is empty".to_owned());
        }
        for rule in &self.denies {
            let pattern = rule.as_str();
            match rule.matches(command) {
                Ok(false) => {}
                Ok(true) => {
                    return ShellDecision::Deny(format!("matches denylist pattern: {pattern}"));
                }
                Err(TooLong) => {
                    // Safe in a log: `pattern` comes from the program.
                    tracing::warn!(
                        pattern,
                        "a deny pattern took too long; the command is denied"
                    );
                    return ShellDecision::Deny(format!(
                        "denylist pattern could not be evaluated in time: {pattern}"
                    ));
                }
            }
        }
        if let Some(rules) = &self.allows
            && !rules.iter().any(|rule| allows(rule, command))
        {
            return ShellDecision::Deny("command does not match allowlist".to_owned());
        }
        let custom = self.custom.as_ref();
        let answer = custom.and_then(|decide| decide(request));
        answer.unwrap_or(ShellDecision::Allow)
    }
}

impl fmt::Debug for ShellPolicy {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let texts = |rules: &[Rule]| -> Vec<String> {
            rules.iter().map(|rule| rule.as_str().to_owned()).collect()
        };
        f.debug_struct("ShellPolicy")
            .field("denylist", &texts(&self.denies))
            .field("allowlist", &self.allows.as_deref().map(texts))
            .field("custom", &self.custom.is_some())
            .finish()
    }
}

fn rules<P: Into<Pattern>>(patterns: impl IntoIterator<Item = P>) -> Result<Vec<Rule>, ShellError> {
    let patterns = patterns.into_iter();
    patterns.map(|pattern| Rule::new(pattern.into())).collect()
}

fn allows(rule: &Rule, command: &str) -> bool {
    rule.matches(command).unwrap_or_else(|TooLong| {
        let pattern = rule.as_str();
        // Safe in a log: `pattern` comes from the program.
        tracing::warn!(
            pattern,
            "an allow pattern took too long; it does not count as a match"
        );
        false
    })
}
