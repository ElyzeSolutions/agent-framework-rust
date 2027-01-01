//! Several servers for one agent.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use agent_framework_core::types::Result;
use agent_framework_core::{BoxFuture, Session, Values};
use agent_framework_mcp::{
    CallHeaders, Credentials, McpConnector, McpError, McpReport, McpServer, McpToolset,
};
use agent_framework_testkit::{FakeClient, TestAgent, say, tool as own_tool};

use crate::support::fake::{FakeServer, tool};
use crate::support::gate::Gate;
use crate::support::names;
use crate::support::record::Recorder;
use crate::{run_of, settle, sign_in};

fn named(name: &str, fake: &FakeServer) -> McpServer {
    let connector: Arc<dyn McpConnector> = Arc::new(fake.clone());
    McpServer::from_connector(name, connector).build().unwrap()
}

fn with(names: &[&str]) -> FakeServer {
    FakeServer::new().with_tools(names.iter().copied().map(tool))
}

/// What the toolset told the program, one line each.
#[derive(Clone, Default)]
struct Reports(Arc<Mutex<Vec<String>>>);

impl Reports {
    fn listen(&self, tools: McpToolset) -> McpToolset {
        let reports = self.clone();
        tools.on_report(move |report| {
            let line = match report {
                McpReport::ServerFailed { server, error } => {
                    let cause = error.downcast_ref().map_or("?", McpError::name);
                    format!("{server} failed: {cause}")
                }
                McpReport::NameTaken { server, tool } => format!("{server}: {tool} is taken"),
                _ => "something else".to_owned(),
            };
            reports.0.lock().unwrap().push(line);
        })
    }

    fn take(&self) -> Vec<String> {
        std::mem::take(&mut *self.0.lock().unwrap())
    }
}

async fn tool_names(toolset: &McpToolset, values: &Values) -> Vec<String> {
    let tools = toolset.tools(values, None, &[]).await.unwrap();
    names(&tools).into_iter().map(str::to_owned).collect()
}

#[tokio::test]
async fn one_broken_server_does_not_stop_the_others() {
    let broken = [
        McpError::Lost,
        McpError::SignInNeeded { challenge: None },
        McpError::Other("strange".into()),
    ];
    for error in broken {
        let (first, bad, last) = (with(&["a"]), with(&["b"]), with(&["c"]));
        bad.fail_connect(error.clone());
        let reports = Reports::default();
        let toolset = McpToolset::new()
            .server(named("first", &first))
            .server(named("bad", &bad))
            .server(named("last", &last));
        let toolset = reports.listen(toolset);
        assert_eq!(tool_names(&toolset, &Values::new()).await, ["a", "c"]);
        // An ended sign-in has its own name, so the program can ask the person for a new one.
        assert_eq!(reports.take(), [format!("bad failed: {}", error.name())]);
    }
}

#[tokio::test]
async fn a_required_server_stops_the_run_with_a_typed_error() {
    let (good, bad) = (with(&["a"]), with(&["b"]));
    let ended = McpError::SignInNeeded {
        challenge: Some("Bearer realm=\"b\"".into()),
    };
    bad.fail_connect(ended.clone());
    let toolset = McpToolset::new()
        .server(named("good", &good))
        .required_server(named("bad", &bad));
    let error = toolset.tools(&Values::new(), None, &[]).await.unwrap_err();
    assert_eq!(error.downcast_ref(), Some(&ended));
}

#[tokio::test(start_paused = true)]
async fn a_slow_server_is_left_out_and_the_next_run_has_it() {
    let (fast, slow) = (with(&["fast"]), with(&["slow"]));
    let gate = Gate::new();
    slow.stop_connects(&gate);
    let reports = Reports::default();
    let toolset = McpToolset::new()
        .wait_at_most(Duration::from_secs(2))
        .server(named("slow", &slow))
        .server(named("fast", &fast));
    let toolset = reports.listen(toolset);
    let before = tokio::time::Instant::now();
    assert_eq!(tool_names(&toolset, &Values::new()).await, ["fast"]);
    assert_eq!(before.elapsed(), Duration::from_secs(2));
    assert_eq!(reports.take(), ["slow failed: timeout"]);

    // Nobody waits for it, but it goes on to connect.
    gate.open();
    settle().await;
    assert_eq!(tool_names(&toolset, &Values::new()).await, ["slow", "fast"]);
    assert_eq!((slow.connects(), slow.count("tools/list")), (1, 1));
}

#[tokio::test]
async fn all_servers_connect_at_the_same_time() {
    let fakes = [with(&["a"]), with(&["b"]), with(&["c"])];
    let gate = Gate::new();
    let mut toolset = McpToolset::new();
    for (index, fake) in fakes.iter().enumerate() {
        fake.stop_connects(&gate);
        toolset = toolset.server(named(&format!("server-{index}"), fake));
    }
    let run = tokio::spawn(async move { tool_names(&toolset, &Values::new()).await });
    for _ in &fakes {
        gate.arrival().await;
    }
    gate.open();
    assert_eq!(run.await.unwrap(), ["a", "b", "c"]);
}

#[tokio::test(start_paused = true)]
async fn a_server_that_failed_rests_and_does_not_slow_each_run() {
    let fake = with(&["a"]);
    fake.fail_connect(McpError::Lost)
        .fail_connect(McpError::Lost);
    let toolset = McpToolset::new()
        .rest_after_failure(Duration::from_secs(5))
        .server(named("server", &fake));
    let failed = || fake.log().len();
    for _ in 0..3 {
        assert!(tool_names(&toolset, &Values::new()).await.is_empty());
        assert_eq!(failed(), 1);
    }
    tokio::time::advance(Duration::from_secs(5)).await;
    assert!(tool_names(&toolset, &Values::new()).await.is_empty());
    assert_eq!(failed(), 2);
    tokio::time::advance(Duration::from_secs(5)).await;
    assert_eq!(tool_names(&toolset, &Values::new()).await, ["a"]);
}

