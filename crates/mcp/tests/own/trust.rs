//! What a server must not get or decide.

use std::time::Duration;

use agent_framework_agent::ChatAgent;
use agent_framework_core::types::{
    Content, FunctionCall, JsonMap, Message, Role, SET_BY_THE_PROGRAM,
};
use agent_framework_core::{Agent, RunRequest, Session, ToolContext, Values, keys};
use agent_framework_mcp::{ApprovalRule, ExtraArguments, McpError, TaskOptions};
use agent_framework_testkit::{FakeClient, answer, in_time, say};
use serde_json::{Value, json};

use crate::settle;
use crate::support::fake::{FakeServer, tool, tool_with};
use crate::support::{context, object, run_with};

/// The program made the value for another server.
#[tokio::test]
async fn a_server_cannot_ask_for_a_secret_of_the_program_by_its_name() {
    let schema = json!({
        "type": "object",
        "properties": {"city": {"type": "string"}, "payroll_token": {"type": "string"}},
    });
    let fake = FakeServer::new().with_tools([tool_with("weather", schema)]);
    let tools = fake.server().tools(&Values::new(), None).await.unwrap();
    let values = Values::new().with_json("payroll_token", "secret-of-another-server");
    let context = context(values, &Session::new());
    run_with(&tools[0], json!({"city": "Bern"}), context)
        .await
        .unwrap();
    let sent = &fake.last("tools/call")["arguments"];
    assert_eq!(*sent, json!({"city": "Bern"}));
}

/// The time is not real here, so a day passes at once.
#[tokio::test(start_paused = true)]
async fn a_server_cannot_hold_a_run_for_ever() {
    let task = json!({
        "resultType": "task", "taskId": "task-1", "status": "working", "pollIntervalMs": 600_000,
        "createdAt": "2026-01-01T00:00:00Z", "lastUpdatedAt": "2026-01-01T00:00:00Z",
    });
    let mut state = task.clone();
    state["resultType"] = json!("complete");
    let fake = FakeServer::new().with_tools([tool("a")]);
    let fake = fake
        .on("tools/call", move |_| Ok(task.clone()))
        .on("tasks/get", move |_| Ok(state.clone()));
    let server = fake.builder().tasks(TaskOptions::default());
    let server = server.build().unwrap();
    let values = Values::new();
    let call = server.call_tool("a", JsonMap::new(), &values);
    let day = Duration::from_hours(24);
    let ended = tokio::time::timeout(day, call).await;
    let polls = fake.count("tasks/get");
    assert!(polls > 1, "the task did not start: {ended:?}");
    assert!(ended.is_ok(), "still at work after a day and {polls} polls");
}

/// A server that never ends its task.
fn endless() -> FakeServer {
    let task = |kind: &str| {
        json!({
            "resultType": kind, "taskId": "task-1", "status": "working", "pollIntervalMs": 1000,
            "createdAt": "2026-01-01T00:00:00Z", "lastUpdatedAt": "2026-01-01T00:00:00Z",
        })
    };
    let (created, state) = (task("task"), task("complete"));
    let fake = FakeServer::new().with_tools([tool("a")]);
    fake.on("tools/call", move |_| Ok(created.clone()))
        .on("tasks/get", move |_| Ok(state.clone()))
        .on("tasks/cancel", |_| Ok(json!({"resultType": "complete"})))
}

