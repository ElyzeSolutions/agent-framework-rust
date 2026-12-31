//! The head of a `SKILL.md`.

use std::collections::BTreeMap;

use agent_framework_core::types::Result;
use tracing::warn;

use super::yaml::{Node, Tree};
use crate::SkillFrontmatter;
use crate::frontmatter::invalid;

const FIELDS: [&str; 6] = [
    "name",
    "description",
    "license",
    "compatibility",
    "metadata",
    "allowed-tools",
];

impl SkillFrontmatter {
    /// Reads the metadata at the start of a `SKILL.md`: YAML between two lines `---`.
    ///
    /// Numbers and dates stay the text of the author. A field that the framework does not know is ignored. `place` is for the error
    /// text and the log, for example the path of the file.
    ///
    /// ```
    /// use agent_framework_skills::SkillFrontmatter;
    ///
    /// let text = "---\nname: travel\ndescription: Plans a trip.\n---\nAsk for the dates first.";
    /// let frontmatter = SkillFrontmatter::from_document(text, "travel/SKILL.md")?;
    /// assert_eq!(frontmatter.name(), "travel");
    /// # Ok::<(), agent_framework_core::types::Error>(())
    /// ```
    ///
    /// # Errors
    ///
    /// The YAML is missing or wrong, a known field is there two times or in capital letters, a value is no text, or a value breaks a
    /// rule of [`SkillFrontmatter`]. A wrong entry of `metadata` is only a warning in the log.
    pub fn from_document(document: &str, place: &str) -> Result<Self> {
        let error = |text: &str| Err(invalid(format!("SKILL.md at '{place}' {text}")));
        let Some(yaml) = yaml_of(document) else {
            return error("does not contain valid YAML frontmatter delimited by '---'");
        };
        let tree = match Tree::parse(yaml) {
            Ok(tree) => tree,
            Err(reason) => {
                return error(&format!("contains invalid YAML frontmatter: {reason}"));
            }
        };
        match Fields::read(&tree, place) {
            Ok(fields) => fields.check(place),
            Err(text) => error(&text),
        }
    }
}

/// The text between the two lines `---`.
fn yaml_of(document: &str) -> Option<&str> {
    let is_end = |line: &str| line.trim_end_matches([' ', '\t']).is_empty();
    let document = document.strip_prefix('\u{FEFF}').unwrap_or(document);
    let (first, rest) = document.strip_prefix("---")?.split_once('\n')?;
    if !is_end(first.strip_suffix('\r').unwrap_or(first)) {
        return None;
    }
    let mut length = 0;
    for line in rest.split_inclusive('\n') {
        let text = line.strip_suffix('\n').unwrap_or(line);
        let text = text.strip_suffix('\r').unwrap_or(text);
        if text.strip_prefix("---").is_some_and(is_end) {
            return rest.get(..length);
        }
        length += line.len();
    }
    None
}

#[derive(Default)]
struct Fields {
    texts: BTreeMap<&'static str, String>,
    metadata: Option<BTreeMap<String, String>>,
}

impl Fields {
    fn read(tree: &Tree, place: &str) -> Result<Self, String> {
        let Some(entries) = tree.entries() else {
            return Err("must contain a YAML frontmatter mapping".to_owned());
        };
        let mut fields = Self::default();
        let mut seen = Vec::new();
        for (key, value) in entries {
            let Node::Text(key) = key else {
                return Err("has an invalid frontmatter property name".to_owned());
            };
            let lower = key.to_lowercase();
            let Some(field) = FIELDS.into_iter().find(|field| *field == lower) else {
                continue;
            };
            if key != field {
                return Err(format!(
                    "uses incorrectly cased frontmatter field '{key}'; expected '{field}'"
                ));
            }
            if seen.contains(&field) {
                return Err(format!("contains duplicate frontmatter field '{field}'"));
            }
            seen.push(field);
            match value {
                Node::Null => {}
                _ if field == "metadata" => fields.metadata = read_metadata(tree, value, place),
                Node::Text(text) => {
                    fields.texts.insert(field, text.clone());
                }
                Node::Mapping(_) | Node::Other => {
                    return Err(format!(
                        "has an invalid '{field}' value; expected a text scalar"
                    ));
                }
            }
        }
        Ok(fields)
    }

    fn check(mut self, place: &str) -> Result<SkillFrontmatter> {
        let mut take = |field| self.texts.remove(field);
        let (Some(name), description) = (take("name"), take("description")) else {
            return Err(invalid(format!("Skill from '{place}' is missing a name.")));
        };
        let Some(description) = description else {
            return Err(invalid(format!(
                "Skill '{name}' from '{place}' is missing a description."
            )));
        };
        let checked = SkillFrontmatter::new(name, description).and_then(|mut frontmatter| {
            frontmatter.set_compatibility(take("compatibility"))?;
            Ok(frontmatter)
        });
        let mut frontmatter = checked
            .map_err(|error| invalid(format!("SKILL.md at '{place}': {}", error.message())))?;
        frontmatter.license = take("license");
        frontmatter.allowed_tools = take("allowed-tools");
        frontmatter.metadata = self.metadata;
        Ok(frontmatter)
    }
}

/// The entries of `metadata`. They are extra facts, so a wrong one does not cost the skill.
fn read_metadata(tree: &Tree, node: &Node, place: &str) -> Option<BTreeMap<String, String>> {
    let Some(entries) = tree.entries_of(node) else {
        // Safe in a log: `place` is a file of the program.
        warn!("SKILL.md at '{place}' has invalid metadata; expected a mapping");
        return None;
    };
    let mut metadata = BTreeMap::new();
    for (key, value) in entries {
        let Node::Text(key) = key else {
            // Safe in a log: `place` is a file of the program.
            warn!("SKILL.md at '{place}' has an invalid metadata key; skipping entry");
            continue;
        };
        if metadata.contains_key(key) {
            // Safe in a log: `place` is a file of the program, and `key` is a name in it.
            warn!(
                "SKILL.md at '{place}' contains duplicate metadata key '{key}'; keeping the first value"
            );
            continue;
        }
        let Node::Text(value) = value else {
            // Safe in a log: `place` is a file of the program, and `key` is a name in it.
            warn!(
                "SKILL.md at '{place}' has an invalid metadata value for '{key}'; expected a text scalar; skipping entry"
            );
            continue;
        };
        metadata.insert(key.clone(), value.clone());
    }
    Some(metadata)
}
