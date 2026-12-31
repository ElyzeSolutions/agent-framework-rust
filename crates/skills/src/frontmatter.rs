//! What is known about a skill before it is loaded.

use std::collections::BTreeMap;

use agent_framework_core::types::{Error, ErrorKind, Result};

/// The longest name, in characters.
const MAX_NAME: usize = 64;
/// The longest description, in characters.
const MAX_DESCRIPTION: usize = 1024;
/// The longest text about compatibility, in characters.
const MAX_COMPATIBILITY: usize = 500;

/// The metadata of a skill. The model sees the name and the description of each skill before it loads one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillFrontmatter {
    name: String,
    description: String,
    compatibility: Option<String>,
    /// The license.
    pub license: Option<String>,
    /// The tools that the skill wants to use. It is information only: nothing enforces it.
    pub allowed_tools: Option<String>,
    /// More facts for the program.
    pub metadata: Option<BTreeMap<String, String>>,
}

impl SkillFrontmatter {
    /// The metadata with only a name and a description.
    ///
    /// # Errors
    ///
    /// The name is not made of 1 to 64 small letters, digits and single hyphens, or the description is blank or longer than 1024
    /// characters.
    pub fn new(name: impl Into<String>, description: impl Into<String>) -> Result<Self> {
        let mut frontmatter = Self {
            name: String::new(),
            description: String::new(),
            compatibility: None,
            license: None,
            allowed_tools: None,
            metadata: None,
        };
        frontmatter.set_name(name)?;
        frontmatter.set_description(description)?;
        Ok(frontmatter)
    }

    /// The bytes of all texts.
    #[must_use]
    pub fn held_bytes(&self) -> usize {
        let more = [&self.compatibility, &self.license, &self.allowed_tools];
        let more = more.into_iter().flatten().map(String::len);
        let metadata = self.metadata.iter().flatten();
        let metadata = metadata.map(|(key, value)| key.len() + value.len());
        self.name.len() + self.description.len() + more.chain(metadata).sum::<usize>()
    }

    /// The name. The model loads the skill with it.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// What the skill is for. The model decides with it when to load the skill.
    #[must_use]
    pub fn description(&self) -> &str {
        &self.description
    }

    /// Where the skill works, for example with which models.
    #[must_use]
    pub fn compatibility(&self) -> Option<&str> {
        self.compatibility.as_deref()
    }

    /// Sets the name.
    ///
    /// # Errors
    ///
    /// The name is not made of 1 to 64 small letters, digits and single hyphens. The old name stays.
    pub fn set_name(&mut self, name: impl Into<String>) -> Result<()> {
        let name = name.into();
        if name.trim().is_empty() {
            return Err(invalid("Skill name cannot be empty."));
        }
        if !is_skill_name(&name) {
            return Err(invalid(format!(
                "Invalid skill name '{name}': Must be {MAX_NAME} characters or fewer, using only lowercase letters, numbers, and \
                 hyphens, and must not start or end with a hyphen or contain consecutive hyphens."
            )));
        }
        self.name = name;
        Ok(())
    }

    /// Sets the description.
    ///
    /// # Errors
    ///
    /// The description is blank or longer than 1024 characters. The old one stays.
    pub fn set_description(&mut self, description: impl Into<String>) -> Result<()> {
        let description = description.into();
        if description.trim().is_empty() {
            return Err(invalid("Skill description cannot be empty."));
        }
        if description.chars().count() > MAX_DESCRIPTION {
            return Err(invalid(format!(
                "Skill '{}' has an invalid description: Must be {MAX_DESCRIPTION} characters or fewer.",
                self.name
            )));
        }
        self.description = description;
        Ok(())
    }

    /// Sets where the skill works.
    ///
    /// # Errors
    ///
    /// The text is longer than 500 characters. The old one stays.
    pub fn set_compatibility(&mut self, compatibility: Option<String>) -> Result<()> {
        if compatibility
            .as_ref()
            .is_some_and(|text| text.chars().count() > MAX_COMPATIBILITY)
        {
            return Err(invalid(format!(
                "Skill compatibility must be {MAX_COMPATIBILITY} characters or fewer."
            )));
        }
        self.compatibility = compatibility;
        Ok(())
    }
}

/// The rule for the name of a skill: small ASCII letters, digits, and single hyphens between them.
pub(crate) fn is_skill_name(name: &str) -> bool {
    let is_part = |part: &str| {
        !part.is_empty()
            && part
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit())
    };
    name.len() <= MAX_NAME && name.split('-').all(is_part)
}

/// An error about a value of the program.
pub(crate) fn invalid(text: impl Into<String>) -> Error {
    Error::new(ErrorKind::InvalidValue, text)
}
