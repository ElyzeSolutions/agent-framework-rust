//! Reads a profile from the files that other programs for Amazon Web Services use.

use std::collections::BTreeMap;
use std::path::PathBuf;

use agent_framework_core::{Secret, Settings};
use agent_framework_transport::{BoxFuture, CredentialError};

use crate::credentials::NoKeys;
use crate::{CredentialSource, Credentials};

type Fields = BTreeMap<String, String>;

/// The region and the fixed keys of one profile.
///
/// Its files are read one time, by [`find`](Self::find). A profile that gets its keys from a login, a role or a program has no keys here.
/// Write a [`CredentialSource`] for it.
#[derive(Debug, Clone)]
pub struct Profile {
    name: String,
    region: Option<String>,
    credentials: Option<Credentials>,
    /// The keys come from something that this crate does not start.
    needs_login: bool,
}

impl Profile {
    /// Reads the profile with this name, or the one in `AWS_PROFILE`, or `default`.
    ///
    /// The files are the ones in `AWS_SHARED_CREDENTIALS_FILE` and `AWS_CONFIG_FILE`, or `credentials` and `config` in the folder `.aws`.
    /// A file that is not there counts as empty, because most computers have none. The prefix of the settings does not count.
    #[must_use]
    pub fn find(name: Option<&str>, settings: &Settings) -> Self {
        let settings = settings.with_prefix("");
        let name = name.map(str::to_owned);
        let name = name.or_else(|| settings.text("AWS_PROFILE"));
        let home = settings.first(&["HOME", "USERPROFILE"]);
        let read = |variable: &str, file: &str| {
            let own = settings.text(variable).map(PathBuf::from);
            let usual = || Some(PathBuf::from(home.as_ref()?).join(".aws").join(file));
            let text = own.or_else(usual).map(std::fs::read_to_string);
            text.and_then(Result::ok).unwrap_or_default()
        };
        Self::read(
            name.unwrap_or_else(|| "default".to_owned()),
            &read("AWS_SHARED_CREDENTIALS_FILE", "credentials"),
            &read("AWS_CONFIG_FILE", "config"),
        )
    }

    /// The name of the profile.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The region that the profile names.
    #[must_use]
    pub fn region(&self) -> Option<&str> {
        self.region.as_deref()
    }

    fn read(name: String, credentials: &str, config: &str) -> Self {
        let mut fields = section(config, |title| {
            let own = title.strip_prefix("profile ").map(str::trim);
            own == Some(name.as_str()) || (name == "default" && title == name)
        });
        // The file of credentials wins.
        fields.extend(section(credentials, |title| title == name));
        let mut take = |key: &str| fields.remove(key).filter(|value| !value.is_empty());
        let region = take("region");
        let keys = take("aws_access_key_id").zip(take("aws_secret_access_key"));
        let credentials = keys.map(|(id, secret)| {
            let mut keys = Credentials::new(id, secret);
            keys.session_token = take("aws_session_token").map(Secret::from);
            keys
        });
        let others = [
            "sso_",
            "role_arn",
            "credential_process",
            "web_identity",
            "login_",
        ];
        let is_other = |key: &String| others.iter().any(|start| key.starts_with(start));
        Self {
            needs_login: fields.keys().any(is_other),
            name,
            region,
            credentials,
        }
    }

    pub(crate) fn keys(&self) -> Result<Credentials, NoKeys> {
        let name = &self.name;
        self.credentials.clone().ok_or_else(|| {
            NoKeys(if self.needs_login {
                format!(
                    "the profile '{name}' gets its keys from a login, a role or a program, so give the client a source of credentials"
                )
            } else {
                format!("the profile '{name}' has no keys")
            })
        })
    }
}

impl CredentialSource for Profile {
    fn credentials(&self) -> BoxFuture<'_, Result<Credentials, CredentialError>> {
        Box::pin(async { Ok(self.keys()?) })
    }
}

/// The lines `key = value` below one title. Lines that start with a space belong to a field with parts, which no key is.
fn section(text: &str, is_wanted: impl Fn(&str) -> bool) -> Fields {
    let mut is_open = false;
    let mut fields = Fields::new();
    for line in text.lines() {
        if let Some(title) = line.trim().strip_prefix('[') {
            let title = title.split(']').next().unwrap_or_default();
            is_open = is_wanted(title.trim());
        } else if is_open
            && !line.starts_with([' ', '\t', '#', ';'])
            && let Some((key, value)) = line.split_once('=')
        {
            fields.insert(key.trim().to_ascii_lowercase(), value.trim().to_owned());
        }
    }
    fields
}

#[cfg(test)]
mod tests {
    use super::*;

    const CREDENTIALS: &str = "[default]\naws_access_key_id = A\naws_secret_access_key=B/=\n\n# note\n[other]\naws_access_key_id=C\n";
    const CONFIG: &str = "[default]\nregion = eu-west-1\ns3 =\n  region = no\n[profile login]\nsso_session = x\nregion=eu-west-3\n";

    fn profile(name: &str) -> Profile {
        Profile::read(name.to_owned(), CREDENTIALS, CONFIG)
    }

    #[test]
    fn reads_the_keys_and_the_region_of_one_profile() {
        let profile = profile("default");
        let keys = profile.keys().unwrap();
        let shown = (keys.access_key_id.as_str(), keys.secret_access_key.expose());
        assert_eq!(shown, ("A", "B/="));
        assert_eq!(profile.region(), Some("eu-west-1"));
    }

    #[test]
    fn says_why_there_are_no_keys() {
        let half = profile("other").keys().unwrap_err();
        assert!(half.to_string().contains("no keys"), "{half}");
        let login = profile("login");
        assert_eq!(login.region(), Some("eu-west-3"));
        let error = login.keys().unwrap_err();
        assert!(error.to_string().contains("a source of credentials"));
    }
}
