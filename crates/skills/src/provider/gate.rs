//! Tools that need a skill first.

use std::sync::{Arc, Mutex, PoisonError};

use agent_framework_core::{
    ChatContext, GateAnswer, Middleware, MiddlewareFuture, Next, ToolCall, ToolGate,
};

use super::LOAD_SKILL;
use crate::Skill;
use crate::loaded::{is_in, loaded_skills};

/// One rule: this tool needs this skill.
pub(super) struct Rule {
    pub(super) tool: String,
    pub(super) skill: String,
}

/// The gate of one run. As chat middleware it sees which skills the model can read. As a gate of tools it stops a call.
#[derive(Clone)]
pub(super) struct Gate {
    rules: Arc<[Rule]>,
    /// The skills with their text in the last request.
    loaded: Arc<Mutex<Vec<String>>>,
}

impl Gate {
    /// The gate with the rules that a model can meet in this run. None: there is no such rule.
    pub(super) fn new(
        rules: &[Rule],
        skills: &[Arc<dyn Skill>],
        loaded: Vec<String>,
    ) -> Option<Self> {
        let rules = rules.iter().filter_map(|rule| {
            // The model reads the name, so it must be the one in the list of skills.
            let skill = super::tools::find(skills, &rule.skill)?;
            Some(Rule {
                tool: rule.tool.clone(),
                skill: skill.frontmatter().name().to_owned(),
            })
        });
        let rules: Arc<[_]> = rules.collect();
        (!rules.is_empty()).then(|| Self {
            rules,
            loaded: Arc::new(Mutex::new(loaded)),
        })
    }

    fn see(&self, context: &ChatContext) {
        let now = loaded_skills(context.request.messages.visible());
        let mut loaded = self.loaded.lock().unwrap_or_else(PoisonError::into_inner);
        if context.request.options.conversation_id.is_none() {
            *loaded = now;
            return;
        }
        // The service has the older messages, and the request has only the new ones.
        for name in now {
            if !is_in(&loaded, &name) {
                loaded.push(name);
            }
        }
    }

    /// The first skill that is missing for this tool.
    fn missing(&self, tool: &str) -> Option<&str> {
        let loaded = self.loaded.lock().unwrap_or_else(PoisonError::into_inner);
        let mut rules = self.rules.iter().filter(|rule| rule.tool == tool);
        let rule = rules.find(|rule| !is_in(&loaded, &rule.skill))?;
        Some(&rule.skill)
    }
}

impl Middleware<ChatContext> for Gate {
    fn handle<'a>(
        &'a self,
        context: &'a mut ChatContext,
        next: Next<'a, ChatContext>,
    ) -> MiddlewareFuture<'a, ChatContext> {
        self.see(context);
        Box::pin(async move { next.run(context).await })
    }
}

/// The rule comes before the question to a person: nobody must decide about a call that the model makes again after it loaded the skill.
impl ToolGate for Gate {
    fn check(&self, call: &ToolCall) -> GateAnswer {
        let tool = call.tool().name();
        self.missing(tool).map_or(GateAnswer::Pass, |skill| {
            GateAnswer::Refuse(format!(
                "Error: Tool '{tool}' needs the skill '{skill}'. Load it with `{LOAD_SKILL}`, then call the tool again."
            ))
        })
    }
}
