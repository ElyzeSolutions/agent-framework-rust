//! A folder with skills for one test.

use std::fs;
use std::path::{Path, PathBuf};

use agent_framework_skills::{
    FileSkill, FileSkillsSource, Skill, SkillResource, SkillsSource, SkillsSourceContext,
};

use crate::logs::logs_of;

/// It goes away with the test.
pub struct Disk(tempfile::TempDir);

impl Disk {
    pub fn new() -> Self {
        Self(tempfile::tempdir().unwrap())
    }

    pub fn at(&self, path: &str) -> PathBuf {
        self.0.path().join(path)
    }

    /// Writes a file and the folders above it.
    pub fn write(&self, path: &str, text: &str) -> PathBuf {
        let path = self.at(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, text).unwrap();
        path
    }

    /// Writes a correct skill into the folder with its name.
    pub fn skill(&self, name: &str) {
        let text = format!("---\nname: {name}\ndescription: A skill\n---\nBody.");
        self.write(&format!("{name}/SKILL.md"), &text);
    }

    pub fn source(&self) -> FileSkillsSource {
        FileSkillsSource::new([self.0.path()])
    }

    pub async fn load(&self) -> Vec<FileSkill> {
        load(&self.source()).await
    }

    /// The skills and the lines of the log. The level is the first word of a line.
    pub fn load_with_logs(&self) -> (Vec<FileSkill>, Vec<String>) {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        logs_of(|| runtime.block_on(self.load()))
    }

    /// Loads a disk without a correct skill. Gives the one error in the log.
    pub fn refused(&self) -> String {
        let (skills, logs) = self.load_with_logs();
        assert!(skills.is_empty());
        let is_error = |line: &String| line.starts_with("ERROR");
        let mut errors = logs.into_iter().filter(is_error);
        let error = errors.next().unwrap();
        assert_eq!(errors.next(), None);
        error
    }
}

pub async fn load(source: &FileSkillsSource) -> Vec<FileSkill> {
    let skills = source.skills(&SkillsSourceContext::default()).await;
    let skills = skills.unwrap();
    let skills = skills.iter().map(|skill| skill.as_file_skill().unwrap());
    skills.cloned().collect()
}

pub fn one(skills: Vec<FileSkill>) -> FileSkill {
    let [skill] = <[_; 1]>::try_from(skills).unwrap();
    skill
}

pub fn names(skills: &[FileSkill]) -> Vec<&str> {
    let names = skills.iter().map(|skill| skill.frontmatter().name());
    names.collect()
}

pub fn resources(skill: &FileSkill) -> Vec<&str> {
    let resources = skill.members().resources().iter();
    resources.map(SkillResource::name).collect()
}

/// The path as it is in a text of the log.
pub fn shown(path: &Path) -> String {
    path.display().to_string()
}
