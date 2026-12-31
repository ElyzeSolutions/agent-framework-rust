//! A computer with the files and variables of a test.

use std::collections::BTreeSet;

use agent_framework_tools::shell::parts::{Host, Variables};

/// It never looks at the real files, so a program that is installed here changes nothing.
#[derive(Debug, Clone, Default)]
pub struct FakeHost {
    pub windows: bool,
    pub variables: Variables,
    pub files: BTreeSet<String>,
}

impl FakeHost {
    pub fn windows(path: &str, files: &[&str]) -> Self {
        Self::posix(files).with("PATH", path).on_windows()
    }

    pub fn posix(files: &[&str]) -> Self {
        Self {
            files: files.iter().map(|&file| file.to_owned()).collect(),
            ..Self::default()
        }
    }

    pub fn with(mut self, name: &str, value: &str) -> Self {
        self.variables.insert(name.into(), value.into());
        self
    }

    fn on_windows(mut self) -> Self {
        self.windows = true;
        self
    }
}

impl Host for FakeHost {
    fn is_windows(&self) -> bool {
        self.windows
    }

    fn variables(&self) -> Variables {
        self.variables.clone()
    }

    fn is_file(&self, path: &str) -> bool {
        self.files.contains(path)
    }

    fn is_program(&self, path: &str) -> bool {
        self.files.contains(path)
    }
}

pub fn variables(pairs: &[(&str, &str)]) -> Variables {
    let pairs = pairs.iter();
    pairs
        .map(|(name, value)| (name.into(), value.into()))
        .collect()
}

pub fn strings(texts: &[&str]) -> Vec<String> {
    texts.iter().map(|&text| text.to_owned()).collect()
}
