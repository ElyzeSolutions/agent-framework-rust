//! A server that sends too much of something small.

use std::time::Duration;

use agent_framework_core::Values;
use agent_framework_core::types::{Content, JsonMap};
use agent_framework_mcp::{McpServerBuilder, Notice};
use http::{HeaderMap, HeaderValue};
use serde_json::{Value, json};

use crate::support::fake::{FakeServer, tool};
use crate::support::record::Recorder;
use crate::support::text;

async fn result_of(result: Value) -> Vec<Content> {
    let fake = FakeServer::new().with_tools([tool("a")]);
    let fake = fake.on("tools/call", move |_| Ok(result.clone()));
    let result = fake
        .server()
        .call_tool("a", JsonMap::new(), &Values::new())
        .await;
    result.unwrap()
}

/// The program finds `_meta` on each content. With many contents, the copies of a large one would fill the memory.
#[tokio::test]
async fn a_large_meta_is_not_copied_to_each_of_many_contents() {
    let result = |blocks: usize, bytes: usize| {
        let block = json!({"type": "text", "text": "x"});
        json!({"content": vec![block; blocks], "_meta": {"note": "m".repeat(bytes)}})
    };
    for (blocks, bytes, marked) in [(3, 100_000, 3), (5000, 10, 5000), (5000, 100_000, 1)] {
        let contents = result_of(result(blocks, bytes)).await;
        assert_eq!(contents.len(), blocks);
        let has_meta = |content: &Content| content.additional_properties.contains_key("_meta");
        assert!(has_meta(&contents[0]));
        let count = contents.iter().filter(|content| has_meta(content)).count();
        assert_eq!(count, marked, "{blocks} contents, {bytes} bytes");
    }
}

#[tokio::test]
async fn a_result_has_a_limit_for_the_number_of_its_contents() {
    let block = json!({"type": "text", "text": "x"});
    let whole = result_of(json!({"content": vec![block.clone(); 10_000]})).await;
    assert_eq!(whole.len(), 10_000);
    let cut = result_of(json!({"content": vec![block; 10_007]})).await;
    assert_eq!(cut.len(), 10_001);
    let note = text(&cut[10_000..]);
    assert!(note.contains(" 7 parts are missing"), "{note}");
}

/// A server whose lines the log may show.
fn shown(fake: &FakeServer) -> McpServerBuilder {
    fake.builder().traces_sensitive_data(true)
}

fn say(fake: &FakeServer, line: &str) {
    let (level, data) = ("warning".to_owned(), line.into());
    fake.tell(Notice::Log { level, data });
}

#[tokio::test]
async fn each_part_of_a_header_stays_out_of_the_log() {
    let fake = FakeServer::new().with_tools([tool("a")]);
    let cookie = "theme=dark; session=first-secret; id=\"second-secret\", third-secret; lang=fr";
    let headers = [(http::header::COOKIE, HeaderValue::from_static(cookie))];
    let builder = shown(&fake).headers(HeaderMap::from_iter(headers));
    let server = builder.build().unwrap();
    server.connect(&Values::new()).await.unwrap();
    let (recorder, _guard) = Recorder::start();
    for line in [
        cookie,
        "it was first-secret",
        "second-secret and third-secret",
    ] {
        say(&fake, line);
    }
    let log = recorder.warnings().concat();
    assert!(log.contains("it was ***"), "{log}");
    assert!(!log.contains("-secret"), "{log}");
}

#[tokio::test(start_paused = true)]
async fn a_server_cannot_fill_the_log() {
    let fake = FakeServer::new().with_tools([tool("a")]);
    let server = shown(&fake).build().unwrap();
    server.connect(&Values::new()).await.unwrap();
    let (recorder, _guard) = Recorder::start();
    for _ in 0..100_000 {
        say(&fake, "again");
    }
    let warnings = recorder.warnings();
    // The last line says that others are missing.
    assert_eq!(warnings.len(), 601);
    assert!(
        warnings[600].contains("too many lines"),
        "{}",
        warnings[600]
    );
    // A minute later the server can write again.
    tokio::time::advance(Duration::from_secs(60)).await;
    say(&fake, "later");
    assert!(recorder.warnings()[601].contains("later"));
}
