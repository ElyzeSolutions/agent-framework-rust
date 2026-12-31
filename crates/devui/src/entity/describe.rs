//! Lets an entity describe itself.

use std::collections::BTreeSet;

use agent_framework_agent::ChatAgent;
use agent_framework_core::Instructions;
use agent_framework_workflows::Workflow;
use serde_json::Value;

use super::schema::{input_schema, select_input_type};
use super::{Entity, EntityBody, EntityInfo, EntitySource, Shown};
use crate::json::Json as _;

/// What an agent with a model tells about itself. Another agent tells only its name.
pub(super) fn chat_agent(agent: &ChatAgent) -> Shown {
    let client = agent.client().info();
    let options = agent.options();
    let mut shown = Shown {
        instructions: options.instructions.as_ref().map(text_of),
        model: options.model.clone().or_else(|| client.model.clone()),
        client: Some(client.provider.to_string()),
        providers: agent
            .providers()
            .iter()
            .map(|provider| provider.id().to_owned())
            .collect(),
        ..Shown::default()
    };
    let provider = Value::from(client.provider.as_ref());
    let facts = [
        ("agent_type", Some(Value::from("ChatAgent"))),
        ("provider_name", Some(provider.clone())),
        ("chat_client_provider", Some(provider)),
        (
            "provider_uri",
            client.server_address.clone().map(Value::from),
        ),
    ];
    for (name, value) in facts {
        if let Some(value) = value {
            shown.metadata.insert(name.to_owned(), value);
        }
    }
    shown
}

fn text_of(instructions: &Instructions) -> String {
    match instructions {
        Instructions::Text(text) => text.clone(),
        Instructions::Parts(parts) => {
            let texts = parts.iter().filter_map(|part| part.at("text").as_str());
            texts.collect::<Vec<_>>().join("\n")
        }
    }
}

impl Entity {
    /// The name for the screen, also when nobody gave one.
    pub(crate) fn shown_name(&self) -> String {
        if let Some(name) = &self.shown.name {
            return name.clone();
        }
        match &self.body {
            EntityBody::Agent(agent) => {
                let info = agent.info();
                let name = info.name.as_deref().filter(|name| !name.is_empty());
                name.unwrap_or(&info.id).to_owned()
            }
            // A workflow without a name has a random one, which says nothing.
            EntityBody::Workflow(workflow) if has_name(workflow) => workflow.name().to_owned(),
            EntityBody::Workflow(workflow) => workflow.start_id().to_owned(),
        }
    }

    /// The facts for the list and for the page of the entity.
    pub(crate) fn info(&self, id: &str, source: EntitySource) -> EntityInfo {
        let shown = &self.shown;
        let mut info = EntityInfo::new(id, self.kind(), self.shown_name());
        info.source = source;
        info.description.clone_from(&shown.description);
        info.metadata.clone_from(&shown.metadata);
        let kind = self.kind().as_str();
        info.metadata.insert("entity_type".to_owned(), kind.into());
        match &self.body {
            EntityBody::Agent(agent) => {
                let described = agent.info().description.as_deref().map(str::to_owned);
                info.description = info.description.or(described);
                info.tools = distinct(agent.tools().iter().map(|tool| tool.name().to_owned()));
                info.instructions.clone_from(&shown.instructions);
                info.model.clone_from(&shown.model);
                info.model_id.clone_from(&shown.model);
                info.chat_client_type.clone_from(&shown.client);
                let providers = &shown.providers;
                info.context_provider = (!providers.is_empty()).then(|| providers.clone());
            }
            EntityBody::Workflow(workflow) => {
                let described = workflow.description().map(str::to_owned);
                info.description = info.description.or(described);
                let executors = workflow.graph().executors().iter();
                info.tools = executors.map(|one| one.id().to_owned()).collect();
                info.executors = Some(info.tools.clone());
            }
        }
        if source == EntitySource::InMemory {
            let reason = "In-memory entities cannot be deployed (no source directory)";
            info.deployment_reason = Some(reason.to_owned());
        }
        info
    }

    /// Adds what only the page of a workflow shows.
    pub(crate) fn add_details(&self, info: &mut EntityInfo) {
        let EntityBody::Workflow(workflow) = &self.body else {
            return;
        };
        let kind = select_input_type(&workflow.input_types());
        info.input_type_name = Some(
            kind.as_ref()
                .map_or_else(|| "string".to_owned(), ToString::to_string),
        );
        let schema = self.input.clone();
        info.input_schema = Some(schema.unwrap_or_else(|| {
            let kind = kind.as_ref();
            kind.map_or_else(|| serde_json::json!({ "type": "string" }), input_schema)
        }));
        info.start_executor_id = Some(workflow.start_id().to_owned());
        info.workflow_dump = Some(workflow.to_json());
    }
}

/// The builder makes a name out of its own and a random part.
fn has_name(workflow: &Workflow) -> bool {
    !workflow.name().is_empty() && !workflow.name().starts_with("WorkflowBuilder-")
}

fn distinct(names: impl Iterator<Item = String>) -> Vec<String> {
    let mut seen = BTreeSet::new();
    names.filter(|name| seen.insert(name.clone())).collect()
}
