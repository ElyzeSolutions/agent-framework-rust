//! `packages/hosting-a2a/tests/hosting_a2a/test_adapters.py`. The cards of workflows wait for the crate of the workflows.

use agent_framework_a2a::protocol::{
    AgentCapabilities, AgentInterface, AgentSkill, Message as WireMessage, Part, Role,
};
use agent_framework_a2a::{CardBuilder, Modes, a2a_from_run, a2a_to_run};
use agent_framework_core::types::{Content, Message, Role as OwnRole};
use agent_framework_core::{Agent, AgentInfo, AgentStream, RunRequest};
use agent_framework_skills::{InlineSkill, SkillFrontmatter, SkillsProvider};

/// An agent that only has a name.
struct Named(AgentInfo);

impl Named {
    fn new(name: Option<&str>, description: Option<&str>) -> Self {
        Self(AgentInfo {
            id: "agent-1".into(),
            name: name.map(Into::into),
            description: description.map(Into::into),
        })
    }

    fn travel() -> Self {
        Self::new(Some("Travel Agent"), Some("Plans trips."))
    }
}

impl Agent for Named {
    fn info(&self) -> &AgentInfo {
        &self.0
    }

    fn respond(&self, _: RunRequest) -> AgentStream {
        unreachable!("a card does not run the agent")
    }
}

fn interface() -> AgentInterface {
    AgentInterface::new("https://example.com/a2a", "JSONRPC")
}

fn card(agent: &Named) -> CardBuilder {
    CardBuilder::new(agent, "1.0.0").interface(interface())
}

#[tokio::test]
async fn test_agent_card_infers_metadata_and_keeps_a2a_policy_explicit() {
    let skill = AgentSkill {
        id: "plan_trip".to_owned(),
        name: "Plan trip".to_owned(),
        description: "Plan a trip.".to_owned(),
        tags: vec!["travel".to_owned()],
        examples: Some(vec!["Plan a weekend in Paris.".to_owned()]),
        input_modes: None,
        output_modes: None,
        security_requirements: None,
    };
    let capabilities = AgentCapabilities {
        streaming: Some(true),
        ..AgentCapabilities::default()
    };
    let builder = card(&Named::travel()).skill(skill.clone());
    let card = builder.capabilities(capabilities).build().await.unwrap();

    assert_eq!(card.name, "Travel Agent");
    assert_eq!(card.description, "Plans trips.");
    assert_eq!(card.default_input_modes, ["text"]);
    assert_eq!(card.default_output_modes, ["text"]);
    assert_eq!(card.capabilities.streaming, Some(true));
    assert_eq!(card.supported_interfaces, [interface()]);
    assert_eq!(card.skills, [skill]);

    let modes = Modes::new(card.default_input_modes).unwrap();
    let hello = WireMessage::new(Role::User, vec![Part::text("hello")]);
    let run = a2a_to_run(&hello, Some(&modes)).unwrap();
    assert_eq!(run.input[0].text(), "hello");
    let answer = Message::new(OwnRole::ASSISTANT, vec![Content::text("hello")]);
    let parts = a2a_from_run(&answer, Some(&modes)).unwrap();
    assert_eq!(parts, [Part::text("hello")]);

    let sound = Part::raw(b"audio".to_vec()).with_media_type("audio/wav");
    let sound = WireMessage::new(Role::User, vec![sound]);
    let error = a2a_to_run(&sound, Some(&modes)).err().unwrap();
    assert!(error.message().contains("audio/wav"), "{error}");
    assert_eq!(a2a_to_run(&sound, None).unwrap().input.len(), 1);
}

#[tokio::test]
async fn test_agent_card_requires_public_metadata_and_interface() {
    let agent = Named::new(None, None);
    let builders = [
        (CardBuilder::new(&agent, "1.0.0"), "supported interface"),
        (card(&agent).input_modes([""]), "non-empty strings"),
        (card(&agent), "requires a name"),
        (card(&agent).name("Guide"), "requires a description"),
    ];
    for (builder, expected) in builders {
        let error = builder.build().await.unwrap_err();
        assert!(error.message().contains(expected), "{error}");
    }
}

/// In Rust the program names the source of the skills, so nothing goes public by itself.
#[tokio::test]
async fn test_agent_card_infers_agent_framework_skills_and_can_disable_inference() {
    let frontmatter = SkillFrontmatter::new("plan-trip", "Plan a trip.").unwrap();
    let skill = InlineSkill::new(frontmatter, "Help the user plan a trip.");
    let agent = Named::travel();
    let explicit = card(&agent).agent_skill(&skill).build().await.unwrap();
    let provider = SkillsProvider::new([skill]);
    let inferred = card(&agent)
        .skills_from(provider.source())
        .build()
        .await
        .unwrap();
    let without = card(&agent).build().await.unwrap();

    assert_eq!(inferred.skills[0].id, "plan-trip");
    assert_eq!(inferred.skills[0].description, "Plan a trip.");
    assert_eq!(
        inferred.skills[0].input_modes,
        Some(vec!["text".to_owned()])
    );
    assert_eq!(explicit.skills, inferred.skills);
    assert_eq!(without.skills.len(), 0);
}
