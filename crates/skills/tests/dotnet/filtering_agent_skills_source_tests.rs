//! `FilteringAgentSkillsSourceTests`: a filter does not change the order.

use agent_framework_skills::{
    FilteringSkillsSource, InMemorySkillsSource, Skill, SkillsSource, SkillsSourceContext,
};

use crate::support::skill;

#[tokio::test]
async fn get_skills_async_preserves_order_async() {
    let inner = InMemorySkillsSource::new(["gamma", "beta", "alpha", "delta"].map(skill));
    let source = FilteringSkillsSource::new(inner, |skill: &dyn Skill, _: &SkillsSourceContext| {
        ["alpha", "gamma"].contains(&skill.frontmatter().name())
    });
    let skills = source.skills(&SkillsSourceContext::default()).await;
    let skills = skills.unwrap();
    let names: Vec<_> = skills
        .iter()
        .map(|skill| skill.frontmatter().name())
        .collect();
    assert_eq!(names, ["gamma", "alpha"]);
}
