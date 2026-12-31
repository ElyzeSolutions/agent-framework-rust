//! A tool can ask which of its arguments came from references.

use std::sync::{Arc, Mutex};

use agent_framework_core::ToolContext;
use agent_framework_core::types::{Content, JsonMap};
use agent_framework_security::{Label, LabelTracker, Rewritten, RewrittenArguments};
use serde_json::{Value, json};

use super::guard::checked;
use super::{call, hides, run, store};

/// The places of each argument that came from a reference. An empty list is an argument that is no list.
type Places = Vec<(String, Vec<usize>)>;

fn places(context: &ToolContext) -> Places {
    let rewritten = context.values.get::<RewrittenArguments>().unwrap();
    let all = rewritten.iter().map(|(name, part)| {
        let places = match part {
            Rewritten::Whole => Vec::new(),
            Rewritten::Items(places) => places.iter().copied().collect(),
        };
        (name.to_owned(), places)
    });
    all.collect()
}

fn at(name: &str, places: &[usize]) -> (String, Vec<usize>) {
    (name.to_owned(), places.to_vec())
}

/// Runs a tool that checks its arguments itself. The answer is what the tool got, and what it knows about it.
async fn look_after(
    tracker: &Arc<LabelTracker>,
    arguments: Value,
    values: Value,
    check: fn(JsonMap) -> JsonMap,
) -> (Value, Places) {
    let seen = Arc::<Mutex<Option<(Value, Places)>>>::default();
    let looks = Arc::clone(&seen);
    let policy = json!({"accepts_untrusted": true});
    let check = move |arguments| Ok(check(arguments));
    let tool = checked("my_tool", policy, check, move |arguments, context| {
        *looks.lock().unwrap() = Some((json!(arguments), places(&context)));
        Ok(vec![Content::text("ok")])
    });
    let mut call = call(&tool, arguments);
    *call.context.values.all_json_mut() = super::map(values);
    run(&[Arc::clone(tracker) as _], &mut call).await.unwrap();
    seen.lock().unwrap().take().unwrap()
}

async fn look(tracker: &Arc<LabelTracker>, arguments: Value) -> (Value, Places) {
    look_after(tracker, arguments, json!({}), |arguments| arguments).await
}

fn hidden(tracker: &LabelTracker, content: impl Into<Value>) -> String {
    format!("[{}]", store(tracker, content, &Label::untrusted()))
}

#[tokio::test]
async fn test_rewritten_arguments_no_rewrites() {
    let (_, places) = look(&hides(), json!({"files": ["one.txt", "two.txt"]})).await;
    assert_eq!(places, []);
}

#[tokio::test]
async fn test_rewritten_arguments_explicit_context() {
    let tracker = hides();
    let files = json!([hidden(&tracker, "payload"), "safe.txt"]);
    let (_, places) = look(&tracker, json!({"files": files})).await;
    assert_eq!(places, [at("files", &[0])]);
}

#[tokio::test]
async fn test_rewritten_arguments_multiple_args() {
    let tracker = hides();
    let files = json!([hidden(&tracker, "file_content"), "safe.txt"]);
    let message = hidden(&tracker, "msg_content");
    let (_, places) = look(&tracker, json!({"files": files, "message": message})).await;
    assert_eq!(places, [at("files", &[0]), at("message", &[])]);
}

#[tokio::test]
async fn test_rewritten_arguments_duplicate_equal_values() {
    let tracker = hides();
    let [one, two] = [(), ()].map(|()| hidden(&tracker, "same_string"));
    let (got, places) = look(&tracker, json!({"files": [one, two, "normal.txt"]})).await;
    assert_eq!(
        got["files"],
        json!(["same_string", "same_string", "normal.txt"])
    );
    assert_eq!(places, [at("files", &[0, 1])]);
}

#[tokio::test]
async fn test_rewritten_arguments_multiple_list_positions() {
    let tracker = hides();
    let one = hidden(&tracker, "payload");
    let (_, places) = look(&tracker, json!({"files": [one, "untouched.txt", one]})).await;
    assert_eq!(places, [at("files", &[0, 2])]);
}

#[tokio::test]
async fn test_rewritten_arguments_scalar() {
    let tracker = hides();
    let one = hidden(&tracker, "payload");
    let (_, places) = look(&tracker, json!({"text": one})).await;
    assert_eq!(places, [at("text", &[])]);
}

#[tokio::test]
async fn test_rewritten_arguments_nested_dict_semantics() {
    let tracker = hides();
    let config = json!({"path": hidden(&tracker, "payload"), "safe": "txt"});
    let (_, places) = look(&tracker, json!({"config": config})).await;
    assert_eq!(places, [at("config", &[])]);
}