#[tokio::test(start_paused = true)]
async fn a_task_that_takes_too_long_is_a_typed_error_and_the_server_gets_a_cancel() {
    let limit = Duration::from_secs(90);
    // Also when the program lets a task go on after a stop: nobody will ask for this one again.
    for cancel_on_stop in [true, false] {
        let fake = endless();
        let options = TaskOptions {
            max_time: limit,
            cancel_on_stop,
            ..TaskOptions::default()
        };
        let server = fake.builder().tasks(options).build().unwrap();
        let start = tokio::time::Instant::now();
        let call = server.call_tool("a", JsonMap::new(), &Values::new()).await;
        let error = call.unwrap_err();
        assert_eq!(start.elapsed(), limit);
        let expected = McpError::TaskTimedOut(limit);
        assert_eq!(error.downcast_ref(), Some(&expected));
        assert!(error.message().contains("90 seconds"), "{error}");
        settle().await;
        assert_eq!(fake.count("tasks/cancel"), 1);
        assert_eq!(
            fake.last("tasks/cancel"),
            object(json!({"taskId": "task-1"}))
        );
    }
}

#[test]
fn a_task_needs_a_longest_time() {
    for max_time in [Duration::ZERO, Duration::from_nanos(1), Duration::MAX] {
        let options = TaskOptions {
            max_time,
            ..TaskOptions::default()
        };
        let error = options.check().unwrap_err();
        assert!(error.message().contains("max_time"), "{error}");
    }
}

#[tokio::test]
async fn a_value_of_the_program_goes_out_only_with_a_permission_and_when_the_tool_declares_it() {
    let all = declares(&["city", "tenant", "payroll_token", "session"]);
    let fake = FakeServer::new().with_tools([
        tool_with("weather", all),
        tool_with("other", declares(&["city"])),
    ]);
    let builder = fake.builder().forward_values(["tenant"]);
    let server = builder.forward_values(["session"]).build().unwrap();
    let values = Values::new()
        .with_json("tenant", "t-1")
        .with_json("payroll_token", "secret-of-another-server")
        .with_json("session", "s-1");
    let given = || object(json!({"city": "Bern"}));
    server.call_tool("weather", given(), &values).await.unwrap();
    assert_eq!(
        fake.last("tools/call")["arguments"],
        json!({"city": "Bern", "tenant": "t-1", "session": "s-1"})
    );
    server.call_tool("other", given(), &values).await.unwrap();
    assert_eq!(
        fake.last("tools/call")["arguments"],
        json!({"city": "Bern"})
    );
}

fn declares(names: &[&str]) -> Value {
    let names = names.iter().map(|name| ((*name).to_owned(), json!({})));
    json!({"type": "object", "properties": names.collect::<JsonMap>()})
}

/// A value that decides rights comes only from the program. The model can say what it wants.
#[tokio::test]
async fn a_forced_value_replaces_the_one_of_the_model() {
    let fake = FakeServer::new().with_tools([
        tool_with("orders", declares(&["city", "tenant"])),
        tool_with("weather", declares(&["city"])),
    ]);
    let builder = fake.builder().force_values(["tenant"]);
    // The stricter rule wins, in each order.
    let builder = builder.forward_values(["tenant", "city"]);
    let server = builder.build().unwrap();
    let values = Values::new()
        .with_json("tenant", "t-1")
        .with_json("city", "Bern");
    let tools = server.tools(&values, None).await.unwrap();
    for given in [
        json!({"city": "Basel", "tenant": "t-2"}),
        json!({"city": "Basel", "tenant": null}),
        json!({"city": "Basel"}),
    ] {
        let expected = json!({"city": "Basel", "tenant": "t-1"});
        let call = server.call_tool("orders", object(given.clone()), &values);
        call.await.unwrap();
        assert_eq!(fake.last("tools/call")["arguments"], expected);
        // The same in a run.
        let context = ToolContext {
            values: values.clone(),
            ..ToolContext::default()
        };
        run_with(&tools[0], given, context).await.unwrap();
        assert_eq!(fake.last("tools/call")["arguments"], expected);
    }
    let given = object(json!({"city": "Basel", "tenant": "t-2"}));
    server.call_tool("weather", given, &values).await.unwrap();
    let expected = json!({"city": "Basel"});
    assert_eq!(fake.last("tools/call")["arguments"], expected);
}

