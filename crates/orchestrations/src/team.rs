//! Who is in a team that an orchestrator leads, and the messages between them.

use std::collections::BTreeSet;
use std::sync::Arc;

use agent_framework_core::types::{AgentResponse, AgentResponseUpdate, JsonMap, Message, Result};
use agent_framework_workflows::{
    AgentExecutorRequest, Context, DataTypes, Executor, WorkflowBuilder, WorkflowData,
};
use serde::{Deserialize, Serialize};

use crate::{Participant, invalid};

/// Tells an executor of your own that it must speak. It answers with a [`GroupChatResponseMessage`] or an
/// [`AgentExecutorResponse`](agent_framework_workflows::AgentExecutorResponse). An agent gets an [`AgentExecutorRequest`].
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct GroupChatRequestMessage {
    /// What the orchestrator wants from it.
    #[serde(default)]
    pub additional_instruction: Option<String>,
    /// More data of the orchestrator.
    #[serde(default)]
    pub metadata: Option<JsonMap>,
}

/// Tells an executor of your own what the others said. It gives no answer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct GroupChatParticipantMessage {
    /// The messages.
    pub messages: Vec<Message>,
}

impl GroupChatParticipantMessage {
    /// What the others said.
    #[must_use]
    pub fn new(messages: Vec<Message>) -> Self {
        Self { messages }
    }
}

/// The answer of an executor of your own.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct GroupChatResponseMessage {
    /// The answer.
    pub message: Message,
}

impl GroupChatResponseMessage {
    /// The answer of an executor.
    #[must_use]
    pub fn new(message: Message) -> Self {
        Self { message }
    }
}

/// The data of the event `group_chat`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
#[non_exhaustive]
pub enum GroupChatEvent {
    /// The orchestrator gave the turn to a participant.
    RequestSent {
        /// The number of the round. It begins with 0.
        round_index: usize,
        /// The participant.
        participant_name: String,
    },
    /// A participant answered.
    ResponseReceived {
        /// The number of the rounds so far.
        round_index: usize,
        /// The participant.
        participant_name: String,
    },
}

/// The name of the event with a [`GroupChatEvent`].
pub const GROUP_CHAT_EVENT: &str = "group_chat";

macro_rules! data_types {
    ($($type:ty => $name:literal)+) => {
        $(impl agent_framework_workflows::WorkflowData for $type {
            fn data_type() -> agent_framework_workflows::DataType {
                agent_framework_workflows::DataType::named($name)
            }
        })+
    };
}
pub(crate) use data_types;
data_types! {
    GroupChatRequestMessage => "group_chat_request_message"
    GroupChatParticipantMessage => "group_chat_participant_message"
    GroupChatResponseMessage => "group_chat_response_message"
    GroupChatEvent => "group_chat_event"
}

/// A participant, as the one who chooses the next speaker sees it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct TeamMember {
    /// The name, which is the id of the executor.
    pub name: String,
    /// What the participant is for.
    pub description: String,
}

impl TeamMember {
    /// A participant with the text for the one who chooses.
    #[must_use]
    pub fn new(name: impl Into<String>, description: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            description: description.into(),
        }
    }
}

const NO_DESCRIPTION: &str =
    "<no description, use name to identify the purpose of this participant>";

/// What an orchestrator sends and yields.
pub(crate) type TeamContext<S> = Context<S, (AgentResponse, AgentResponseUpdate)>;

/// The messages from an orchestrator to its participants.
pub(crate) type Envelope = (
    AgentExecutorRequest,
    GroupChatRequestMessage,
    GroupChatParticipantMessage,
);

/// All participants of a team.
#[derive(Debug, Clone)]
pub(crate) struct Team {
    pub(crate) members: Arc<[TeamMember]>,
    agents: Arc<BTreeSet<String>>,
}

impl Team {
    pub(crate) fn new(participants: &[Participant], executors: &[Executor]) -> Self {
        let request = AgentExecutorRequest::data_type();
        let own = GroupChatRequestMessage::data_type();
        let is_agent = |executor: &&Executor| {
            let types = executor.input_types();
            types.contains(&request) && !types.contains(&own)
        };
        let agents = executors.iter().filter(is_agent);
        let agents = agents.map(|one| one.id().to_owned()).collect();
        let members = participants.iter().map(|participant| {
            let agent = match participant {
                Participant::Agent(agent) => Some(agent),
                Participant::Executor(executor) => executor.agent(),
            };
            let description = agent.and_then(|agent| agent.info().description.as_deref());
            let description = description.filter(|text| !text.is_empty());
            TeamMember {
                name: participant.id().to_string(),
                description: description.unwrap_or(NO_DESCRIPTION).to_owned(),
            }
        });
        Self {
            members: members.collect(),
            agents: Arc::new(agents),
        }
    }

    pub(crate) fn has(&self, name: &str) -> bool {
        self.members.iter().any(|member| member.name == name)
    }

    /// All names, for the text of an error.
    pub(crate) fn names(&self) -> String {
        let names: Vec<_> = self.members.iter().map(|one| one.name.as_str()).collect();
        names.join(", ")
    }

    /// Gives messages to a participant that must not answer yet.
    pub(crate) fn tell<S: DataTypes, Y: DataTypes>(
        &self,
        name: &str,
        messages: Vec<Message>,
        ctx: &Context<S, Y>,
    ) {
        let ctx = ctx.cast::<Envelope, ()>();
        if self.agents.contains(name) {
            ctx.send_to(name, AgentExecutorRequest::quiet(messages));
        } else {
            ctx.send_to(name, GroupChatParticipantMessage { messages });
        }
    }

    /// Gives the turn to a participant.
    pub(crate) fn ask<S: DataTypes, Y: DataTypes>(
        &self,
        name: &str,
        instruction: Option<String>,
        round_index: usize,
        ctx: &Context<S, Y>,
    ) {
        let ctx = ctx.cast::<Envelope, ()>();
        if self.agents.contains(name) {
            let messages = instruction.map(Message::user).into_iter().collect();
            ctx.send_to(name, AgentExecutorRequest::new(messages));
        } else {
            let request = GroupChatRequestMessage {
                additional_instruction: instruction,
                metadata: None,
            };
            ctx.send_to(name, request);
        }
        let participant_name = name.to_owned();
        let event = GroupChatEvent::RequestSent {
            round_index,
            participant_name,
        };
        ctx.emit(GROUP_CHAT_EVENT, event);
    }
}

/// Finds a list without participants, an agent without a name, and a name that is there two times.
pub(crate) fn check_names(participants: &[Participant]) -> Result<()> {
    if participants.is_empty() {
        return Err(invalid("participants cannot be empty"));
    }
    let mut names = BTreeSet::new();
    for participant in participants {
        if let Participant::Agent(agent) = participant
            && agent
                .info()
                .name
                .as_ref()
                .is_none_or(|name| name.is_empty())
        {
            let text = "Agent participants must have a non-empty name.";
            return Err(invalid(text));
        }
        let name = participant.id();
        if !names.insert(Arc::clone(&name)) {
            let text = format!("Duplicate participant name '{name}' detected");
            return Err(invalid(text));
        }
    }
    Ok(())
}

/// Connects the orchestrator with each participant, in both directions.
pub(crate) fn connect(
    builder: WorkflowBuilder,
    orchestrator: &Executor,
    participants: &[Executor],
) -> WorkflowBuilder {
    participants.iter().fold(builder, |builder, participant| {
        builder
            .edge(orchestrator, participant)
            .edge(participant, orchestrator)
    })
}
