//! Another model says whether the request has its answer.

use std::fmt;
use std::sync::Arc;

use agent_framework_core::types::{ChatResponse, Message, Result};
use agent_framework_core::{
    BoxFuture, ChatClient, ChatOptions, ChatRequest, Delivery, ResponseFormat, share,
};
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::{Decision, LoopCondition, LoopRound};
use crate::texts::fill;

const DONE: &str = "VERDICT: DONE";
const MORE: &str = "VERDICT: MORE";
const CRITERIA: &str = "{{criteria}}";
const MISSING: &str = "An evaluator reviewed your previous response and judged that it does not yet fully address the original \
    request.\n\nEvaluator feedback: {feedback}\n\nRevise and continue so the original request is fully addressed.";
const INSTRUCTIONS: &str = "You are an evaluator. You are given a user's original request and an agent's latest response. Decide \
    whether the agent has fully addressed the original request. Set 'answered' to true if the request has been fully addressed, or \
    false if more work is still required, and use 'reasoning' to briefly justify your decision. If you cannot return structured \
    output, end your reply with a line reading exactly 'VERDICT: DONE' when the request has been fully addressed or 'VERDICT: MORE' \
    when more work is still required.{{criteria}}";

/// What a judge says about an answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct JudgeVerdict {
    /// The request has its answer.
    pub answered: bool,
    /// Why, in a few words. When something is missing, the agent reads it.
    #[serde(default)]
    pub reasoning: String,
}

impl JudgeVerdict {
    /// What a judge says about an answer.
    #[must_use]
    pub fn new(answered: bool, reasoning: impl Into<String>) -> Self {
        Self {
            answered,
            reasoning: reasoning.into(),
        }
    }
}

type ReadVerdict =
    Arc<dyn Fn(ChatResponse) -> BoxFuture<'static, Result<JudgeVerdict>> + Send + Sync>;

/// Asks another model after each round whether the first request has its answer. If not, the agent reads why and goes on.
///
/// The judge gets the first input and the last answer. **Use only a service that you trust as much as the model of the agent**: it sees
/// all that the agent wrote, and the agent follows what it says is missing.
///
/// ```
/// use agent_framework_core::ChatClient;
/// use agent_framework_harness::looping::{AgentLoop, Judge};
///
/// fn careful(model: impl ChatClient + 'static) -> AgentLoop {
///     let judge = Judge::new(model).criteria(["Names a source", "Is shorter than one page"]);
///     AgentLoop::judged_by(judge).max_rounds(3)
/// }
/// ```
#[derive(Clone)]
pub struct Judge {
    client: Arc<dyn ChatClient>,
    instructions: String,
    text: String,
    criteria: Vec<String>,
    options: ChatOptions,
    read: Option<ReadVerdict>,
}

impl fmt::Debug for Judge {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut debug = f.debug_struct("Judge");
        debug
            .field("criteria", &self.criteria)
            .finish_non_exhaustive()
    }
}

impl Judge {
    /// A judge with the usual instructions.
    #[must_use]
    pub fn new(client: impl ChatClient + 'static) -> Self {
        Self {
            client: share(client, |it| it),
            instructions: INSTRUCTIONS.to_owned(),
            text: MISSING.to_owned(),
            criteria: Vec::new(),
            options: ChatOptions {
                response_format: Some(verdict_format()),
                ..ChatOptions::default()
            },
            read: None,
        }
    }

    /// What the answer must have. The agent reads it before its first round, and the judge too.
    #[must_use]
    pub fn criteria<C: Into<String>>(mut self, criteria: impl IntoIterator<Item = C>) -> Self {
        self.criteria = criteria.into_iter().map(Into::into).collect();
        self.criteria.retain(|one| !one.trim().is_empty());
        self
    }

    /// Sets the instructions of the judge. `{{criteria}}` becomes the list of the criteria. Without it the judge does not get them.
    #[must_use]
    pub fn instructions(mut self, instructions: impl Into<String>) -> Self {
        self.instructions = instructions.into();
        self
    }

    /// Sets the input of the next round. `{feedback}` becomes what the judge says is missing.
    #[must_use]
    pub fn with_text(mut self, text: impl Into<String>) -> Self {
        self.text = text.into();
        self
    }

