//! Makes a card of an agent or a workflow.

use std::collections::HashSet;

use a2a::{AgentCapabilities, AgentCard, AgentInterface, AgentSkill};
use agent_framework_core::types::Result;
use agent_framework_core::{Agent, AgentInfo};
use agent_framework_skills::{Skill, SkillsSource, SkillsSourceContext};

use super::invalid;
use super::modes::{Modes, TEXT};

/// Makes the card that tells others about an agent.
///
/// The name and the description come from the agent. The address, the version and what the server can do come from the program.
///
/// ```
/// use agent_framework_a2a::CardBuilder;
/// use agent_framework_a2a::protocol::AgentInterface;
/// # use agent_framework_core::{Agent, types::Result};
///
/// # async fn example(agent: impl Agent) -> Result<()> {
/// let card = CardBuilder::new(&agent, "1.0.0")
///     .interface(AgentInterface::new("https://agents.example/guide", "JSONRPC"))
///     .build()
///     .await?;
/// # Ok(())
/// # }
/// ```
#[must_use = "a builder makes nothing before `build`"]
pub struct CardBuilder {
    agent: AgentInfo,
    name: Option<String>,
    description: Option<String>,
    version: String,
    interfaces: Vec<AgentInterface>,
    capabilities: AgentCapabilities,
    skills: Vec<Listed>,
    sources: Vec<Box<dyn SkillsSource>>,
    /// The types that the program named. Without them, what the agent or the workflow says, or why nobody knows them.
    input_modes: Result<Vec<String>>,
    output_modes: Result<Vec<String>>,
}

enum Listed {
    /// A skill of the protocol.
    Whole(Box<AgentSkill>),
    /// The name and the description of a skill of the framework.
    Named(String, String),
}

impl CardBuilder {
    /// Starts a card for this agent. The version is the one of the program.
    pub fn new(agent: &(impl Agent + ?Sized), version: impl Into<String>) -> Self {
        let text = || Ok(vec![TEXT.to_owned()]);
        Self::start(agent.info().clone(), version, text(), text())
    }

    /// Starts a card for this workflow, with its name and its description.
    ///
    /// The modes come from the type that the first executor takes and from the types of the outputs. When the form of a type is not
    /// known, name the modes with [`CardBuilder::input_modes`] and [`CardBuilder::output_modes`], or [`CardBuilder::build`] fails.
    #[cfg(feature = "workflows")]
    pub fn of_workflow(
        workflow: &agent_framework_workflows::Workflow,
        version: impl Into<String>,
    ) -> Self {
        let info = AgentInfo {
            id: workflow.id().into(),
            name: Some(workflow.name().into()),
            description: workflow.description().map(Into::into),
        };
        let input_modes = super::workflow::input_modes(workflow);
        let output_modes = super::workflow::output_modes(workflow);
        Self::start(info, version, input_modes, output_modes)
    }

    fn start(
        agent: AgentInfo,
        version: impl Into<String>,
        input_modes: Result<Vec<String>>,
        output_modes: Result<Vec<String>>,
    ) -> Self {
        Self {
            agent,
            name: None,
            description: None,
            version: version.into(),
            interfaces: Vec::new(),
            capabilities: AgentCapabilities::default(),
            skills: Vec::new(),
            sources: Vec::new(),
            input_modes,
            output_modes,
        }
    }

    /// Another name than the one of the agent.
    pub fn name(mut self, name: impl Into<String>) -> Self {
        self.name = Some(name.into());
        self
    }

    /// Another description than the one of the agent.
    pub fn description(mut self, description: impl Into<String>) -> Self {
        self.description = Some(description.into());
        self
    }

    /// Adds a public address of the server. A caller takes the first one that it understands.
    pub fn interface(mut self, interface: AgentInterface) -> Self {
        self.interfaces.push(interface);
        self
    }

    /// What the server can do. Without this setting the card promises nothing.
    pub fn capabilities(mut self, capabilities: AgentCapabilities) -> Self {
        self.capabilities = capabilities;
        self
    }