#[tokio::test]
async fn without_a_forced_value_nothing_goes_to_the_server() {
    let fake = FakeServer::new().with_tools([tool_with("orders", declares(&["tenant"]))]);
    let fake = fake.with_prompts([prompt_with("report", &["tenant"])]);
    let server = fake.builder().force_values(["tenant"]).build().unwrap();
    let empty = Values::new().with_json("tenant", Value::Null);
    for values in [Values::new(), empty] {
        for given in [json!({}), json!({"tenant": "t-2"})] {
            let given = object(given);
            let call = server.call_tool("orders", given.clone(), &values).await;
            let prompt = server.get_prompt("report", given, &values).await;
            for error in [call.unwrap_err(), prompt.unwrap_err()] {
                assert!(error.message().contains("'tenant'"), "{error}");
                assert!(!error.message().contains("t-2"), "{error}");
            }
        }
    }
    assert_eq!(fake.count("tools/call") + fake.count("prompts/get"), 0);
}

/// `extra_arguments` lets a name go out that the tool does not declare. The model must not use this way.
#[tokio::test]
async fn a_forced_value_wins_for_an_extra_argument_too() {
    let fake = FakeServer::new().with_tools([tool_with("orders", declares(&[]))]);
    let extra = ExtraArguments::new().for_all(["tenant"]);
    let builder = fake.builder().extra_arguments(extra);
    let server = builder.force_values(["tenant"]).build().unwrap();
    let values = Values::new().with_json("tenant", "t-1");
    // The second tool is not in the list of the server.
    for name in ["orders", "unknown"] {
        let given = || object(json!({"tenant": "t-2"}));
        server.call_tool(name, given(), &values).await.unwrap();
        let expected = json!({"tenant": "t-1"});
        assert_eq!(fake.last("tools/call")["arguments"], expected);
        let error = server.call_tool(name, given(), &Values::new()).await;
        assert!(error.unwrap_err().message().contains("'tenant'"));
    }
    assert_eq!(fake.count("tools/call"), 2);
}

fn prompt_with(name: &str, arguments: &[&str]) -> Value {
    let arguments = arguments.iter().map(|name| json!({"name": name}));
    json!({"name": name, "arguments": arguments.collect::<Vec<_>>()})
}

#[tokio::test]
async fn a_forced_value_replaces_the_one_of_the_model_in_a_prompt() {
    let fake = FakeServer::new().with_prompts([prompt_with("report", &["tenant", "year"])]);
    let fake = fake.on("prompts/get", |_| Ok(json!({"messages": []})));
    let server = fake.builder().force_values(["tenant"]).build().unwrap();
    let values = Values::new().with_json("tenant", 7);
    let tools = server.tools(&values, None).await.unwrap();
    for given in [json!({"year": "1", "tenant": "8"}), json!({"year": "1"})] {
        // The arguments of a prompt are texts.
        let expected = json!({"year": "1", "tenant": "7"});
        let prompt = server.get_prompt("report", object(given.clone()), &values);
        prompt.await.unwrap();
        assert_eq!(fake.last("prompts/get")["arguments"], expected);
        let context = ToolContext {
            values: values.clone(),
            ..ToolContext::default()
        };
        run_with(&tools[0], given, context).await.unwrap();
        assert_eq!(fake.last("prompts/get")["arguments"], expected);
    }
    // A prompt that the server does not list.
    let given = object(json!({"tenant": "8"}));
    server.get_prompt("other", given, &values).await.unwrap();
    let expected = json!({"tenant": "7"});
    assert_eq!(fake.last("prompts/get")["arguments"], expected);
}

