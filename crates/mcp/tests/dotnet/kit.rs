//! A server that lists skills with `skills/list`.

use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::types::{Content, Error};
use agent_framework_core::{ToolContext, Values};
use agent_framework_mcp::{CatalogLimits, McpError, McpSkillCatalog};
use agent_framework_skills::{Skill, SkillsSource, SkillsSourceContext};
use agent_framework_testkit::ManualClock;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};

use crate::support::fake::FakeServer;

pub const ROOT: &str = "skill://unit-converter/";
pub const SKILL: &str = "skill://unit-converter/SKILL.md";
pub const CHECKLIST: &str = "skill://unit-converter/references/checklist.md";
pub const ICON: &str = "skill://unit-converter/assets/icon.bin";
pub const OTHER_ROOT: &str = "skill://other/unit-converter/";
pub const TEXT: &str = "---\nname: unit-converter\ndescription: Convert units.\n---\nInstructions.";
pub const ICON_BYTES: [u8; 4] = [1, 2, 3, 4];

/// The code for a resource that is not there.
pub const NOT_FOUND: i64 = -32002;
pub const INVALID_PARAMS: i64 = -32602;
pub const INTERNAL: i64 = -32603;

pub type Skills = Vec<Arc<dyn Skill>>;
type Answer = Result<Value, McpError>;

/// One file in the list of a skill.
pub fn file(uri: &str, bytes: impl AsRef<[u8]>) -> Value {
    let bytes = bytes.as_ref();
    let digits = Sha256::digest(bytes);
    let digits: Vec<_> = digits.iter().map(|byte| format!("{byte:02x}")).collect();
    let digest = format!("sha256:{}", digits.concat());
    json!({"uri": uri, "digest": digest, "size": bytes.len()})
}

/// A skill with a `SKILL.md`, a checklist, an icon and an empty file.
pub fn entry_with(root: &str, text: &str) -> Value {
    json!({
        "uri": format!("{root}SKILL.md"),
        "frontmatter": {"name": "unit-converter", "description": "Convert units."},
        "resources": [
            file(&format!("{root}SKILL.md"), text),
            file(&format!("{root}references/checklist.md"), "Checklist."),
            file(&format!("{root}assets/icon.bin"), ICON_BYTES),
            file(&format!("{root}empty.txt"), ""),
        ],
    })
}

pub fn entry_at(root: &str) -> Value {
    entry_with(root, TEXT)
}

pub fn entry() -> Value {
    entry_at(ROOT)
}

/// A skill of a server that does not say which files there are.
pub fn dynamic() -> Value {
    with(entry(), "/resources", json!("dynamic"))
}

/// The skill whose `SKILL.md` is this address, with another text.
pub fn entry_of(uri: &str, text: &str) -> Value {
    entry_with(uri.strip_suffix("SKILL.md").unwrap(), text)
}

/// The same JSON with one value replaced or added. The place is a JSON pointer.
pub fn with(mut json: Value, place: &str, value: Value) -> Value {
    let (parent, key) = place.rsplit_once('/').unwrap();
    match json.pointer_mut(parent).unwrap() {
        Value::Array(items) => items[key.parse::<usize>().unwrap()] = value,
        parent => parent[key] = value,
    }
    json
}

pub fn without(mut json: Value, place: &str) -> Value {
    let (parent, key) = place.rsplit_once('/').unwrap();
    let parent = json.pointer_mut(parent).unwrap().as_object_mut().unwrap();
    parent.remove(key).expect("the field was not there");
    json
}

pub fn list(skills: impl IntoIterator<Item = Value>) -> Value {
    let skills: Vec<_> = skills.into_iter().collect();
    json!({"resultType": "complete", "skills": skills})
}

pub fn list_for(ttl: impl Into<Value>, skills: impl IntoIterator<Item = Value>) -> Value {
    aged(list(skills), ttl)
}

/// The answer to `skills/get`.
pub fn got(skill: Value, ttl: impl Into<Value>) -> Value {
    let answer = json!({"resultType": "complete", "skill": skill, "cacheScope": "public"});
    aged(answer, ttl)
}

/// With `null` the server says nothing about the age.
pub fn aged(mut answer: Value, ttl: impl Into<Value>) -> Value {
    let ttl = ttl.into();
    if !ttl.is_null() {
        answer["ttlMs"] = ttl;
    }
    answer
}

/// A text that is good for a minute.
pub fn text(text: &str) -> Value {
    text_for(60_000, text)
}

