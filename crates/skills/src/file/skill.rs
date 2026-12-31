//! A skill in a folder.

use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use agent_framework_core::BoxFuture;
use agent_framework_core::types::Result;

use crate::text::members_text;
use crate::{Skill, SkillFrontmatter, SkillMembers, SkillResource, SkillScript};

/// A skill in a folder with a `SKILL.md`. [`FileSkillsSource`](crate::FileSkillsSource) finds them.
///
/// The model gets the whole `SKILL.md`, and after it the lists of the documents and the scripts. A clone is cheap.
#[derive(Clone)]
pub struct FileSkill(Arc<Parts>);

struct Parts {
    frontmatter: SkillFrontmatter,
    path: PathBuf,
    members: SkillMembers,
    content: Arc<str>,
}

impl FileSkill {
    /// A skill of a folder that the program read itself. `document` is the whole text of the `SKILL.md`.
    pub fn new(
        frontmatter: SkillFrontmatter,
        document: &str,
        path: impl Into<PathBuf>,
        members: SkillMembers,
    ) -> Self {
        let content = format!("{document}\n\n{}", members_text(&members));
        Self(Arc::new(Parts {
            frontmatter,
            path: path.into(),
            members,
            content: content.into(),
        }))
    }

    /// The folder of the skill.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.0.path
    }

    /// The documents and the scripts.
    #[must_use]
    pub fn members(&self) -> &SkillMembers {
        &self.0.members
    }
}

impl Skill for FileSkill {
    fn frontmatter(&self) -> &SkillFrontmatter {
        &self.0.frontmatter
    }

    fn content(&self) -> BoxFuture<'_, Result<Arc<str>>> {
        Box::pin(std::future::ready(Ok(Arc::clone(&self.0.content))))
    }

    fn resource<'a>(
        &'a self,
        name: &'a str,
    ) -> BoxFuture<'a, Result<Option<Arc<dyn SkillResource>>>> {
        let members = self.members();
        let found = members.resource(name);
        let found = found.or_else(|| members.resource(&usual_name(name)));
        Box::pin(std::future::ready(Ok(found)))
    }

    fn script<'a>(&'a self, name: &'a str) -> BoxFuture<'a, Result<Option<Arc<dyn SkillScript>>>> {
        let members = self.members();
        let found = members.script(name);
        let found = found.or_else(|| members.script(&usual_name(name)));
        Box::pin(std::future::ready(Ok(found)))
    }

    fn held_bytes(&self) -> usize {
        let Parts {
            frontmatter,
            path,
            members,
            content,
        } = &*self.0;
        let own = frontmatter.held_bytes() + path.as_os_str().len() + content.len();
        own + members.held_bytes()
    }

    fn as_file_skill(&self) -> Option<&FileSkill> {
        Some(self)
    }
}

/// `./refs\guide.md` is `refs/guide.md` in the list.
fn usual_name(name: &str) -> String {
    let parts = name.split(['/', '\\']);
    let parts = parts.filter(|part| !matches!(*part, "" | "."));
    parts.collect::<Vec<_>>().join("/")
}

impl fmt::Debug for FileSkill {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "FileSkill({})", self.path().display())
    }
}
