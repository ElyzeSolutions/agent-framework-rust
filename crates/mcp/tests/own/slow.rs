//! A server that answers each page in time, and never comes to an end.

use std::time::Duration;

use agent_framework_core::Values;
use agent_framework_core::types::{Error, ErrorKind, JsonMap};
use agent_framework_mcp::{McpError, McpServer, McpSkillCatalog, McpSkillsSource};
use agent_framework_skills::{SkillsSource, SkillsSourceContext};
use serde_json::{Value, json};
use tokio::time::Instant;

use crate::kit::{self, Shop, list, list_for};
use crate::support::fake::{FakeServer, tool};
use crate::support::gate::Gate;

/// The time for one page. It is less than the limit of one request.
const PAGE: Duration = Duration::from_secs(20);
const TWO_MINUTES: Duration = Duration::from_secs(120);

/// Gives the next page each 20 seconds. The last one is page number `pages`.
fn slow(fake: FakeServer, method: &'static str, key: &'static str, pages: usize) -> FakeServer {
    fake.on_async(method, move |params| async move {
        tokio::time::sleep(PAGE).await;
        let cursor = params.get("cursor").and_then(Value::as_str);
        let page = cursor.map_or(1, |cursor| cursor.parse::<usize>().unwrap());
        let mut answer = json!({"resultType": "complete", key: []});
        if key == "tools" {
            answer[key] = json!([tool(&format!("tool-{page}"))]);
        }
        if page < pages {
            answer["nextCursor"] = (page + 1).to_string().into();
        }
        Ok(answer)
    })
}

fn slow_tools(pages: usize) -> FakeServer {
    slow(FakeServer::new(), "tools/list", "tools", pages)
}

#[track_caller]
fn is_too_slow(error: &Error, limit: Duration) {
    let expected = McpError::DiscoveryTimedOut(limit);
    assert_eq!(error.downcast_ref(), Some(&expected), "{error:?}");
    assert_eq!(error.kind(), ErrorKind::ToolExecution);
}

async fn count_tools(server: &McpServer) -> Result<usize, Error> {
    let tools = server.tools(&Values::new(), None).await?;
    Ok(tools.len())
}

#[tokio::test(start_paused = true)]
async fn all_pages_of_a_list_together_have_two_minutes() {
    let start = Instant::now();
    assert_eq!(count_tools(&slow_tools(5).server()).await.unwrap(), 5);
    assert_eq!(start.elapsed(), PAGE * 5);

    let fake = slow_tools(50);
    let server = fake.server();
    let start = Instant::now();
    let error = count_tools(&server).await.unwrap_err();
    is_too_slow(&error, TWO_MINUTES);
    assert_eq!(start.elapsed(), TWO_MINUTES);
    // A call that needs the list ends too, and the server never gets it.
    let values = Values::new();
    let call = server.call_tool("tool-1", JsonMap::new(), &values);
    is_too_slow(&call.await.unwrap_err(), TWO_MINUTES);
    assert_eq!(fake.count("tools/call"), 0);
    let definitions = server.list_tools(&values).await;
    is_too_slow(&definitions.unwrap_err(), TWO_MINUTES);
    // The server is better now.
    fake.set_tools([tool("a")]);
    assert_eq!(count_tools(&server).await.unwrap(), 1);
}

#[tokio::test(start_paused = true)]
async fn the_program_can_give_a_list_more_time() {
    for limit in [Some(Duration::from_secs(201)), None] {
        let builder = slow_tools(10).builder().discovery_timeout(limit);
        let count = count_tools(&builder.build().unwrap()).await;
        assert_eq!(count.unwrap(), 10, "{limit:?}");
    }
    let limit = Duration::from_secs(30);
    let server = slow_tools(10).builder().discovery_timeout(limit);
    let error = count_tools(&server.build().unwrap()).await.unwrap_err();
    is_too_slow(&error, limit);
    let builder = FakeServer::new().builder();
    let error = builder.discovery_timeout(Duration::ZERO).build();
    let error = error.unwrap_err();
    assert!(error.message().contains("discovery_timeout"), "{error}");
}