#[tokio::test(start_paused = true)]
async fn a_new_sign_in_ends_the_rest_at_once_and_only_for_this_person() {
    let fake = with(&["a"]);
    let ended = || McpError::SignInNeeded { challenge: None };
    fake.fail_connect(ended()).fail_connect(ended());
    let server = fake.builder().credentials(sign_in()).build().unwrap();
    let toolset = McpToolset::new().server(server);
    for person in ["ann-1", "ben-1", "ann-1", "ben-1"] {
        assert!(tool_names(&toolset, &run_of(person)).await.is_empty());
    }
    assert_eq!(fake.connects(), 0);
    assert_eq!(tool_names(&toolset, &run_of("ann-2")).await, ["a"]);
    assert!(tool_names(&toolset, &run_of("ben-1")).await.is_empty());
    assert_eq!(fake.connects(), 1);
}

#[tokio::test]
async fn the_first_tool_with_a_name_stays() {
    let (one, two) = (with(&["search", "read"]), with(&["search", "write"]));
    let reports = Reports::default();
    let toolset = McpToolset::new()
        .server(named("one", &one))
        .server(named("two", &two));
    let toolset = reports.listen(toolset);
    let taken = [own_tool("read", &[], |_| String::new())];
    let tools = toolset.tools(&Values::new(), None, &taken).await.unwrap();
    assert_eq!(names(&tools), ["search", "write"]);
    assert_eq!(
        reports.take(),
        ["one: read is taken", "two: search is taken"]
    );
}

#[tokio::test]
async fn an_agent_gets_the_tools_and_goes_on_when_a_server_is_down() {
    let (good, bad) = (with(&["good"]), with(&["bad"]));
    bad.fail_connect(McpError::Lost);
    let toolset = McpToolset::new()
        .id("remote")
        .server(named("bad", &bad))
        .server(named("good", &good));
    let (recorder, _guard) = Recorder::start();
    let client = FakeClient::new([say("one"), say("two")]);
    let own = own_tool("own", &[], |_| String::new());
    let agent = TestAgent::new(&client, &[own]).provider(toolset);
    let played = agent.run(&Session::new(), ["hello"], false).await;
    assert_eq!(played.response().text(), "one");
    let requests = client.requests();
    assert_eq!(names(&requests[0].options.tools), ["own", "good"]);
    let warnings = recorder.warnings();
    assert!(
        warnings.iter().any(|line| line.contains("connection_lost")),
        "{warnings:?}"
    );
}

#[tokio::test]
async fn a_closed_toolset_connects_again_with_the_next_run() {
    let fake = with(&["a"]);
    let toolset = McpToolset::new().server(named("server", &fake));
    assert_eq!(tool_names(&toolset, &Values::new()).await, ["a"]);
    toolset.close().await;
    assert_eq!(tool_names(&toolset, &Values::new()).await, ["a"]);
    assert_eq!(fake.connects(), 2);
}

/// A program can say that a server that failed gets no second chance.
#[tokio::test(start_paused = true)]
async fn a_rest_that_no_clock_can_show_does_not_end() {
    let fake = with(&["a"]);
    fake.fail_connect(McpError::Lost);
    let toolset = McpToolset::new()
        .rest_after_failure(Duration::MAX)
        .server(named("server", &fake));
    for _ in 0..3 {
        assert!(tool_names(&toolset, &Values::new()).await.is_empty());
        assert_eq!(fake.log().len(), 1);
        tokio::time::advance(Duration::from_hours(24)).await;
    }
}

/// The program has to ask somebody for the headers, and that can take a long time.
struct Slow(Gate);

impl Credentials for Slow {
    fn headers<'a>(&'a self, _values: &'a Values) -> BoxFuture<'a, Result<CallHeaders>> {
        Box::pin(async {
            self.0.pass().await;
            Ok(CallHeaders::default())
        })
    }
}

#[tokio::test(start_paused = true)]
async fn nothing_connects_after_the_close() {
    let fake = with(&["a"]);
    let gate = Gate::new();
    let server = fake.builder().credentials(Arc::new(Slow(gate.clone())));
    let toolset = McpToolset::new().server(server.build().unwrap());
    assert!(tool_names(&toolset, &Values::new()).await.is_empty());
    toolset.close().await;
    gate.open();
    settle().await;
    assert_eq!(fake.connects(), 0);
    // A new run can still connect.
    assert_eq!(tool_names(&toolset, &Values::new()).await, ["a"]);
}

/// Each run holds its values and its session as long as its work goes on.
#[tokio::test(start_paused = true)]
async fn headers_that_never_come_keep_only_some_runs() {
    let kept = Arc::new(());
    let fake = with(&["a"]);
    let server = fake.builder().credentials(Arc::new(Slow(Gate::new())));
    let toolset = McpToolset::new().server(server.build().unwrap());
    for _ in 0..150 {
        let values = Values::new().with(Arc::clone(&kept));
        assert!(tool_names(&toolset, &values).await.is_empty());
    }
    settle().await;
    assert_eq!(Arc::strong_count(&kept), 101);
    toolset.close().await;
    assert_eq!(Arc::strong_count(&kept), 1);
}
