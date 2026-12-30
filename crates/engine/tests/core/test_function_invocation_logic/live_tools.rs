//! A tool can add tools to its run and remove them. The next model call has them.

use std::sync::{Arc, Mutex};

use agent_framework_core::types::{ChatResponse, Content, JsonMap};
use agent_framework_core::{
    ChatContext, LiveTools, Middleware, MiddlewareSet, Session, Tool, ToolCall, ToolChoice,
    ToolContext, ToolError, ToolMode, from_fn,
};
use agent_framework_testkit::{
    FakeClient, Play, Reply, answer, kinds, options, results, say, tool,
};
use serde_json::json;

use super::empty_call;

/// A tool that changes the tools of its run.
fn loader(
    name: &str,
    text: &'static str,
    change: impl Fn(&LiveTools) + Send + Sync + 'static,
) -> Tool {
    let schema = json!({"type": "object", "properties": {}});
    Tool::with_schema(name, "", schema, move |_: JsonMap, context: ToolContext| {
        change(&context.tools);
        std::future::ready(text)
    })
}

fn factorial() -> Tool {
    let schema =
        json!({"type": "object", "properties": {"n": {"type": "integer"}}, "required": ["n"]});
    Tool::with_schema("factorial", "", schema, |_: JsonMap, _| {
        std::future::ready("120")
    })
}

fn load_math(math: &Tool) -> Tool {
    let math = math.clone();
    loader("load_math", "loaded", move |tools| {
        tools.add(std::slice::from_ref(&math)).unwrap();
    })
}

