//! A skill in code.

use std::sync::{Arc, OnceLock};

use agent_framework_core::BoxFuture;
use agent_framework_core::types::Result;

use crate::{
    ArgumentParser, InlineSkillScript, Skill, SkillFrontmatter, SkillMembers, SkillResource,
    SkillScript, skill_text,
};

/// A skill that the program writes in code.
///
/// ```
/// use agent_framework_skills::{InlineSkill, InlineSkillResource, SkillFrontmatter};
///
/// let skill = InlineSkill::new(
///     SkillFrontmatter::new("unit-converter", "Converts miles and kilometers.")?,
///     "Read `rates`, then multiply.",
/// )
/// .with_resource(InlineSkillResource::text("rates", "1 mile = 1.609 km")?)?;
/// # Ok::<(), agent_framework_core::types::Error>(())
/// ```
#[derive(Debug, Clone)]
pub struct InlineSkill {
    frontmatter: SkillFrontmatter,
    instructions: String,
    members: SkillMembers,
    parser: Option<ArgumentParser>,
    text: OnceLock<Arc<str>>,
}

impl InlineSkill {
    /// A skill with only instructions.
    pub fn new(frontmatter: SkillFrontmatter, instructions: impl Into<String>) -> Self {
        Self {
            frontmatter,
            instructions: instructions.into(),
            members: SkillMembers::new(),
            parser: None,
            text: OnceLock::new(),
        }
    }

    /// Sets the parser for each script that [`define_script`](Self::define_script) adds from now on.
    #[must_use]
    pub fn with_argument_parser(mut self, parser: ArgumentParser) -> Self {
        self.parser = Some(parser);
        self
    }

    /// Adds a resource.
    ///
    /// # Errors
    ///
    /// A resource has this name already.
    pub fn with_resource(mut self, resource: impl SkillResource + 'static) -> Result<Self> {
        self.add_resource(resource)?;
        Ok(self)
    }

    /// Adds a script as it is.
    ///
    /// # Errors
    ///
    /// A script has this name already.
    pub fn with_script(mut self, script: impl SkillScript + 'static) -> Result<Self> {
        self.add_script(script)?;
        Ok(self)
    }

    /// Adds a resource. After the first load, the model can still read it by its name, but the text does not name it.
    ///
    /// # Errors
    ///
    /// A resource has this name already.
    pub fn add_resource(&mut self, resource: impl SkillResource + 'static) -> Result<()> {
        self.members.add_resource(resource)
    }

    /// Adds a script as it is. After the first load, the model can still run it by its name, but the text does not name it.
    ///
    /// # Errors
    ///
    /// A script has this name already.
    pub fn add_script(&mut self, script: impl SkillScript + 'static) -> Result<()> {
        self.members.add_script(script)
    }

    /// Adds a script that belongs to this skill only. Without an argument parser of its own it gets the one of the skill.
    ///
    /// # Errors
    ///
    /// A script has this name already.
    pub fn define_script(&mut self, script: InlineSkillScript) -> Result<()> {
        self.add_script(script.or_parser(self.parser.as_ref()))
    }

    /// The instructions.
    #[must_use]
    pub fn instructions(&self) -> &str {
        &self.instructions
    }

    /// The resources and scripts.
    #[must_use]
    pub fn members(&self) -> &SkillMembers {
        &self.members
    }
}

impl Skill for InlineSkill {
    fn frontmatter(&self) -> &SkillFrontmatter {
        &self.frontmatter
    }

    fn content(&self) -> BoxFuture<'_, Result<Arc<str>>> {
        let text = self.text.get_or_init(|| {
            skill_text(&self.frontmatter, &self.instructions, &self.members).into()
        });
        Box::pin(std::future::ready(Ok(Arc::clone(text))))
    }

    fn resource<'a>(
        &'a self,
        name: &'a str,
    ) -> BoxFuture<'a, Result<Option<Arc<dyn SkillResource>>>> {
        Box::pin(std::future::ready(Ok(self.members.resource(name))))
    }

    fn script<'a>(&'a self, name: &'a str) -> BoxFuture<'a, Result<Option<Arc<dyn SkillScript>>>> {
        Box::pin(std::future::ready(Ok(self.members.script(name))))
    }

    fn held_bytes(&self) -> usize {
        let text = self.text.get().map_or(0, |text| text.len());
        let own = self.frontmatter.held_bytes() + self.instructions.len();
        own + self.members.held_bytes() + text
    }
}

impl From<InlineSkill> for Arc<dyn Skill> {
    fn from(skill: InlineSkill) -> Self {
        Arc::new(skill)
    }
}