    /// Adds a skill of the protocol.
    pub fn skill(mut self, skill: AgentSkill) -> Self {
        self.skills.push(Listed::Whole(Box::new(skill)));
        self
    }

    /// Adds a skill of the framework. Only its name and its description are public.
    pub fn agent_skill(mut self, skill: &dyn Skill) -> Self {
        self.skills.push(named(skill));
        self
    }

    /// Adds all skills of a source, for example [`SkillsProvider::source`](agent_framework_skills::SkillsProvider::source).
    ///
    /// The card is for everybody, so the source is asked without a person and without a session.
    pub fn skills_from(mut self, source: impl SkillsSource + 'static) -> Self {
        self.sources.push(Box::new(source));
        self
    }

    /// The types of parts that the agent takes. Without this setting it is only `text`, and for a workflow what its input says.
    pub fn input_modes<M: Into<String>>(mut self, modes: impl IntoIterator<Item = M>) -> Self {
        self.input_modes = Ok(modes.into_iter().map(Into::into).collect());
        self
    }

    /// The types of parts that the agent gives. Without this setting it is only `text`, and for a workflow what its outputs say.
    pub fn output_modes<M: Into<String>>(mut self, modes: impl IntoIterator<Item = M>) -> Self {
        self.output_modes = Ok(modes.into_iter().map(Into::into).collect());
        self
    }

    /// Makes the card. Of two skills with the same id it keeps the first one.
    ///
    /// # Errors
    ///
    /// The name, the description, the version, the address or a mode is missing, a source of skills failed, or nobody knows the modes of
    /// a workflow.
    pub async fn build(self) -> Result<AgentCard> {
        let requires = |what: &str| invalid(format!("An A2A agent card requires {what}."));
        if self.version.is_empty() {
            return Err(requires("a version"));
        }
        if self.interfaces.is_empty() {
            return Err(requires("at least one supported interface"));
        }
        let (input_modes, output_modes) = (self.input_modes?, self.output_modes?);
        if input_modes.is_empty() || output_modes.is_empty() {
            return Err(requires("at least one input and output mode"));
        }
        let input_modes = Modes::new(input_modes)?;
        let output_modes = Modes::new(output_modes)?;
        let of_agent = |text: &Option<_>| text.as_deref().map(str::to_owned);
        let name = self.name.or_else(|| of_agent(&self.agent.name));
        let name = name.filter(|name| !name.is_empty());
        let name = name.ok_or_else(|| requires("a name"))?;
        let description = self.description;
        let description = description.or_else(|| of_agent(&self.agent.description));
        let description = description.filter(|text| !text.is_empty());
        let description = description.ok_or_else(|| requires("a description"))?;

        let mut listed = self.skills;
        let context = SkillsSourceContext {
            agent: self.agent,
            ..SkillsSourceContext::default()
        };
        for source in &self.sources {
            let found = source.skills(&context).await?;
            listed.extend(found.iter().map(|skill| named(&**skill)));
        }
        let mut ids = HashSet::new();
        let skills = listed.into_iter().map(|one| match one {
            Listed::Whole(skill) => *skill,
            Listed::Named(name, description) => AgentSkill {
                id: name.clone(),
                name: name.clone(),
                description,
                tags: vec![name],
                examples: None,
                input_modes: Some(input_modes.names().to_vec()),
                output_modes: Some(output_modes.names().to_vec()),
                security_requirements: None,
            },
        });
        let skills = skills
            .filter(|skill| ids.insert(skill.id.clone()))
            .collect();
        Ok(AgentCard {
            name,
            description,
            version: self.version,
            supported_interfaces: self.interfaces,
            capabilities: self.capabilities,
            default_input_modes: input_modes.names().to_vec(),
            default_output_modes: output_modes.names().to_vec(),
            skills,
            provider: None,
            documentation_url: None,
            icon_url: None,
            security_schemes: None,
            security_requirements: None,
            signatures: None,
        })
    }
}

fn named(skill: &dyn Skill) -> Listed {
    let frontmatter = skill.frontmatter();
    Listed::Named(
        frontmatter.name().to_owned(),
        frontmatter.description().to_owned(),
    )
}