fn factorial_call(id: &str) -> Content {
    Content::function_call(id, "factorial", r#"{"n": 5}"#)
}

/// One call after the other, and then a text.
fn client(calls: impl IntoIterator<Item = Content>) -> FakeClient {
    let answers = calls.into_iter().map(|call| answer(vec![call]));
    FakeClient::new(answers).then(say("done"))
}

fn play(client: &FakeClient, tools: &[Tool], model_calls: u32) -> Play {
    Play::new(client, options(tools)).config(|config| config.limits.model_calls = model_calls)
}

/// The names of the tools of each request.
fn names(client: &FakeClient) -> Vec<Vec<String>> {
    let requests = client.requests().into_iter();
    let names = |tools: &[Tool]| tools.iter().map(|tool| tool.name().to_owned()).collect();
    requests
        .map(|request| names(&request.options.tools))
        .collect()
}

#[tokio::test]
async fn test_context_exposes_live_tools() {
    let seen: Arc<Mutex<Vec<String>>> = Arc::default();
    let log = Arc::clone(&seen);
    let inspect = loader("inspect_tools", "inspected", move |tools| {
        let names = tools
            .snapshot()
            .into_iter()
            .map(|tool| tool.name().to_owned());
        log.lock().unwrap().extend(names);
    });
    let client = client([empty_call("1", "inspect_tools")]);
    play(&client, &[inspect], 2).whole().await.unwrap();
    assert_eq!(*seen.lock().unwrap(), ["inspect_tools"]);
}

#[tokio::test]
async fn test_add_tools_available_next_iteration() {
    let math = factorial();
    let client = client([empty_call("1", "load_math"), factorial_call("2")]);
    let response = play(&client, &[load_math(&math)], 3)
        .whole()
        .await
        .unwrap()
        .response;
    assert_eq!(math.call_count(), 1);
    assert_eq!(response.messages.last().unwrap().text(), "done");
}

#[tokio::test]
async fn test_add_tools_model_sees_added_tools_in_options() {
    let client = client([empty_call("1", "load_math"), factorial_call("2")]);
    play(&client, &[load_math(&factorial())], 3)
        .whole()
        .await
        .unwrap();
    let names = names(&client);
    assert_eq!(names[0], ["load_math"]);
    assert_eq!(names[1], ["load_math", "factorial"]);
}

#[tokio::test]
async fn test_remove_tools_next_iteration() {
    let weather = tool("get_weather", &["location"], |_| "sunny".to_owned());
    let drop = loader("drop_weather", "removed", |tools| {
        tools.remove(&["get_weather"]);
    });
    let client = client([empty_call("1", "drop_weather")]);
    play(&client, &[weather, drop], 3).whole().await.unwrap();
    let names = names(&client);
    assert_eq!(names[0], ["get_weather", "drop_weather"]);
    assert_eq!(names[1], ["drop_weather"]);
}

#[tokio::test]
async fn test_add_tools_does_not_mutate_caller_tools_list() {
    let tools = vec![load_math(&factorial())];
    let options = options(&tools);
    let client = client([empty_call("1", "load_math")]);
    Play::new(&client, options.clone()).whole().await.unwrap();
    assert_eq!(options.tools.len(), 1);
    assert!(options.tools[0].is_same(&tools[0]));
}

#[tokio::test]
async fn test_add_tools_persists_across_iterations() {
    let client = client([
        empty_call("1", "load_math"),
        factorial_call("2"),
        factorial_call("3"),
    ]);
    play(&client, &[load_math(&factorial())], 4)
        .whole()
        .await
        .unwrap();
    let names = names(&client);
    assert!(names[1].contains(&"factorial".to_owned()));
    assert!(names[2].contains(&"factorial".to_owned()));
}

#[tokio::test]
async fn test_add_tools_through_function_middleware() {
    let math = factorial();
    let pass = from_fn(|call: &mut ToolCall, next| Box::pin(async move { next.run(call).await }));
    let client = client([empty_call("1", "load_math"), factorial_call("2")]);
    let play = play(&client, &[load_math(&math)], 3);
    play.middleware(MiddlewareSet::new().with_tool(pass))
        .whole()
        .await
        .unwrap();
    assert_eq!(math.call_count(), 1);
}

type Log = Arc<Mutex<Vec<String>>>;

/// Writes `label-before-tool` and `label-after-tool`. The tool `late_tool` gets a fixed result when it is blocked.
fn policy(label: &'static str, is_blocked: bool, log: &Log) -> MiddlewareSet {
    let log = Arc::clone(log);
    MiddlewareSet::new().with_tool(from_fn(move |call: &mut ToolCall, next| {
        let log = Arc::clone(&log);
        Box::pin(async move {
            let name = call.tool().name().to_owned();
            log.lock().unwrap().push(format!("{label}-before-{name}"));
            if is_blocked && name == "late_tool" {
                call.output = Some(vec![Content::text("blocked by policy")]);
            } else {
                next.run(call).await?;
            }
            log.lock().unwrap().push(format!("{label}-after-{name}"));
            Ok(())
        })
    }))
}

fn late_tool() -> Tool {
    tool("late_tool", &[], |_| "target completed".to_owned())
}

#[tokio::test]
async fn test_add_tools_respects_function_middleware() {
    for is_streamed in [false, true] {
        for is_allowed in [false, true] {
            let log = Log::default();
            let late = late_tool();
            let added = late.clone();
            let load = loader("load_tool", "target loaded", move |tools| {
                tools.add(std::slice::from_ref(&added)).unwrap();
            });
            let client = client([empty_call("1", "load_tool"), empty_call("2", "late_tool")]);
            let policy = policy("agent", !is_allowed, &log);
            let play = play(&client, &[load], 3).config(|config| config.middleware.extend(policy));
            let played = play.run(is_streamed).await;
            let log = log.lock().unwrap();
            let seen: Vec<_> = log.iter().filter(|line| line.contains("before")).collect();
            assert_eq!(seen, ["agent-before-load_tool", "agent-before-late_tool"]);
            assert_eq!(late.call_count(), u32::from(is_allowed));
            let messages = &played.response().messages;
            let last = if is_allowed {
                "target completed"
            } else {
                "blocked by policy"
            };
            assert_eq!(results(messages), [("1", "target loaded"), ("2", last)]);
            assert_eq!(messages.last().unwrap().text(), "done");
        }
    }
}

/// `second_loader` puts `late_tool` beside the other tools or in their place. It can fail after that.
fn second_loader(late: &Tool, replaces: bool, fails: bool) -> Tool {
    let late = late.clone();
    let schema = json!({"type": "object", "properties": {}});
    Tool::with_schema(
        "second_loader",
        "",
        schema,
        move |_: JsonMap, context: ToolContext| {
            if replaces {
                let all = context.tools.snapshot();
                context
                    .tools
                    .remove(&all.iter().map(Tool::name).collect::<Vec<_>>());
            }
            context.tools.add(std::slice::from_ref(&late)).unwrap();
            let failure = || ToolError::message("loader failed after updating tools");
            std::future::ready(if fails {
                Err(failure())
            } else {
                Ok("target loaded")
            })
        },
    )
}

fn first_loader(second: Tool) -> Tool {
    loader("first_loader", "second loader loaded", move |tools| {
        assert_eq!(tools.snapshot().len(), 1);
        tools.add(std::slice::from_ref(&second)).unwrap();
    })
}

/// What a request says: the tool choice, the conversation and the names of the tools.
type Seen = (Option<ToolMode>, Option<String>, Vec<String>);

/// Writes down each request.
fn observe(seen: &Arc<Mutex<Vec<Seen>>>) -> impl Middleware<ChatContext> + use<> {
    let requests = Arc::clone(seen);
    from_fn(move |context: &mut ChatContext, next| {
        let options = &context.request.options;
        let names = options.tools.iter().map(|tool| tool.name().to_owned());
        let mode = options.tool_choice.as_ref().map(|choice| choice.mode);
        let entry = (mode, options.conversation_id.clone(), names.collect());
        requests.lock().unwrap().push(entry);
        Box::pin(async move { next.run(context).await })
    })
}

/// What both policies write when these tools run.
fn policy_lines(calls: [&str; 4], fails: bool) -> Vec<String> {
    let mut lines = Vec::new();
    for name in calls {
        lines.extend([format!("agent-before-{name}"), format!("run-before-{name}")]);
        if name != "second_loader" || !fails {
            lines.extend([format!("run-after-{name}"), format!("agent-after-{name}")]);
        }
    }
    lines
}

async fn second_generation(is_streamed: bool, transition: &str, replaces: bool, outcome: &str) {
    let case = format!("{is_streamed} {transition} {replaces} {outcome}");
    let fails = outcome == "loader-failed";
    let late = late_tool();
    let tools = [first_loader(second_loader(&late, replaces, fails))];
    let calls = ["first_loader", "second_loader", "late_tool", "late_tool"];
    let mut answers: Vec<ChatResponse> = calls
        .iter()
        .zip(["1", "2", "3", "4"])
        .map(|(name, id)| answer(vec![empty_call(id, name)]))
        .collect();
    answers.push(say("done"));
    if transition == "conversation" {
        for (place, answer) in answers.iter_mut().enumerate() {
            answer.conversation_id = Some(format!("conversation-{}", place + 1));
        }
    }
    let client = FakeClient::new(answers.into_iter().map(Reply::from));
    let log = Log::default();
    let seen: Arc<Mutex<Vec<Seen>>> = Arc::default();
    let outer = policy("agent", false, &log).with_chat(observe(&seen));
    let inner = policy("run", outcome != "allowed", &log);
    let session = Session::new();
    let mut options = options(&tools);
    let is_required = transition == "required";
    if is_required {
        options.tool_choice = Some(ToolChoice::REQUIRED);
    }
    let play = Play::new(&client, options)
        .session(&session)
        .middleware(inner);
    let played = play.config(|config| {
        config.limits.model_calls = 5;
        config.middleware.extend(outer);
    });
    let played = played.run(is_streamed).await;

    assert_eq!(*log.lock().unwrap(), policy_lines(calls, fails), "{case}");
    assert_eq!(
        late.call_count(),
        if outcome == "allowed" { 2 } else { 0 },
        "{case}"
    );
    let messages = &played.response().messages;
    let last = if outcome == "allowed" {
        "target completed"
    } else {
        "blocked by policy"
    };
    let second = if fails {
        "Error: Function failed."
    } else {
        "target loaded"
    };
    let expected = [
        ("1", "second loader loaded"),
        ("2", second),
        ("3", last),
        ("4", last),
    ];
    assert_eq!(results(messages), expected, "{case}");
    if is_streamed {
        let shown = played.contents().filter_map(Content::as_function_result);
        let shown: Vec<_> = shown
            .map(|result| (result.call_id.as_str(), result.text()))
            .collect();
        assert_eq!(shown, expected, "{case}");
    }
    assert_eq!(messages.last().unwrap().text(), "done", "{case}");

    let seen = seen.lock().unwrap();
    let auto = Some(ToolMode::Auto);
    let modes: Vec<_> = seen.iter().map(|(mode, _, _)| *mode).collect();
    let required = [Some(ToolMode::Required), None, None, None, None];
    assert_eq!(
        modes,
        if is_required { required } else { [auto; 5] },
        "{case}"
    );
    let ids: Vec<_> = seen.iter().map(|(_, id, _)| id.clone()).collect();
    let is_kept = transition == "conversation";
    let id = |number: usize| (is_kept && number > 0).then(|| format!("conversation-{number}"));
    assert_eq!(ids, (0..5).map(id).collect::<Vec<_>>(), "{case}");
    let names: Vec<_> = seen.iter().map(|(_, _, names)| names.join(" ")).collect();
    let all = if replaces {
        "late_tool"
    } else {
        "first_loader second_loader late_tool"
    };
    assert_eq!(
        names,
        ["first_loader", "first_loader second_loader", all, all, all],
        "{case}"
    );
    let id = is_kept.then(|| json!("conversation-5"));
    assert_eq!(session.service_id(), id, "{case}");
}

#[tokio::test]
async fn test_second_generation_tools_preserve_middleware_across_iterations() {
    for is_streamed in [false, true] {
        for transition in ["none", "required", "conversation"] {
            for replaces in [false, true] {
                for outcome in ["blocked", "allowed", "loader-failed"] {
                    second_generation(is_streamed, transition, replaces, outcome).await;
                }
            }
        }
    }
}

#[tokio::test]
async fn test_second_generation_tools_keep_shared_options_and_middleware_isolated() {
    for is_streamed in [false, true] {
        let late = late_tool();
        let log = Log::default();
        let mut shared = options(&[first_loader(second_loader(&late, false, false))]);
        shared.tool_choice = Some(ToolChoice::REQUIRED);
        let runs = [
            (policy("first", true, &log), "blocked by policy"),
            (policy("second", false, &log), "target completed"),
            (MiddlewareSet::new(), "target completed"),
        ];
        for (middleware, expected) in runs {
            let calls = [
                ("1", "first_loader"),
                ("2", "second_loader"),
                ("3", "late_tool"),
            ];
            let client = client(calls.map(|(id, name)| empty_call(id, name)));
            let play = Play::new(&client, shared.clone()).middleware(middleware);
            let play = play.config(|config| config.limits.model_calls = 4);
            let played = play.run(is_streamed).await;
            let results = results(&played.response().messages);
            assert_eq!(results.last(), Some(&("3", expected)));
            assert_eq!(shared.tools.len(), 1);
            assert_eq!(shared.tool_choice, Some(ToolChoice::REQUIRED));
        }
        assert_eq!(late.call_count(), 2);
        let log = log.lock().unwrap();
        let seen: Vec<_> = log
            .iter()
            .filter(|line| line.contains("-before-"))
            .collect();
        let expected = ["first", "second"].iter().flat_map(|label| {
            let names = ["first_loader", "second_loader", "late_tool"];
            names.map(|name| format!("{label}-before-{name}"))
        });
        assert!(seen.into_iter().eq(&expected.collect::<Vec<_>>()));
    }
}

#[tokio::test]
async fn test_add_tools_with_approval_required_tool() {
    let secure = tool("secure_tool", &["value"], |_| "secure".to_owned()).needs_approval();
    let added = secure.clone();
    let load = loader("load_secure", "loaded", move |tools| {
        tools.add(std::slice::from_ref(&added)).unwrap();
    });
    let second = Content::function_call("2", "secure_tool", r#"{"value": "x"}"#);
    let client = client([empty_call("1", "load_secure"), second]);
    let response = play(&client, &[load], 3).whole().await.unwrap().response;
    assert_eq!(
        kinds(&response.messages).last(),
        Some(&"function_approval_request")
    );
    assert_eq!(secure.call_count(), 0);
}

#[tokio::test]
async fn test_add_tools_streaming() {
    let math = factorial();
    let client = client([empty_call("1", "load_math"), factorial_call("2")]);
    let played = play(&client, &[load_math(&math)], 3).stream().await;
    assert_eq!(played.response().messages.last().unwrap().text(), "done");
    assert_eq!(math.call_count(), 1);
}

fn plain(name: &str) -> Tool {
    tool(name, &["x"], |_| String::new())
}

fn live_names(tools: &LiveTools) -> Vec<String> {
    tools
        .snapshot()
        .iter()
        .map(|tool| tool.name().to_owned())
        .collect()
}

#[test]
fn test_add_tools_duplicate_same_object_is_noop() {
    let dup = plain("dup");
    let tools = LiveTools::new(vec![dup.clone()]);
    tools.add(&[dup]).unwrap();
    assert_eq!(live_names(&tools), ["dup"]);
}

#[test]
fn test_add_tools_duplicate_name_different_object_raises() {
    let tools = LiveTools::new(vec![plain("dup")]);
    assert!(tools.add(&[plain("dup")]).is_err());
}

#[test]
fn test_add_tools_batch_with_duplicate_is_atomic() {
    let existing = plain("existing");
    let tools = LiveTools::new(vec![existing.clone()]);
    assert!(tools.add(&[plain("fresh"), plain("existing")]).is_err());
    let left = tools.snapshot();
    assert_eq!(left.len(), 1);
    assert!(left[0].is_same(&existing));
}

#[test]
fn test_remove_tools_by_name_and_object() {
    let (a, b) = (plain("a"), plain("b"));
    let tools = LiveTools::new(vec![a, b.clone()]);
    tools.remove(&["a"]);
    assert_eq!(live_names(&tools), ["b"]);
    tools.remove(&[b.name()]);
    assert_eq!(live_names(&tools), [""; 0]);
}

#[test]
fn test_remove_tools_unknown_name_is_noop() {
    let tools = LiveTools::new(vec![plain("a")]);
    tools.remove(&["nonexistent"]);
    assert_eq!(live_names(&tools), ["a"]);
}