pub fn text_for(ttl: impl Into<Value>, text: &str) -> Value {
    aged(contents(json!([{"uri": SKILL, "text": text}])), ttl)
}

pub fn blob(bytes: &[u8], media_type: &str) -> Value {
    let part = json!({"uri": SKILL, "blob": STANDARD.encode(bytes), "mimeType": media_type});
    aged(contents(json!([part])), 60_000)
}

pub fn contents(parts: Value) -> Value {
    json!({"resultType": "complete", "contents": parts, "cacheScope": "public"})
}

/// The text that the first version of each file has.
pub fn original(uri: &str) -> &'static str {
    if uri.ends_with("/SKILL.md") {
        TEXT
    } else {
        "Checklist."
    }
}

/// A server with skills, and a clock that a test moves.
pub struct Shop {
    pub fake: FakeServer,
    pub clock: ManualClock,
}

impl Shop {
    /// A server with this list. It gives the first version of each file.
    pub fn new(listing: Value) -> Self {
        let fake = FakeServer::new();
        fake.change_facts(|facts| facts.skills = true);
        let shop = Self {
            fake,
            clock: ManualClock::new(),
        };
        shop.on("skills/list", move |_| Ok(listing.clone()))
            .reads(|uri| Ok(text(original(uri))))
    }

    /// A server with one skill whose list is good for ever.
    pub fn with(skill: Value) -> Self {
        Self::new(list_for(i64::MAX, [skill]))
    }

    /// The parameter is an object, so `params["cursor"]` is `null` when there is none.
    pub fn on(
        self,
        method: &'static str,
        answer: impl Fn(&Value) -> Answer + Send + Sync + 'static,
    ) -> Self {
        let answer = move |params| answer(&Value::Object(params));
        drop(self.fake.clone().on(method, answer));
        self
    }

    /// Answers `resources/read`.
    pub fn reads(self, answer: impl Fn(&str) -> Answer + Send + Sync + 'static) -> Self {
        let answer = move |params: &Value| answer(params["uri"].as_str().unwrap());
        self.on("resources/read", answer)
    }

    pub fn next(&self, method: &'static str, answer: Answer) -> &Self {
        self.fake.next(method, answer);
        self
    }

    pub fn catalog(&self) -> McpSkillCatalog {
        let clock = Arc::new(self.clock.clone());
        McpSkillCatalog::new(self.fake.server()).clock(clock)
    }

    /// The only skill of the list.
    pub async fn skill(&self) -> Arc<dyn Skill> {
        one(&self.catalog()).await
    }

    /// The addresses that were read.
    pub fn read(&self) -> Vec<String> {
        self.uris("resources/read")
    }

    pub fn uris(&self, method: &str) -> Vec<String> {
        let seen = self.fake.seen(method).into_iter();
        seen.map(|seen| seen.params["uri"].as_str().unwrap().to_owned())
            .collect()
    }

    pub fn lists(&self) -> usize {
        self.fake.count("skills/list")
    }

    pub fn gets(&self) -> usize {
        self.fake.count("skills/get")
    }

    pub fn wait(&self, millis: u64) {
        self.clock.advance(Duration::from_millis(millis));
    }
}

pub async fn find(source: &impl SkillsSource) -> Result<Skills, Error> {
    source.skills(&SkillsSourceContext::default()).await
}

pub async fn all(source: &impl SkillsSource) -> Skills {
    find(source).await.unwrap()
}

pub async fn one(source: &impl SkillsSource) -> Arc<dyn Skill> {
    let mut skills = all(source).await;
    assert_eq!(skills.len(), 1);
    skills.remove(0)
}

/// Why the list was refused.
pub async fn refused(source: &impl SkillsSource) -> String {
    let error = find(source).await.err().expect("the list must be refused");
    error.message().to_owned()
}

/// The context of a person.
pub fn person(name: &str) -> SkillsSourceContext {
    SkillsSourceContext {
        values: Values::new().with(name.to_owned()),
        ..SkillsSourceContext::default()
    }
}

/// A catalog with one cache for each name of [`person`].
pub fn by_person(catalog: McpSkillCatalog) -> McpSkillCatalog {
    catalog.cache_key(|context| {
        let name = context.values.get::<String>().cloned();
        Box::pin(async move { Ok(name.unwrap_or_default()) })
    })
}

pub async fn load(skill: &Arc<dyn Skill>) -> Result<String, Error> {
    Ok(skill.content().await?.to_string())
}

pub async fn load_failure(skill: &Arc<dyn Skill>) -> String {
    let error = load(skill).await.expect_err("the text must be refused");
    error.message().to_owned()
}