#[tokio::test]
async fn test_rewritten_arguments_whole_list_substitution() {
    let tracker = hides();
    let files = json!(["hidden1.txt", "hidden2.txt"]);
    let (got, places) = look(&tracker, json!({"files": hidden(&tracker, files.clone())})).await;
    assert_eq!(got["files"], files);
    assert_eq!(places, [at("files", &[0, 1])]);
}

#[tokio::test]
async fn test_rewritten_arguments_integer_keyed_dict() {
    let tracker = hides();
    let config = json!({"0": hidden(&tracker, "payload"), "1": "safe.txt"});
    let (_, places) = look(&tracker, json!({"config": config})).await;
    assert_eq!(places, [at("config", &[])]);
}

#[tokio::test]
async fn test_rewritten_arguments_asyncio_to_thread() {
    let tracker = hides();
    let seen = Arc::<Mutex<Places>>::default();
    let looks = Arc::clone(&seen);
    let policy = json!({"accepts_untrusted": true});
    let tool = checked("threaded_tool", policy, Ok, move |_, context| {
        let looks = Arc::clone(&looks);
        let work = std::thread::spawn(move || *looks.lock().unwrap() = places(&context));
        work.join().unwrap();
        Ok(vec![Content::text("ok")])
    });
    let files = json!([hidden(&tracker, "thread_content"), "safe.txt"]);
    super::track(&tracker, &tool, json!({"files": files})).await;
    assert_eq!(*seen.lock().unwrap(), [at("files", &[0])]);
}

fn change_files(mut arguments: JsonMap, change: fn(&mut Vec<Value>)) -> JsonMap {
    change(arguments["files"].as_array_mut().unwrap());
    arguments
}

#[tokio::test]
async fn test_rewritten_arguments_degrade_when_validator_reorders() {
    let tracker = hides();
    let files = json!([hidden(&tracker, "a"), "c", "b"]);
    let (got, places) = look_after(&tracker, json!({"files": files}), json!({}), |own| {
        change_files(own, |files| {
            files.sort_by_key(|file| std::cmp::Reverse(file.to_string()));
        })
    })
    .await;
    assert_eq!(got["files"], json!(["c", "b", "a"]));
    assert_eq!(places, [at("files", &[0, 1, 2])]);
}

#[tokio::test]
async fn test_rewritten_arguments_preserved_when_validator_does_not_mutate() {
    let tracker = hides();
    let files = json!([hidden(&tracker, "payload"), "safe.txt"]);
    let (got, places) = look_after(&tracker, json!({"files": files}), json!({}), |own| {
        change_files(own, |_| ())
    })
    .await;
    assert_eq!(got["files"], json!(["payload", "safe.txt"]));
    assert_eq!(places, [at("files", &[0])]);
}

#[tokio::test]
async fn test_rewritten_arguments_degrade_when_validator_filters() {
    let tracker = hides();
    let files = json!([hidden(&tracker, "keep_me"), "drop_me", "safe.txt"]);
    let (got, places) = look_after(&tracker, json!({"files": files}), json!({}), |own| {
        change_files(own, |files| files.retain(|file| file != "drop_me"))
    })
    .await;
    assert_eq!(got["files"], json!(["keep_me", "safe.txt"]));
    assert_eq!(places, [at("files", &[0, 1])]);
}

#[tokio::test]
async fn test_rewritten_arguments_kwargs_collision_excluded() {
    let tracker = hides();
    let files = json!(["safe.txt", "also_safe.txt"]);
    let values = json!({"files": [hidden(&tracker, "payload"), "safe.txt"]});
    let arguments = json!({"files": files});
    let (got, places) = look_after(&tracker, arguments, values, |own| own).await;
    assert_eq!(got["files"], files);
    assert_eq!(places, []);
}

#[tokio::test]
async fn test_degrade_rewritten_arguments_remaps_when_keys_differ() {
    let tracker = hides();
    let names = json!([hidden(&tracker, "hidden.txt"), "safe.txt"]);
    // The check gives the argument the name that the function wants.
    let (got, places) = look_after(
        &tracker,
        json!({"fileNames": names}),
        json!({}),
        |mut own| {
            let files = own.remove("fileNames").unwrap();
            JsonMap::from_iter([("files".to_owned(), files)])
        },
    )
    .await;
    assert_eq!(got, json!({"files": ["hidden.txt", "safe.txt"]}));
    assert_eq!(places, [at("files", &[0, 1])]);
}
