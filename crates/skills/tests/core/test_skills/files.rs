//! Skills in folders with a `SKILL.md`.

mod discovery;
mod head;
mod links;
mod names;
mod provider;
mod scripts;
mod skill;

use std::fs;
use std::path::{Path, PathBuf};

use agent_framework_skills::{
    FileSkill, FileSkillsSource, Skill, SkillResource, SkillScript, SkillsSource,
};

use super::support::asks;
use crate::logs::logs_of;

/// A folder for one test. It goes away with the test.
pub struct Disk(tempfile::TempDir);

impl Disk {
    pub fn new() -> Self {
        Self(tempfile::tempdir().unwrap())
    }

    pub fn path(&self) -> &Path {
        self.0.path()
    }

    pub fn at(&self, path: &str) -> PathBuf {
        self.path().join(path)
    }

    /// Writes a file and the folders above it.
    pub fn write(&self, path: &str, text: &str) -> PathBuf {
        let path = self.at(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, text).unwrap();
        path
    }

    /// Writes a `SKILL.md` that is correct, when the folder has the name of the skill.
    pub fn skill(&self, folder: &str) -> PathBuf {
        self.skill_with(folder, "A test skill.", "# Instructions\nDo the thing.")
    }

    pub fn skill_with(&self, folder: &str, description: &str, body: &str) -> PathBuf {
        let name = folder.rsplit('/').next().unwrap();
        let text = format!("---\nname: {name}\ndescription: {description}\n---\n{body}");
        self.write(&format!("{folder}/SKILL.md"), &text)
            .parent()
            .unwrap()
            .to_owned()
    }

    /// The source of this folder.
    pub fn source(&self) -> FileSkillsSource {
        FileSkillsSource::new([self.path()])
    }

    /// The skills of this folder.
    pub async fn load(&self) -> Vec<FileSkill> {
        load(&self.source()).await
    }

    /// The one skill of this folder.
    pub async fn load_one(&self) -> FileSkill {
        one(self.load().await)
    }
}

/// An absolute path on each system: `/skills` alone has no drive on Windows.
pub fn absolute(path: &str) -> String {
    let drive = if cfg!(windows) { "C:" } else { "" };
    format!("{drive}{path}")
}

pub async fn load(source: &FileSkillsSource) -> Vec<FileSkill> {
    let skills = source.skills(&asks("test-agent")).await.unwrap();
    let skills = skills.iter();
    skills
        .map(|skill| skill.as_file_skill().unwrap().clone())
        .collect()
}

/// The skills of this folder and the lines in the log.
pub fn load_with_logs(source: &FileSkillsSource) -> (Vec<FileSkill>, Vec<String>) {
    let runtime = tokio::runtime::Builder::new_current_thread();
    let runtime = { runtime }.build().unwrap();
    let (skills, mut logs) = logs_of(|| runtime.block_on(load(source)));
    logs.retain(|line| !line.starts_with("DEBUG") && !line.starts_with("TRACE"));
    (skills, logs)
}

pub fn one(skills: Vec<FileSkill>) -> FileSkill {
    let [skill] = <[_; 1]>::try_from(skills).unwrap();
    skill
}

pub fn skill_names(skills: &[FileSkill]) -> Vec<&str> {
    let names = skills.iter().map(|skill| skill.frontmatter().name());
    names.collect()
}

pub fn documents(skill: &FileSkill) -> Vec<&str> {
    let resources = skill.members().resources().iter();
    resources.map(SkillResource::name).collect()
}

pub fn scripts(skill: &FileSkill) -> Vec<&str> {
    let scripts = skill.members().scripts().iter();
    scripts.map(SkillScript::name).collect()
}