/// A document. `None`: the skill does not have it.
pub async fn document(skill: &Arc<dyn Skill>, name: &str) -> Result<Option<Vec<Content>>, Error> {
    let Some(resource) = skill.resource(name).await? else {
        return Ok(None);
    };
    Ok(Some(resource.read(ToolContext::default()).await.unwrap()))
}

/// The text of a document.
pub async fn words(skill: &Arc<dyn Skill>, name: &str) -> Option<String> {
    let contents = document(skill, name).await.unwrap()?;
    Some(crate::support::text(&contents))
}

/// The bytes and the media type of a document.
pub async fn bytes(skill: &Arc<dyn Skill>, name: &str) -> (Vec<u8>, String) {
    data(&document(skill, name).await.unwrap().unwrap())
}

pub fn data(contents: &[Content]) -> (Vec<u8>, String) {
    let [content] = contents else {
        panic!("not one content: {contents:?}");
    };
    let json = serde_json::to_value(content).unwrap();
    let uri = json["uri"].as_str().unwrap();
    let (media_type, digits) = uri
        .strip_prefix("data:")
        .and_then(|rest| rest.split_once(";base64,"))
        .unwrap();
    (STANDARD.decode(digits).unwrap(), media_type.to_owned())
}

pub async fn document_failure(skill: &Arc<dyn Skill>, name: &str) -> String {
    let error = document(skill, name).await;
    let error = error.expect_err("the document must be refused");
    error.message().to_owned()
}

/// Reads the `SKILL.md` or the checklist and gives its text.
pub async fn look(skill: &Arc<dyn Skill>, is_text: bool) -> Result<String, Error> {
    if is_text {
        return load(skill).await;
    }
    let contents = document(skill, "references/checklist.md").await?;
    Ok(crate::support::text(
        &contents.expect("the file is not there"),
    ))
}

/// Reads the first version of the `SKILL.md` or of the checklist.
pub async fn look_well(skill: &Arc<dyn Skill>, is_text: bool) {
    let expected = original(place(is_text));
    assert_eq!(look(skill, is_text).await.unwrap(), expected);
}

pub fn place(is_text: bool) -> &'static str {
    if is_text { SKILL } else { CHECKLIST }
}

/// The code of an error of the server.
pub fn code(error: &Error) -> Option<i64> {
    match error.downcast_ref::<McpError>() {
        Some(McpError::Rpc { code, .. }) => Some(*code),
        _ => None,
    }
}

pub fn limits(change: impl FnOnce(&mut CatalogLimits)) -> CatalogLimits {
    let mut limits = CatalogLimits::default();
    change(&mut limits);
    limits
}

/// A failure of a test that hangs says so, and does not stop all tests.
pub async fn soon<T>(work: impl Future<Output = T>) -> T {
    let work = tokio::time::timeout(Duration::from_secs(20), work);
    work.await.expect("it takes too long")
}

/// Searches in its own task, so that a test can look at it while it waits.
pub fn search(catalog: &Arc<McpSkillCatalog>) -> tokio::task::JoinHandle<Result<Skills, Error>> {
    search_for(catalog, "")
}

/// A search of a person.
pub fn search_for(
    catalog: &Arc<McpSkillCatalog>,
    name: &str,
) -> tokio::task::JoinHandle<Result<Skills, Error>> {
    let (catalog, context) = (Arc::clone(catalog), person(name));
    tokio::spawn(async move { catalog.skills(&context).await })
}

/// Lets the other tasks run until they wait.
pub async fn settle() {
    for _ in 0..50 {
        tokio::task::yield_now().await;
    }
}

/// The skill with these bytes as its checklist.
pub fn with_checklist(bytes: impl AsRef<[u8]>) -> Value {
    with(entry(), "/resources/1", file(CHECKLIST, bytes))
}

/// The skill with these bytes as its icon.
pub fn with_icon(bytes: impl AsRef<[u8]>) -> Value {
    with(entry(), "/resources/2", file(ICON, bytes))
}

/// Another version of a text. It has the same size, or it is longer.
pub fn other_version(text: &str, is_longer: bool) -> String {
    if is_longer {
        format!("{text}Changed.")
    } else {
        text.replace('I', "i").replace('C', "c")
    }
}

/// What the error of a file with another size or another content says.
pub fn difference(is_longer: bool) -> &'static str {
    if is_longer {
        "byte size"
    } else {
        "SHA-256 digest"
    }
}
