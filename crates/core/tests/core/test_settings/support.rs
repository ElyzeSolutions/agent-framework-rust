use std::path::{Path, PathBuf};

use agent_framework_core::types::{Error, ErrorKind};
use agent_framework_core::{Environment, SettingValue, Settings};

/// A whole number or a number with a point.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Number {
    Whole(i64),
    Point(f64),
}

impl SettingValue for Number {
    fn read(text: &str) -> Option<Self> {
        let whole = text.parse().ok().map(Self::Whole);
        whole.or_else(|| text.parse().ok().map(Self::Point))
    }
}

/// One of the given words.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Fast,
    Safe,
}

impl SettingValue for Mode {
    fn read(text: &str) -> Option<Self> {
        match text {
            "fast" => Some(Self::Fast),
            "safe" => Some(Self::Safe),
            _ => None,
        }
    }
}

pub fn from_variables<const N: usize>(prefix: &str, variables: [(&str, &str); N]) -> Settings {
    let environment = variables.into_iter();
    let environment = environment.fold(Environment::empty(), |all, (name, value)| {
        all.with(name, value)
    });
    Settings::new(prefix).with_environment(environment)
}

/// A file that goes away with the test.
pub struct EnvFile(PathBuf);

impl EnvFile {
    pub fn new(text: &str) -> Self {
        use std::sync::atomic::{AtomicU32, Ordering};
        static NUMBER: AtomicU32 = AtomicU32::new(0);
        let number = NUMBER.fetch_add(1, Ordering::Relaxed);
        let name = format!("af-settings-{}-{number}.env", std::process::id());
        let path = std::env::temp_dir().join(name);
        std::fs::write(&path, text).unwrap();
        Self(path)
    }

    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for EnvFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// The error names the setting and the place, and neither it nor its causes hold the value.
pub fn assert_invalid(error: &Error, setting: &str, place: &str, value: &str) {
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    let expected = format!("Invalid value for setting '{setting}' from {place}.");
    assert_eq!(error.message(), expected);
    assert!(std::error::Error::source(error).is_none());
    if !value.is_empty() {
        assert!(!format!("{error} {error:?}").contains(value));
    }
}
