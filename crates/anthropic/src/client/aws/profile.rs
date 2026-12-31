//! Reads a profile from the files of Amazon.

use std::collections::BTreeMap;
use std::path::PathBuf;

use agent_framework_core::{Secret, Settings};

use super::keys::AwsKeys;

type Fields = BTreeMap<String, String>;

/// What a profile has for this client.
#[derive(Debug, Default)]
pub(super) struct Profile {
    pub(super) keys: Option<AwsKeys>,
    pub(super) region: Option<String>,
    /// Why there are no keys.
    pub(super) problem: String,
}

impl Profile {
    /// A file that is not there counts as empty, because most computers have none.
    pub(super) fn find(name: Option<&str>, sources: &Settings) -> Self {
        let name = name.unwrap_or("default");
        let home = sources.first(&["HOME", "USERPROFILE"]);
        let read = |variable: &str, file: &str| {
            let own = sources.text(variable).map(PathBuf::from);
            let usual = || Some(PathBuf::from(home.as_ref()?).join(".aws").join(file));
            let text = own.or_else(usual).map(std::fs::read_to_string);
            text.and_then(Result::ok).unwrap_or_default()
        };
        Self::read(
            name,
            &read("AWS_SHARED_CREDENTIALS_FILE", "credentials"),
            &read("AWS_CONFIG_FILE", "config"),
        )
    }

    fn read(name: &str, credentials: &str, config: &str) -> Self {
        let mut fields = section(config, |title| {
            let own = title.strip_prefix("profile ").map(str::trim);
            own == Some(name) || (name == "default" && title == name)
        });
        // The file of credentials wins.
        fields.extend(section(credentials, |title| title == name));
        let mut take = |key: &str| fields.remove(key).filter(|value| !value.is_empty());
        let region = take("region");
        let keys = take("aws_access_key_id").zip(take("aws_secret_access_key"));
        let keys = keys.map(|(access, secret)| {
            let mut keys = AwsKeys::new(access, secret);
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
        let needs_other = fields
            .keys()
            .any(|key| others.iter().any(|start| key.starts_with(start)));
        let problem = if needs_other {
            format!(
                "the profile '{name}' of Amazon gets its keys from a login, a role or a program; give them to the client with \
                 'credentials'"
            )
        } else {
            format!("there are no keys for Amazon in the settings or in the profile '{name}'")
        };
        Self {
            keys,
            region,
            problem,
        }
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

    #[test]
    fn reads_the_keys_and_the_region_of_one_profile() {
        let profile = Profile::read("default", CREDENTIALS, CONFIG);
        let keys = profile.keys.unwrap();
        assert_eq!(
            (keys.access_key.as_str(), keys.secret_key.expose()),
            ("A", "B/=")
        );
        assert_eq!(profile.region.as_deref(), Some("eu-west-1"));
    }

    #[test]
    fn says_why_there_are_no_keys() {
        let half = Profile::read("other", CREDENTIALS, CONFIG);
        assert!(half.keys.is_none() && half.problem.contains("no keys"));
        let login = Profile::read("login", CREDENTIALS, CONFIG);
        assert!(login.keys.is_none() && login.problem.contains("'credentials'"));
        assert_eq!(login.region.as_deref(), Some("eu-west-3"));
    }
}