/// Each caller has the limit, also the ones that wait for the first one.
#[tokio::test(start_paused = true)]
async fn many_callers_do_not_add_their_times() {
    let server = slow_tools(50).server();
    let start = Instant::now();
    let calls = (0..5).map(|_| {
        let server = server.clone();
        tokio::spawn(async move { count_tools(&server).await.unwrap_err() })
    });
    for call in calls.collect::<Vec<_>>() {
        is_too_slow(&call.await.unwrap(), TWO_MINUTES);
    }
    assert_eq!(start.elapsed(), TWO_MINUTES);
}

#[tokio::test(start_paused = true)]
async fn a_list_that_loads_again_too_slowly_leaves_the_old_one() {
    let fake = FakeServer::new().with_tools([tool("a"), tool("b")]);
    let server = fake.server();
    assert_eq!(count_tools(&server).await.unwrap(), 2);
    let fake = slow(fake, "tools/list", "tools", 50);
    let error = server.reload(&Values::new()).await.unwrap_err();
    is_too_slow(&error, TWO_MINUTES);
    assert_eq!(count_tools(&server).await.unwrap(), 2);
    drop(fake);
}

#[tokio::test(start_paused = true)]
async fn a_slow_start_does_not_take_the_time_of_the_list() {
    let fake = slow_tools(5);
    let gate = Gate::new();
    fake.stop_connects(&gate);
    let builder = fake.builder().request_timeout(None);
    let server = builder.build().unwrap();
    let count = tokio::spawn(async move { count_tools(&server).await });
    gate.arrival().await;
    tokio::time::sleep(Duration::from_secs(600)).await;
    gate.open();
    assert_eq!(count.await.unwrap().unwrap(), 5);
}

#[tokio::test(start_paused = true)]
async fn both_lists_of_skills_have_the_same_limit() {
    let limit = Duration::from_secs(50);
    let shop = Shop::new(list([]));
    let fake = slow(shop.fake.clone(), "skills/list", "skills", 9);
    let server = fake.builder().discovery_timeout(limit).build().unwrap();
    let catalog = McpSkillCatalog::new(server);
    let start = Instant::now();
    let error = catalog.skills(&SkillsSourceContext::default()).await;
    is_too_slow(&error.err().unwrap(), limit);
    assert_eq!(start.elapsed(), limit);

    // The index of the other source names archives, and each one is a request.
    let archives = (0..9).map(
        |number| json!({"type": "archive", "name": "a", "url": format!("skill://{number}.zip")}),
    );
    let index = json!({"skills": archives.collect::<Vec<_>>()}).to_string();
    let fake = FakeServer::new().on_async("resources/read", move |_| {
        let index = index.clone();
        async move {
            tokio::time::sleep(PAGE).await;
            Ok(json!({"contents": [{"uri": "skill://index.json", "text": index}]}))
        }
    });
    let server = fake.builder().discovery_timeout(limit).build().unwrap();
    let start = Instant::now();
    let error = McpSkillsSource::new(server)
        .skills(&SkillsSourceContext::default())
        .await;
    is_too_slow(&error.err().unwrap(), limit);
    assert_eq!(start.elapsed(), limit);
    assert_eq!(fake.count("resources/read"), 3);
}

/// Old skills are asked for one after the other.
#[tokio::test(start_paused = true)]
async fn skills_that_are_asked_for_again_have_the_limit_of_a_list() {
    let skills = (0..9).map(|number| kit::entry_at(&format!("skill://{number}/unit-converter/")));
    let shop = Shop::new(list_for(i64::MAX, skills));
    let shop = shop.reads(|_| Ok(kit::text("changed")));
    let limit = Duration::from_secs(50);
    let builder = shop.fake.builder().discovery_timeout(limit);
    let catalog = McpSkillCatalog::new(builder.build().unwrap());
    for skill in kit::all(&catalog).await {
        kit::load(&skill).await.unwrap_err();
    }
    let failure = McpError::rpc(kit::INTERNAL, "not now");
    let fake = shop.fake.clone().on_async("skills/get", move |params| {
        let uri = params["uri"].as_str().unwrap().to_owned();
        let failure = failure.clone();
        async move {
            tokio::time::sleep(PAGE).await;
            let root = uri.strip_suffix("SKILL.md").ok_or(failure)?;
            Ok(kit::got(kit::entry_at(root), i64::MAX))
        }
    });
    let start = Instant::now();
    let error = catalog.skills(&SkillsSourceContext::default()).await;
    is_too_slow(&error.err().unwrap(), limit);
    assert_eq!(start.elapsed(), limit);
    assert_eq!(fake.count("skills/get"), 3);
}
