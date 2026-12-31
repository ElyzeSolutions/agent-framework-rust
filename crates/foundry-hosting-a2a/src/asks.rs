//! What the agent asks from the caller.

use agent_framework_a2a::protocol::{Part, TaskState};
use agent_framework_core::Session;
use agent_framework_core::types::{
    AgentResponse, Arguments, Content, ContentKind, Error, ErrorKind, JsonMap, Result,
};
use agent_framework_foundry::toolbox::ConsentOrigins;
use agent_framework_foundry_hosting::{issue_approvals, prune_approvals};
use serde_json::{Value, json};

use crate::replies::HELP;

/// In the session: the task whose questions are open. Only this task can answer them.
pub(crate) const APPROVAL_TASK: &str = "_foundry_a2a_approval_task";
const CONSENT_HELP: &str = "Complete the OAuth consent, then send the request again on this task.";

/// The end of a turn, for the state of the task.
pub(crate) type Outcome = (TaskState, Vec<Part>);

/// The requests of one turn in the order of the agent.
#[derive(Default)]
pub(crate) struct Asks(Vec<Content>);

/// The id of a call. Only some types have a field for it, and others carry it in their JSON form.
fn call_id(content: &Content) -> Option<String> {
    match &content.kind {
        ContentKind::FunctionCall(call) => Some(call.call_id.clone()),
        ContentKind::FunctionResult(result) => Some(result.call_id.clone()),
        _ => Some(content.to_json().get("call_id")?.as_str()?.to_owned()),
    }
}

fn link(content: &Content) -> Option<&str> {
    match &content.kind {
        ContentKind::ConsentRequest(request) => Some(&request.consent_link),
        _ => None,
    }
}

fn wrong_output(text: &str) -> Error {
    Error::new(ErrorKind::AgentInvalidResponse, text)
}

impl Asks {
    pub(crate) fn add(&mut self, contents: &[Content]) {
        for content in contents {
            if let Some(kind) = content.type_name().strip_suffix("_result") {
                self.settle(content, &format!("{kind}_call"));
            } else if content.user_input_request {
                let link = link(content);
                let is_known =
                    link.is_some() && self.0.iter().any(|request| self::link(request) == link);
                if !is_known {
                    self.0.push(content.clone());
                }
            }
        }
    }

    /// Takes the requests of a whole answer when there were none in the parts.
    pub(crate) fn add_whole(&mut self, answer: &AgentResponse) {
        if self.0.is_empty() {
            for message in &answer.messages {
                self.add(&message.contents);
            }
        }
    }

    /// The agent ran a call itself after all, so the caller must not run it. When more than one call fits, the caller still sees all.
    fn settle(&mut self, result: &Content, kind: &str) {
        let own_id = match &result.kind {
            ContentKind::FunctionResult(result) => result.id.as_deref(),
            // The id of another result can name the result and not the call.
            _ => None,
        };
        let shared_id = call_id(result);
        let is_answered = |request: &Content| {
            request.type_name() == kind
                && match (own_id, &request.kind) {
                    (Some(id), ContentKind::FunctionCall(call)) => call.id.as_deref() == Some(id),
                    (Some(_), _) => false,
                    (None, _) => shared_id.is_some() && call_id(request) == shared_id,
                }
        };
        let mut places = (0..)
            .zip(&self.0)
            .filter(|(_, request)| is_answered(request));
        if let (Some((place, _)), None) = (places.next(), places.next()) {
            self.0.remove(place);
        }
    }

    /// How the task goes on. Each approval gets a new id, which the session knows. So save the session before the caller reads it.
    ///
    /// # Errors
    ///
    /// A request cannot go to the caller. Then the session must not be saved: it would wait for an answer that nobody can give. The
    /// text is only for the log.
    pub(crate) fn outcome(
        &self,
        session: &Session,
        task_id: &str,
        origins: &ConsentOrigins,
    ) -> Result<Outcome> {
        let is_approval = |request: &&Content| request.as_approval_request().is_some();
        let approvals: Vec<Content> = self.0.iter().filter(is_approval).cloned().collect();
        let consents: Vec<Content> = self
            .0
            .iter()
            .filter(|request| link(request).is_some())
            .cloned()
            .collect();
        if approvals.len() + consents.len() != self.0.len() {
            return Err(wrong_output(
                "The agent asked the caller to run a tool; A2A hosting cannot send tool calls.",
            ));
        }
        prune_approvals(session)?;
        let consent_parts = consent_parts(&consents, origins)?;
        if !approvals.is_empty() {
            let issued = issue_approvals(session, &approvals)?;
            session.set(APPROVAL_TASK, task_id.to_owned());
            let help = format!("The agent needs approval to continue. {HELP}");
            let mut parts = vec![Part::text(help)];
            parts.extend(issued.iter().filter_map(approval_part));
            parts.extend(consent_parts);
            return Ok((TaskState::InputRequired, parts));
        }
        if consent_parts.is_empty() {
            return Ok((TaskState::Completed, Vec::new()));
        }
        Ok(auth_required(consent_parts))
    }
}

/// The end of a turn that needs these consents.
pub(crate) fn consent_outcome(consents: &[Content], origins: &ConsentOrigins) -> Result<Outcome> {
    let mut asks = Asks::default();
    asks.add(consents);
    Ok(auth_required(consent_parts(&asks.0, origins)?))
}

fn auth_required(consents: Vec<Part>) -> Outcome {
    let mut parts = vec![Part::text(CONSENT_HELP)];
    parts.extend(consents);
    (TaskState::AuthRequired, parts)
}

fn approval_part(request: &Content) -> Option<Part> {
    // A value that the program sets is not the one of the model, and the person must see this.
    let shown = request.shown_call();
    let request = request.as_approval_request()?;
    let call = shown.as_deref().and_then(Content::as_function_call);
    let call = call.map_or_else(
        || json!({}),
        |call| {
            let arguments = match &call.arguments {
                None => Value::Null,
                Some(Arguments::Map(map)) => Value::Object(map.clone()),
                // A person must see what the model wrote, also when it is no JSON.
                Some(Arguments::Text(text)) => {
                    serde_json::from_str(text).unwrap_or_else(|_| Value::String(text.clone()))
                }
            };
            json!({"name": call.name, "arguments": arguments})
        },
    );
    Some(Part::data(json!({
        "type": "function_approval_request",
        "request_id": request.id,
        "function_call": call,
    })))
}

fn consent_parts(consents: &[Content], origins: &ConsentOrigins) -> Result<Vec<Part>> {
    let part = |consent: &Content| {
        let link = link(consent).filter(|link| origins.allows(link));
        let link = link.ok_or_else(|| {
            wrong_output(
                "OAuth consent request content must include an allowed safe HTTPS consent link.",
            )
        })?;
        let mut data = JsonMap::from_iter([
            ("type".to_owned(), "oauth_consent_request".into()),
            ("consent_link".to_owned(), link.into()),
        ]);
        let label = consent.additional_properties.get("openai");
        if let Some(Value::String(label)) = label.and_then(|it| it.get("server_label")) {
            data.insert("server_label".to_owned(), label.as_str().into());
        }
        Ok(Part::data(Value::Object(data)))
    };
    consents.iter().map(part).collect()
}
