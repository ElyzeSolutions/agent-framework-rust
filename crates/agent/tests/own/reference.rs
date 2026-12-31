//! Random conversations and unusual ids give the same as in Agent Framework for Python. `reference.py` writes the cases and what
//! Python makes of them.

use std::collections::BTreeMap;
use std::fs;

use agent_framework_agent::files::safe_name;
use agent_framework_agent::{
    FileHistory, FileSessionStore, SessionHistory, SessionKey, SessionStore, new_messages,
    remove_finished_approvals,
};
use agent_framework_core::types::{Content, FunctionCall, Message, Role};
use agent_framework_core::{HistoryStore, Session};
use serde::Deserialize;
use serde_json::{Value, json};
use tempfile::tempdir;

/// The role, the text and the id.
type Short = (String, String, Option<String>);

/// The parts of each message.
type Conversation = Vec<Vec<Part>>;

/// The number of the message, and the number of the content in it.
type Place = [usize; 2];

#[derive(Deserialize)]
struct Reference {
    overlap: Vec<(Vec<Short>, Vec<Short>, usize)>,
    approvals: Vec<(Conversation, Vec<Vec<Place>>)>,
    names: Vec<(String, String)>,
    files: BTreeMap<String, String>,
}

#[derive(Debug, Deserialize)]
struct Part {
    kind: String,
    request: String,
    call_id: String,
    id: Option<String>,
    hosted: bool,
    replaces: bool,
}

fn reference() -> Reference {
    serde_json::from_str(include_str!("reference.json")).unwrap()
}

fn messages(list: &[Short]) -> Vec<Message> {
    let message = |(role, text, id): &Short| {
        let mut message = Message::new(Role::from(role.clone()), vec![text.as_str().into()]);
        message.message_id.clone_from(id);
        message
    };
    list.iter().map(message).collect()
}

#[test]
fn new_messages_are_the_ones_of_python() {
    for (stored, incoming, count) in reference().overlap {
        let new = messages(&incoming);
        let left = new_messages(&messages(&stored), &new);
        let expected = &new[new.len() - count..];
        assert_eq!(left, expected, "stored {stored:?}, new {incoming:?}");
    }
}

/// The contents have their place as a mark.
fn content(part: &Part, place: Place) -> Content {
    let mut call = FunctionCall::new(part.call_id.as_str(), "f", "{}");
    call.id.clone_from(&part.id);
    call.hosted = part.hosted;
    let content = match part.kind.as_str() {
        "text" => Content::text("t"),
        "result" => Content::function_result(part.call_id.as_str(), "done"),
        "call" => call.into(),
        "ask" => {
            let request = Content::approval_request(part.request.as_str(), call);
            if part.replaces {
                request.with_property("_replacement_approval_request", true)
            } else {
                request
            }
        }
        _ => Content::approval_response(part.request.as_str(), true, Some(call.into())),
    };
    content.with_property("place", json!(place))
}

#[test]
fn open_approvals_are_the_ones_of_python() {
    for (case, expected) in reference().approvals {
        let build = |(number, parts): (usize, &Vec<Part>)| {
            let contents = parts.iter().enumerate();
            let contents = contents.map(|(index, part)| content(part, [number, index]));
            Message::new(Role::ASSISTANT, contents.collect())
        };
        let left = remove_finished_approvals(case.iter().enumerate().map(build).collect());
        let place = |content: &Content| content.additional_properties["place"].clone();
        let places = |message: &Message| message.contents.iter().map(place).collect::<Value>();
        let left: Vec<_> = left.iter().map(places).collect();
        assert_eq!(json!(left), json!(expected), "{case:?}");
    }
}

#[test]
fn names_of_files_are_the_ones_of_python() {
    for (id, name) in reference().names {
        assert_eq!(safe_name(&id, "~session-"), name, "{id:?}");
    }
}

#[tokio::test]
async fn files_of_python_and_rust_are_the_same() {
    let folder = tempdir().unwrap();
    let files = reference().files;
    for (name, text) in &files {
        fs::write(folder.path().join(name), text).unwrap();
    }
    let store = FileSessionStore::new(&folder).unwrap();
    let key = SessionKey::new("s1").unwrap();
    let session = store.load(&key).await.unwrap().unwrap();
    let history = FileHistory::new(&folder).unwrap();
    let in_file = history.load(&session).await.unwrap();
    let in_session = SessionHistory::new().load(&session).await.unwrap();
    assert_eq!(in_file.len(), 3);
    assert_eq!(in_session, in_file);

    let json = |text: &str| -> Vec<Value> {
        let lines = text.lines().map(serde_json::from_str);
        lines.collect::<Result<_, _>>().unwrap()
    };
    let other = tempdir().unwrap();
    let store = FileSessionStore::new(&other).unwrap();
    store.save(&key, &session).await.unwrap();
    let history = FileHistory::new(&other).unwrap();
    let session = Session::with_id("s1");
    history.save(&session, &in_file).await.unwrap();
    for (name, text) in &files {
        let ours = fs::read_to_string(other.path().join(name)).unwrap();
        assert_eq!(json(&ours), json(text), "{name}");
    }
}
