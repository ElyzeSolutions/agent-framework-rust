//! The contract of a skill.

use std::sync::Arc;

use agent_framework_core::types::{Content, Result};
use agent_framework_core::{BoxFuture, ToolContext};

use crate::{SkillFrontmatter, SkillResource, SkillScript};

/// Knowledge for one kind of task: instructions, and resources and scripts that go with them.
///
/// The model first sees only the name and the description. It loads the text when a task needs it.
///
/// [`InlineSkill`](crate::InlineSkill) is a skill in code. Implement the trait for a skill with data of its own;
/// [`SkillMembers`](crate::SkillMembers) holds its resources and scripts.
pub trait Skill: Send + Sync {
    /// The name, the description and other facts.
    fn frontmatter(&self) -> &SkillFrontmatter;

    /// The text for the model. It names the resources and the scripts, see [`skill_text`](crate::skill_text).
    fn content(&self) -> BoxFuture<'_, Result<Arc<str>>>;

    /// The text as the model gets it. A skill that knows more about its text, for example who may read it, writes this into the
    /// properties of the content. `context` is the call that wants the text. `None`: the program puts it into a run itself.
    fn instructions<'a>(
        &'a self,
        context: Option<&'a ToolContext>,
    ) -> BoxFuture<'a, Result<Content>> {
        let _ = context;
        Box::pin(async { Ok(Content::text(self.content().await?.as_ref())) })
    }

    /// Finds a resource without regard to case.
    fn resource<'a>(
        &'a self,
        name: &'a str,
    ) -> BoxFuture<'a, Result<Option<Arc<dyn SkillResource>>>> {
        let _ = name;
        Box::pin(std::future::ready(Ok(None)))
    }

    /// Finds a script without regard to case.
    fn script<'a>(&'a self, name: &'a str) -> BoxFuture<'a, Result<Option<Arc<dyn SkillScript>>>> {
        let _ = name;
        Box::pin(std::future::ready(Ok(None)))
    }

    /// The bytes that the skill holds in memory now. A cache counts them for its limit. A skill with texts of its own adds them; the default
    /// is only the metadata.
    fn held_bytes(&self) -> usize {
        self.frontmatter().held_bytes()
    }

    /// The skill as a skill of a folder. A script in a file runs only for such a skill. A skill around another one passes the call on.
    #[cfg(feature = "files")]
    fn as_file_skill(&self) -> Option<&crate::FileSkill> {
        None
    }
}

#[deny(clippy::missing_trait_methods)]
impl<T: Skill + ?Sized> Skill for Arc<T> {
    fn frontmatter(&self) -> &SkillFrontmatter {
        (**self).frontmatter()
    }

    fn content(&self) -> BoxFuture<'_, Result<Arc<str>>> {
        (**self).content()
    }

    fn instructions<'a>(
        &'a self,
        context: Option<&'a ToolContext>,
    ) -> BoxFuture<'a, Result<Content>> {
        (**self).instructions(context)
    }

    fn resource<'a>(
        &'a self,
        name: &'a str,
    ) -> BoxFuture<'a, Result<Option<Arc<dyn SkillResource>>>> {
        (**self).resource(name)
    }

    fn script<'a>(&'a self, name: &'a str) -> BoxFuture<'a, Result<Option<Arc<dyn SkillScript>>>> {
        (**self).script(name)
    }

    fn held_bytes(&self) -> usize {
        (**self).held_bytes()
    }

    #[cfg(feature = "files")]
    fn as_file_skill(&self) -> Option<&crate::FileSkill> {
        (**self).as_file_skill()
    }
}

/// How the model finds a name: without regard to case. Only simple small letters, so `ß` and `ss` stay different.
pub(crate) fn is_same_name(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}