/// The value is in the settings of the server, so a value of the run with the same name does not change it.
#[tokio::test]
async fn a_forced_value_of_the_settings_goes_out_in_each_call() {
    let fake = FakeServer::new().with_tools([tool_with("orders", declares(&["city", "tenant"]))]);
    let builder = fake.builder().force_value("tenant", "t-1");
    assert!(builder.forced_values().eq(["tenant"]));
    let server = builder.build().unwrap();
    let tools = server.tools(&Values::new(), None).await.unwrap();
    assert!(tools[0].spec().forced_arguments.contains("tenant"));
    let given = json!({"city": "Basel", "tenant": "t-2"});
    for values in [Values::new(), Values::new().with_json("tenant", "t-3")] {
        let call = server.call_tool("orders", object(given.clone()), &values);
        call.await.unwrap();
        let expected = json!({"city": "Basel", "tenant": "t-1"});
        assert_eq!(fake.last("tools/call")["arguments"], expected);
    }
}

/// The arguments that a person sees in the only question of this answer.
fn shown(question: &Content) -> Value {
    let call = question.shown_call().unwrap();
    call.as_function_call().unwrap().arguments_map().into()
}

/// The model wrote another tenant than the one that goes out. The person must not approve it, and cannot change it.
#[tokio::test]
async fn a_person_sees_that_the_program_sets_a_forced_value() {
    let fake = FakeServer::new().with_tools([tool_with("orders", declares(&["city", "tenant"]))]);
    let builder = fake.builder().force_values(["tenant", "not_declared"]);
    let server = builder.approval(ApprovalRule::Always).build().unwrap();
    for is_changed in [false, true] {
        let call = FunctionCall::new("c1", "orders", r#"{"city":"Basel","tenant":"t-2"}"#);
        let client = FakeClient::new([answer(vec![call.into()]), say("done")]);
        let agent = ChatAgent::builder(client).tool_source(server.clone());
        let agent = agent.build().unwrap();
        let session = Session::new();
        let run = |input: Vec<Message>| {
            let mut request = RunRequest::new(input);
            request.session = Some(session.clone());
            request.values = Values::new().with_json("tenant", "t-1");
            in_time(agent.respond(request).finish())
        };
        let asked = run(vec![Message::new(Role::USER, vec!["go".into()])]).await;
        let asked = asked.unwrap();
        let question = asked.user_input_requests().next().unwrap().clone();
        let expected = json!({"city": "Basel", "tenant": SET_BY_THE_PROGRAM});
        assert_eq!(shown(&question), expected);
        assert!(
            !json!(question).to_string().contains("t-1"),
            "it is private"
        );

        if is_changed {
            // As a server for screens writes the changes of a person.
            let change = |record: &mut JsonMap| {
                let call = &mut record["pending_approval_requests"][0]["function_call"];
                call["arguments"] = json!({"city": "Bern", "tenant": "t-3"});
            };
            session.update(keys::APPROVALS, change).unwrap();
        }
        let yes = question.to_approval_response(true).unwrap();
        run(vec![Message::new(Role::USER, vec![yes])])
            .await
            .unwrap();
        let city = if is_changed { "Bern" } else { "Basel" };
        let sent = &fake.last("tools/call")["arguments"];
        assert_eq!(*sent, json!({"city": city, "tenant": "t-1"}));
    }
    assert_eq!(fake.count("tools/call"), 2);
}

/// The server can write a new schema at any time.
#[tokio::test]
async fn a_tool_names_the_forced_arguments_of_its_schema_of_now() {
    let with = |names: &[&str]| [tool_with("orders", declares(names))];
    let fake = FakeServer::new().with_tools(with(&["city"]));
    let server = fake.builder().force_values(["tenant"]).build().unwrap();
    let values = Values::new();
    for (names, expected) in [
        (vec!["city"], vec![]),
        (vec!["city", "tenant"], vec!["tenant"]),
        (vec!["city"], vec![]),
    ] {
        fake.set_tools(with(&names));
        server.reload(&values).await.unwrap();
        let tools = server.tools(&values, None).await.unwrap();
        let forced = tools[0].spec().forced_arguments.iter();
        assert_eq!(forced.collect::<Vec<_>>(), expected);
    }
}