    /// Changes the options of the request to the judge, for example the model or the form of the verdict.
    #[must_use]
    pub fn options(mut self, change: impl FnOnce(&mut ChatOptions)) -> Self {
        change(&mut self.options);
        self
    }

    /// Reads the verdict with a function of the program, for a service with its own form. An error of the function ends the run.
    #[must_use]
    pub fn verdict(
        self,
        read: impl Fn(&ChatResponse) -> Result<JudgeVerdict> + Send + Sync + 'static,
    ) -> Self {
        self.verdict_async(move |answer| std::future::ready(read(&answer)))
    }

    /// The same for a function that waits.
    #[must_use]
    pub fn verdict_async<F, B>(mut self, read: F) -> Self
    where
        F: Fn(ChatResponse) -> B + Send + Sync + 'static,
        B: Future<Output = Result<JudgeVerdict>> + Send + 'static,
    {
        self.read = Some(Arc::new(move |answer| Box::pin(read(answer))));
        self
    }

    async fn ask(&self, round: &LoopRound) -> Result<JudgeVerdict> {
        let criteria = if self.criteria.is_empty() {
            String::new()
        } else {
            let list = bullets(&self.criteria);
            format!("\n\nThe response must satisfy all of the following criteria:\n{list}")
        };
        let mut messages = vec![
            Message::system(self.instructions.replace(CRITERIA, &criteria)),
            Message::user("Evaluate the agent's work. The user's original request follows:"),
        ];
        messages.extend(round.original_input.iter().cloned());
        messages.push(Message::user("The agent's latest response was:"));
        messages.extend(round.answer.messages.iter().cloned());
        messages.push(Message::user(
            "Has the original request been fully addressed?",
        ));
        let request =
            ChatRequest::new(messages, self.options.clone()).with_delivery(Delivery::Whole);
        let answer = self.client.respond(request).finish().await?;
        match &self.read {
            Some(read) => read(answer).await,
            None => Ok(read_verdict(&answer)),
        }
    }
}

impl LoopCondition for Judge {
    fn decide<'a>(&'a self, round: &'a LoopRound) -> BoxFuture<'a, Result<Decision>> {
        Box::pin(async move {
            let verdict = self.ask(round).await?;
            let reasoning = verdict.reasoning.trim();
            if verdict.answered {
                return Ok(Decision::stop()
                    .with_feedback(reasoning)
                    .because("completed"));
            }
            let decision = Decision::go_on().with_feedback(reasoning);
            if reasoning.is_empty() {
                return Ok(decision);
            }
            Ok(decision.with_input(fill(&self.text, &[("feedback", reasoning)])))
        })
    }

    fn instructions(&self) -> Option<String> {
        if self.criteria.is_empty() {
            return None;
        }
        let list = bullets(&self.criteria);
        Some(format!(
            "Your response must satisfy all of the following criteria:\n{list}"
        ))
    }
}

/// The JSON, or else the words at the end of the text. When both words are there, or none, the agent goes on: a wrong stop is worse than
/// one more round.
fn read_verdict(answer: &ChatResponse) -> JudgeVerdict {
    if let Ok(Some(verdict)) = answer.parse() {
        return verdict;
    }
    let text = answer.text();
    let shown = text.to_uppercase();
    JudgeVerdict {
        answered: shown.contains(DONE) && !shown.contains(MORE),
        reasoning: text,
    }
}

fn verdict_format() -> ResponseFormat {
    let schema = json!({
        "type": "object",
        "properties": {
            "answered": {
                "type": "boolean",
                "description": "True if the agent has fully addressed the original request and it adheres to the other judging \
                    standards, otherwise False.",
            },
            "reasoning": {
                "type": "string",
                "description": "Brief justification for the verdict.",
            },
        },
        "required": ["answered", "reasoning"],
        "additionalProperties": false,
    });
    ResponseFormat::schema("JudgeVerdict", schema)
}

fn bullets(items: &[String]) -> String {
    let lines: Vec<String> = items.iter().map(|item| format!("- {item}")).collect();
    lines.join("\n")
}
