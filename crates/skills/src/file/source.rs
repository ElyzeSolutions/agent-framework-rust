//! Skills from folders.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use agent_framework_core::BoxFuture;
use agent_framework_core::telemetry::{features, mark_feature_used};
use agent_framework_core::types::Result;
use tracing::{debug, error, warn};

use super::access::{Folder, read_text};
use super::resource::FileSkillResource;
use super::{FileSkill, FileSkillScript, SkillScriptRunner, blocking, scan};
use crate::frontmatter::invalid;
use crate::{Skill, SkillFrontmatter, SkillMembers, SkillsSource, SkillsSourceContext};

/// Gets the name of the skill and the path of the file in the skill.
type Filter = dyn Fn(&str, &str) -> bool + Send + Sync;

/// Finds skills in folders.
///
/// A skill is a folder with a `SKILL.md`, at most two levels below one of the paths. The folder has the name of the skill. All other files
/// with the right ending are documents or scripts of the skill. The source reads the disk each time somebody asks, so put a
/// [`CachingSkillsSource`](crate::CachingSkillsSource) around it, or use
/// [`SkillsProvider::from_files`](crate::SkillsProvider::from_files).
///
/// A wrong skill is left out with a line in the log. The others stay.
///
/// Nothing below a path can lead out of it: links are left out, and each file is checked again when it is read or run. The path itself may
/// be a link, because the program chose it.
#[derive(Clone)]
pub struct FileSkillsSource(Arc<Settings>);

#[derive(Clone)]
struct Settings {
    paths: Vec<PathBuf>,
    resource_endings: Vec<String>,
    script_endings: Vec<String>,
    depth: usize,
    resource_filter: Option<Arc<Filter>>,
    script_filter: Option<Arc<Filter>>,
    runner: Option<Arc<dyn SkillScriptRunner>>,
}

impl FileSkillsSource {
    /// The endings of documents, when the program sets no other ones.
    pub const RESOURCE_EXTENSIONS: [&str; 7] =
        [".md", ".json", ".yaml", ".yml", ".csv", ".xml", ".txt"];
    /// The endings of scripts, when the program sets no other ones.
    pub const SCRIPT_EXTENSIONS: [&str; 1] = [".py"];
    /// How many levels of folders of a skill have files, when the program sets no other number.
    pub const SEARCH_DEPTH: usize = 2;

    /// Finds the skills below these paths. When two skills have the same name, the first path wins. A path that does not exist is left
    /// out.
    pub fn new(paths: impl IntoIterator<Item = impl Into<PathBuf>>) -> Self {
        Self(Arc::new(Settings {
            paths: paths.into_iter().map(Into::into).collect(),
            resource_endings: endings(Self::RESOURCE_EXTENSIONS),
            script_endings: endings(Self::SCRIPT_EXTENSIONS),
            depth: Self::SEARCH_DEPTH,
            resource_filter: None,
            script_filter: None,
            runner: None,
        }))
    }

    /// Sets who runs the scripts. Without a runner the model sees the scripts and gets an error when it runs one.
    #[must_use]
    pub fn with_script_runner(self, runner: impl SkillScriptRunner + 'static) -> Self {
        self.with(|settings| settings.runner = Some(Arc::new(runner)))
    }

    /// Sets the endings of documents, for example `.md`. An empty list means no documents.
    #[must_use]
    pub fn with_resource_extensions(
        self,
        extensions: impl IntoIterator<Item = impl AsRef<str>>,
    ) -> Self {
        self.with(|settings| settings.resource_endings = endings(extensions))
    }

    /// Sets the endings of scripts, for example `.py`. An empty list means no scripts.
    #[must_use]
    pub fn with_script_extensions(
        self,
        extensions: impl IntoIterator<Item = impl AsRef<str>>,
    ) -> Self {
        self.with(|settings| settings.script_endings = endings(extensions))
    }

    /// Sets how many levels of folders of a skill have files. 1 is only the folder of the skill itself.
    ///
    /// # Errors
    ///
    /// The number is 0.
    pub fn with_search_depth(self, depth: usize) -> Result<Self> {
        if depth == 0 {
            return Err(invalid("search_depth must be >= 1, got 0"));
        }
        Ok(self.with(|settings| settings.depth = depth))
    }

    /// Keeps only the documents for which this says yes. It gets the name of the skill and the path in the skill, for example
    /// `references/FAQ.md`.
    #[must_use]
    pub fn with_resource_filter(
        self,
        keep: impl Fn(&str, &str) -> bool + Send + Sync + 'static,
    ) -> Self {
        self.with(|settings| settings.resource_filter = Some(Arc::new(keep)))
    }

    /// Keeps only the scripts for which this says yes. It gets the name of the skill and the path in the skill.
    #[must_use]
    pub fn with_script_filter(
        self,
        keep: impl Fn(&str, &str) -> bool + Send + Sync + 'static,
    ) -> Self {
        self.with(|settings| settings.script_filter = Some(Arc::new(keep)))
    }

