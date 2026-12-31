//! A small approval middleware for the tests. It keeps its rules and collected answers in the session, as the real one does.

use std::sync::Arc;

use agent_framework_core::types::{Content, Message, Role};
use agent_framework_core::{
    AgentContext, AgentStream, Halt, Middleware, MiddlewareFuture, MiddlewareSet, Next, Session,
};
use serde_json::{Value, json};

type Rule = Arc<dyn Fn(&Content) -> bool + Send + Sync>;

/// Says yes to a call when the rule or the session allows its tool. Everything else goes to the caller.
#[derive(Clone)]
pub struct Policy {
    key: &'static str,
    rule: Rule,
}

impl Policy {
    /// Keeps its state under this key and allows nothing itself.
    pub fn new(key: &'static str) -> Self {
        Self::with_rule(key, |_| false)
    }

    pub fn with_rule(
        key: &'static str,
        rule: impl Fn(&Content) -> bool + Send + Sync + 'static,
    ) -> Self {
        let rule = Arc::new(rule);
        Self { key, rule }
    }

    pub fn set(self) -> MiddlewareSet {
        MiddlewareSet::new().with_agent(self)
    }

    fn state(&self, session: &Session) -> Value {
        let known = session.get(self.key).unwrap();
        known.unwrap_or_else(|| json!({"rules": [], "collected_approval_responses": []}))
    }

    fn allows(&self, session: &Session, request: &Content) -> bool {
        let call = &request.as_approval_request().unwrap().function_call;
        let name = &call.as_function_call().unwrap().name;
        let state = self.state(session);
        let mut rules = state["rules"].as_array().unwrap().iter();
        (self.rule)(call) || rules.any(|rule| rule["tool_name"] == json!(name))
    }
}

impl Middleware<AgentContext> for Policy {
    fn handle<'a>(
        &'a self,
        context: &'a mut AgentContext,
        next: Next<'a, AgentContext>,
    ) -> MiddlewareFuture<'a, AgentContext> {
        Box::pin(async move {
            let session = context.request.session.clone();
            let session = session.expect("an approval needs a session");
            let mut state = self.state(&session);
            let collected = std::mem::take(&mut state["collected_approval_responses"]);
            let collected: Option<Vec<Content>> = serde_json::from_value(collected).unwrap();
            let collected = collected.unwrap_or_default();
            if !collected.is_empty() {
                let answers = Message::new(Role::USER, collected);
                context.request.input.push(answers);
            }
            state["collected_approval_responses"] = json!([]);
            session.set(self.key, state);
            loop {
                next.run(context).await?;
                let reply = context.reply.take().expect("a run has a reply");
                let answer = reply.finish().await.map_err(Halt::Fail)?;
                let asked = answer.user_input_requests();
                let asked: Vec<_> = asked
                    .filter(|one| one.as_approval_request().is_some())
                    .cloned()
                    .collect();
                if asked.is_empty() || !asked.iter().all(|one| self.allows(&session, one)) {
                    context.reply = Some(AgentStream::from_response(answer));
                    return Ok(());
                }
                let yes = asked.iter().map(|one| one.to_approval_response(true));
                let yes = yes.collect::<Result<Vec<_>, _>>().map_err(Halt::Fail)?;
                context.request.input = vec![Message::new(Role::USER, yes)];
            }
        })
    }

    fn session_keys(&self) -> Vec<String> {
        vec![self.key.to_owned()]
    }
}
