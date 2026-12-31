//! What a developer says for a deployment.
//!
//! The values become arguments of the program `az`, so each one has a narrow form and none can look like an option.

use std::collections::BTreeSet;

use agent_framework_core::types::{Error, ErrorKind, JsonMap, Result};
use serde_json::Value;

use crate::server::Mode;

/// The place of a new Azure Container App.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct DeploymentConfig {
    /// The entity that goes to the cloud.
    pub entity_id: String,
    /// The resource group.
    pub resource_group: String,
    /// The name of the app.
    pub app_name: String,
    /// The region, when the resource group has no environment for apps yet.
    pub region: String,
    /// Who sees the screen in the cloud. The default is a user.
    pub mode: Mode,
    /// The variables that the definition reads as `=Env.NAME`. The server in the cloud lets it read them.
    pub variables: Vec<String>,
    /// More variables that the app needs, for example the key of a model.
    pub settings: Vec<String>,
}

fn wrong(text: &str) -> Error {
    Error::new(ErrorKind::InvalidValue, text)
}

fn need(is_right: bool, text: &str) -> Result<()> {
    if is_right { Ok(()) } else { Err(wrong(text)) }
}

fn is_lower(byte: u8) -> bool {
    byte.is_ascii_lowercase() || byte.is_ascii_digit()
}

impl DeploymentConfig {
    /// A deployment to `eastus` with the screen for a user.
    ///
    /// # Errors
    ///
    /// Azure does not know such a name.
    pub fn new(
        entity_id: impl Into<String>,
        resource_group: impl Into<String>,
        app_name: impl Into<String>,
    ) -> Result<Self> {
        let config = Self {
            entity_id: entity_id.into(),
            resource_group: resource_group.into(),
            app_name: app_name.into(),
            region: "eastus".to_owned(),
            mode: Mode::User,
            variables: Vec::new(),
            settings: Vec::new(),
        };
        config.check()?;
        Ok(config)
    }

    /// Reads the body of a request.
    pub(crate) fn from_json(body: &JsonMap, entity_id: Option<&str>) -> Result<Self> {
        let text = |name: &str| match body.get(name) {
            Some(Value::String(text)) => Ok(Some(text.clone())),
            None | Some(Value::Null) => Ok(None),
            Some(_) => Err(wrong(&format!("{name} must be a text"))),
        };
        let needed = |name: &str| text(name)?.ok_or_else(|| wrong(&format!("{name} is required")));
        let entity_id = match entity_id {
            Some(id) => id.to_owned(),
            None => needed("entity_id")?,
        };
        let config = Self {
            entity_id,
            resource_group: needed("resource_group")?,
            app_name: needed("app_name")?,
            region: text("region")?.unwrap_or_else(|| "eastus".to_owned()),
            mode: match text("ui_mode")?.as_deref() {
                None | Some("user") => Mode::User,
                Some("developer") => Mode::Developer,
                Some(_) => return Err(wrong("ui_mode must be 'user' or 'developer'")),
            },
            variables: Vec::new(),
            settings: Vec::new(),
        };
        config.check()?;
        Ok(config)
    }

    pub(super) fn check(&self) -> Result<()> {
        self.check_app_name()?;
        self.check_resource_group()?;
        let region = &self.region;
        need(!region.is_empty(), "region cannot be empty")?;
        need(region.len() <= 50, "region name too long")?;
        need(
            region.bytes().all(is_lower),
            "region must contain only lowercase letters and numbers (e.g., eastus, westeurope)",
        )?;
        need(!self.entity_id.is_empty(), "entity_id cannot be empty")?;
        need(self.entity_id.len() <= 256, "entity_id too long")
    }

    fn check_app_name(&self) -> Result<()> {
        let name = self.app_name.as_bytes();
        need(!name.is_empty(), "app_name cannot be empty")?;
        need(
            (3..=32).contains(&name.len()),
            "app_name must be between 3 and 32 characters",
        )?;
        let is_right = name.first().is_some_and(u8::is_ascii_lowercase)
            && name.last().copied().is_some_and(is_lower)
            && name.iter().all(|byte| is_lower(*byte) || *byte == b'-');
        need(
            is_right,
            "app_name must start with a lowercase letter, end with a letter or number, and contain only lowercase letters, numbers, \
             and hyphens",
        )?;
        need(
            !self.app_name.contains("--"),
            "app_name cannot contain consecutive hyphens",
        )
    }

    fn check_resource_group(&self) -> Result<()> {
        let group = &self.resource_group;
        need(!group.is_empty(), "resource_group cannot be empty")?;
        need(
            group.len() <= 90,
            "resource_group must be 90 characters or less",
        )?;
        let is_known = |byte: u8| byte.is_ascii_alphanumeric() || b"._()-".contains(&byte);
        need(
            group.bytes().all(is_known),
            "resource_group can only contain alphanumeric characters, underscores, hyphens, periods, and parentheses",
        )?;
        // `az` would read such a name as an option.
        need(
            !group.starts_with('-'),
            "resource_group cannot start with a hyphen",
        )?;
        need(
            !group.ends_with('.'),
            "resource_group cannot end with a period",
        )
    }
}

/// The variables that somebody must set at the app, each one time. The deployment sets the token itself.
///
/// A name goes into the image and into a command for the developer, so it has only the usual letters.
pub(super) fn known_names<'a>(names: impl IntoIterator<Item = &'a String>) -> Vec<String> {
    let is_right = |name: &&String| {
        let mut letters = name.bytes();
        letters
            .next()
            .is_some_and(|byte| byte.is_ascii_alphabetic() || byte == b'_')
            && letters.all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
            && *name != crate::access::TOKEN_VARIABLE
    };
    let names: BTreeSet<&String> = names.into_iter().filter(is_right).collect();
    names.into_iter().cloned().collect()
}

/// The name that the first environment of the resource group has. It goes back to `az` as an argument.
pub(super) fn environment_name(output: &str) -> Option<String> {
    let name = output.trim();
    let is_known = |byte: u8| byte.is_ascii_alphanumeric() || b"._-".contains(&byte);
    let is_right = !name.is_empty() && !name.starts_with('-') && name.bytes().all(is_known);
    is_right.then(|| name.to_owned())
}

/// The needed resource providers that the answer of `az` does not have. An answer in another form says nothing.
pub(super) fn missing_providers(output: &str) -> Vec<&'static str> {
    const NEEDED: [&str; 3] = [
        "Microsoft.App",
        "Microsoft.ContainerRegistry",
        "Microsoft.OperationalInsights",
    ];
    let Ok(all) = serde_json::from_str::<Value>(output) else {
        return Vec::new();
    };
    let Some(all) = all.as_array() else {
        return Vec::new();
    };
    let is_missing = |name: &&str| !all.iter().any(|one| one.as_str() == Some(*name));
    NEEDED.into_iter().filter(is_missing).collect()
}