    fn with(mut self, change: impl FnOnce(&mut Settings)) -> Self {
        change(Arc::make_mut(&mut self.0));
        self
    }
}

/// Endings in small letters, with a point.
fn endings(extensions: impl IntoIterator<Item = impl AsRef<str>>) -> Vec<String> {
    let ending = |text: &str| format!(".{}", text.trim_start_matches('.').to_lowercase());
    let extensions = extensions.into_iter();
    extensions.map(|text| ending(text.as_ref())).collect()
}

impl SkillsSource for FileSkillsSource {
    fn skills<'a>(
        &'a self,
        _: &'a SkillsSourceContext,
    ) -> BoxFuture<'a, Result<Vec<Arc<dyn Skill>>>> {
        mark_feature_used(features::FILE_SKILLS_SOURCE);
        let settings = Arc::clone(&self.0);
        Box::pin(blocking(move || Ok(settings.load())))
    }
}

impl Settings {
    fn load(&self) -> Vec<Arc<dyn Skill>> {
        let mut skills: Vec<FileSkill> = Vec::new();
        for folder in self
            .paths
            .iter()
            .filter_map(|path| root(path))
            .flat_map(scan::skill_folders)
        {
            let skill = match self.load_skill(&folder) {
                Ok(skill) => skill,
                Err(error) => {
                    // Safe in a log: `message` names a file of the program and the rule that it breaks.
                    error!("Skipping a skill: {}", error.message());
                    continue;
                }
            };
            let name = skill.frontmatter().name();
            if skills
                .iter()
                .any(|known| known.frontmatter().name() == name)
            {
                // Safe in a log: `folder` is a folder of the program.
                warn!(
                    "Duplicate skill name '{name}': skill from '{}' skipped in favor of existing skill",
                    folder.path().display()
                );
                continue;
            }
            skills.push(skill);
        }
        debug!("Loaded {} skills from files", skills.len());
        skills
            .into_iter()
            .map(|skill| Arc::new(skill) as _)
            .collect()
    }

    fn load_skill(&self, folder: &Folder) -> Result<FileSkill> {
        let path = folder.path().join(scan::SKILL_FILE);
        let place = path.display().to_string();
        let file = folder.open(&path, "Skill", scan::SKILL_FILE)?;
        let document = read_text(file, "Skill", &place)?;
        let frontmatter = SkillFrontmatter::from_document(&document, &place)?;
        let name = frontmatter.name();
        let folder_name = folder.path().file_name().unwrap_or_default();
        if folder_name != name {
            return Err(invalid(format!(
                "SKILL.md at '{place}' has frontmatter name '{name}' that does not match the directory name '{}'",
                folder_name.display()
            )));
        }
        let members = self.members(folder, name).map_err(|error| {
            let text = error.message();
            invalid(format!("Skill '{name}' at '{place}': {text}"))
        })?;
        Ok(FileSkill::new(
            frontmatter,
            &document,
            folder.path(),
            members,
        ))
    }

    fn members(&self, folder: &Folder, skill: &str) -> Result<SkillMembers> {
        let is_kept = |file: &str, filter: &Option<Arc<Filter>>| {
            filter.as_ref().is_none_or(|keep| keep(skill, file))
        };
        let mut members = SkillMembers::new();
        for file in scan::files(folder, self.depth) {
            let path = folder.path().join(&file);
            let ending = ending_of(&file);
            let has_one_of = |endings: &[String]| {
                ending
                    .as_ref()
                    .is_some_and(|ending| endings.contains(ending))
            };
            let is_script = has_one_of(&self.script_endings);
            let is_resource = has_one_of(&self.resource_endings);
            if !is_script && !is_resource {
                // Safe in a log: `path` and `skill` are names of files that the program chose, and `unwrap_or` gives the end of the name.
                debug!(
                    "Skipping file '{}' in skill '{skill}': extension '{}' is not in the allowed list",
                    path.display(),
                    ending.as_deref().unwrap_or("(none)")
                );
                continue;
            }
            if is_script && is_kept(&file, &self.script_filter) {
                let script = FileSkillScript::new(file.as_str(), path.as_path())?;
                members.add_script(script.inside(folder.clone()).run_by(self.runner.clone()))?;
            }
            if is_resource && is_kept(&file, &self.resource_filter) {
                members.add_resource(FileSkillResource {
                    folder: folder.clone(),
                    path,
                    name: file,
                })?;
            }
        }
        Ok(members)
    }
}

/// The ending of a file in small letters, with its point.
fn ending_of(file: &str) -> Option<String> {
    let extension = Path::new(file).extension()?.to_str()?;
    Some(format!(".{}", extension.to_lowercase()))
}

/// The start of the search. None: there is no such folder.
fn root(path: &Path) -> Option<Folder> {
    if path.to_str().is_some_and(|path| path.trim().is_empty()) || !path.is_dir() {
        return None;
    }
    std::path::absolute(path).ok().map(Folder::root)
}
