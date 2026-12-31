//! Puts the text of a skill into a run before the model asks for it.

use std::collections::HashSet;
use std::sync::Arc;

use agent_framework_core::Turn;
use agent_framework_core::transcript::Marks;
use agent_framework_core::types::{Content, ContentKind, Message, Role};
use serde_json::json;
use tracing::{error, info};

use super::tools::find;
use super::{LOAD_SKILL, SKILL_CONTEXT_NAME};
use crate::Skill;
use crate::loaded::{is_in, loaded_skills};

/// The skills that a run needs from its start. Give it to the run as a value.
///
/// The program often knows the skill before the model does: the person chose it, or the open page needs it. The provider then puts the
/// text into the first request, in the form of a finished call of `load_skill`. This saves one call of the model.
///
/// - A skill whose text the model sees already is not put in again. So a program can name the same skills for each run, and a text that
///   compaction hid comes back.
/// - A name that the run does not have changes nothing. A skill with an error is left out, and the model can still ask for it.
/// - Nobody is asked for approval: the program made the choice.
/// - A run that goes on with an answer of a person or with the result of a call gets no text: nothing may come between a call and its
///   result.
///
/// A history does not keep these messages, unless it saves the context of this provider
/// ([`SaveContext`](agent_framework_core::SaveContext)). The provider sees only a history that is before it in the list.
///
/// ```
/// use agent_framework_core::Values;
/// use agent_framework_skills::PreloadSkills;
///
/// let values = Values::new().with(PreloadSkills::new(["release-notes"]));
/// ```
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PreloadSkills(Vec<String>);

impl PreloadSkills {
    /// The names of the skills, in the order of their texts.
    pub fn new<N: Into<String>>(names: impl IntoIterator<Item = N>) -> Self {
        Self(names.into_iter().map(Into::into).collect())
    }

    /// The names.
    #[must_use]
    pub fn names(&self) -> &[String] {
        &self.0
    }
}

/// The skills with their text in the messages that the run has so far.
pub(super) fn loaded_in(turn: &Turn) -> Vec<String> {
    let is_visible = |message: &&Message| !Marks::read(&message.additional_properties).excluded;
    loaded_skills(messages(turn).filter(is_visible))
}

/// Puts the texts in.
pub(super) async fn preload(id: &str, skills: &[Arc<dyn Skill>], turn: &mut Turn) {
    let Some(wanted) = turn.values.get::<PreloadSkills>().cloned() else {
        return;
    };
    if turn.input.iter().any(has_answer) {
        return;
    }
    let mut loaded = loaded_in(turn);
    let mut call_ids = CallIds::of(turn);
    for skill in wanted.0.iter().filter_map(|name| find(skills, name)) {
        let name = skill.frontmatter().name();
        if is_in(&loaded, name) {
            continue;
        }
        let Ok(text) = skill.instructions(None).await else {
            // The text of the error can hold private data, so it is not in the log.
            error!("Error loading skill '{name}' before the run");
            continue;
        };
        info!("Loading skill '{name}' before the run");
        let call_id = call_ids.next();
        let arguments = json!({"skill_name": name}).to_string();
        let call = Content::function_call(&call_id, LOAD_SKILL, arguments);
        let facts = text.additional_properties.clone();
        let mut result = Content::function_result(call_id, vec![text]);
        result.additional_properties = facts;
        let result = result.with_property(SKILL_CONTEXT_NAME, name);
        // One pair for each skill. So compaction can hide one of them.
        let pair = [
            Message::new(Role::ASSISTANT, vec![call]),
            Message::tool(vec![result]),
        ];
        turn.add_messages(id, pair);
        loaded.push(name.to_owned());
    }
}

/// True when the message answers a call or a question of an earlier run.
fn has_answer(message: &Message) -> bool {
    let is_answer = |part: &Content| {
        matches!(
            part.kind,
            ContentKind::FunctionResult(_) | ContentKind::ApprovalResponse(_)
        )
    };
    message.contents.iter().any(is_answer)
}

fn messages(turn: &Turn) -> impl Iterator<Item = &Message> {
    let context = turn.context().iter().flat_map(|(_, messages)| messages);
    context.chain(&turn.input)
}

/// Ids that no call of the conversation has. They are the same for the same conversation, so a cached prompt stays valid.
struct CallIds {
    taken: HashSet<String>,
    number: usize,
}

impl CallIds {
    fn of(turn: &Turn) -> Self {
        let contents = messages(turn).flat_map(|message| &message.contents);
        let ids = contents.filter_map(|content| {
            let call = content.as_function_call().map(|call| &call.call_id);
            call.or_else(|| content.as_function_result().map(|result| &result.call_id))
        });
        Self {
            taken: ids.cloned().collect(),
            number: 0,
        }
    }

    fn next(&mut self) -> String {
        loop {
            self.number += 1;
            let id = format!("{LOAD_SKILL}_{}", self.number);
            if !self.taken.contains(&id) {
                return id;
            }
        }
    }
}
