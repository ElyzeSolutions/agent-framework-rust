//! The resources and scripts of one skill.

use std::fmt;
use std::sync::Arc;

use agent_framework_core::types::Result;

use crate::frontmatter::{invalid, is_skill_name};
use crate::skill::is_same_name;
use crate::{SkillResource, SkillScript};

/// The resources and scripts of one skill, in the order of the text for the model.
///
/// The model finds a name without regard to case. So two names that differ only by case are refused: the second one could never be
/// found.
#[derive(Clone, Default)]
pub struct SkillMembers {
    resources: Vec<Arc<dyn SkillResource>>,
    scripts: Vec<Arc<dyn SkillScript>>,
    is_strict: bool,
}

impl SkillMembers {
    /// No resources and no scripts. Each name that is not blank is allowed.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// No resources and no scripts. Names must follow the rule for the name of a skill: small letters, digits and single hyphens.
    #[must_use]
    pub fn strict() -> Self {
        Self {
            is_strict: true,
            ..Self::default()
        }
    }

    /// The resources.
    #[must_use]
    pub fn resources(&self) -> &[Arc<dyn SkillResource>] {
        &self.resources
    }

    /// The scripts.
    #[must_use]
    pub fn scripts(&self) -> &[Arc<dyn SkillScript>] {
        &self.scripts
    }

    /// The bytes that the resources hold in memory now.
    #[must_use]
    pub fn held_bytes(&self) -> usize {
        self.resources.iter().map(SkillResource::held_bytes).sum()
    }

    /// Adds a resource.
    ///
    /// # Errors
    ///
    /// The name is wrong, or a resource has it already.
    pub fn add_resource(&mut self, resource: impl SkillResource + 'static) -> Result<()> {
        let known = self.resources.iter().map(SkillResource::name);
        self.check("resource", resource.name(), known)?;
        self.resources.push(Arc::new(resource));
        Ok(())
    }

    /// Adds a script.
    ///
    /// # Errors
    ///
    /// The name is wrong, or a script has it already.
    pub fn add_script(&mut self, script: impl SkillScript + 'static) -> Result<()> {
        let known = self.scripts.iter().map(SkillScript::name);
        self.check("script", script.name(), known)?;
        self.scripts.push(Arc::new(script));
        Ok(())
    }

    /// Finds a resource without regard to case.
    #[must_use]
    pub fn resource(&self, name: &str) -> Option<Arc<dyn SkillResource>> {
        let is_it = |known: &&Arc<dyn SkillResource>| is_same_name(known.name(), name);
        self.resources.iter().find(is_it).cloned()
    }

    /// Finds a script without regard to case.
    #[must_use]
    pub fn script(&self, name: &str) -> Option<Arc<dyn SkillScript>> {
        let is_it = |known: &&Arc<dyn SkillScript>| is_same_name(known.name(), name);
        self.scripts.iter().find(is_it).cloned()
    }

    fn check<'a>(
        &self,
        kind: &str,
        name: &str,
        mut known: impl Iterator<Item = &'a str>,
    ) -> Result<()> {
        if self.is_strict && !is_skill_name(name) {
            return Err(invalid(format!(
                "Invalid {kind} name '{name}': Must be 64 characters or fewer, using only lowercase letters, numbers, and hyphens, \
                 and must not start or end with a hyphen or contain consecutive hyphens."
            )));
        }
        match known.find(|known| is_same_name(known, name)) {
            None => Ok(()),
            Some(known) if known == name => Err(invalid(format!(
                "The skill already has a {kind} named '{name}'."
            ))),
            Some(known) => Err(invalid(format!(
                "The skill has {kind} names that differ only by case: '{known}' and '{name}'."
            ))),
        }
    }
}

impl fmt::Debug for SkillMembers {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let resources: Vec<_> = self.resources.iter().map(SkillResource::name).collect();
        let scripts: Vec<_> = self.scripts.iter().map(SkillScript::name).collect();
        f.debug_struct("SkillMembers")
            .field("resources", &resources)
            .field("scripts", &scripts)
            .finish_non_exhaustive()
    }
}
