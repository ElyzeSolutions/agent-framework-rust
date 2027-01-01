//! The routes and the tool of a workflow, and what an app does with a workflow that it cannot take.

use std::sync::Arc;
use std::time::Duration;

use agent_framework_azurefunctions::{
    AppSettings, FunctionApp, HttpRequest, RoutePrefix, WorkflowLinks, WorkflowOptions,
};
use agent_framework_core::types::Content;
use agent_framework_durable::backend::RunPhase;
use agent_framework_durable::workflow::WorkflowPlace;
use agent_framework_durable::{AddressVersion, Polling};
use agent_framework_testkit::Logs;
use agent_framework_workflows::{Context, DataType, Executor, Workflow};
use http::Method;
use serde_json::{Value, json};

use crate::host::functions;
use crate::stage::{
    Notes, Stage, Todo, app_as, asking, broken, echo, echoing, gate, inside, json_of, made, node,
    respond, single, stage, start, state, status,
};

const NAME: &str = "orders";

fn begin(body: &str, id: &str) -> HttpRequest {
    start(NAME, body.to_owned()).with_query("runId", id)
}

/// A client that gets no answer sends its request again. That starts no second run.
#[tokio::test]
async fn a_request_that_comes_twice_starts_one_run() {
    let notes = Notes::default();
    let kept = notes.clone();
    let host = stage(move || single(NAME, &echo("echo", &kept)));
    assert_eq!(host.start(NAME, &begin("1", "order-7")).await.status, 202);
    host.work().await;

    let (code, body) = json_of(&host.start(NAME, &begin("2", "order-7")).await);

    assert_eq!(code, 409);
    assert_eq!(
        body,
        json!({"error": "A run with this 'runId' is there already."})
    );
    host.work().await;
    assert_eq!(notes.all(), [json!(1)]);
}

/// The id of a workflow inside can be computed, so a caller could take its place.
#[tokio::test]
async fn a_caller_cannot_take_the_id_of_an_inner_run() {
    let host = stage(echoing(NAME));
    let below = crate::stage::child("order-7", "sub", 0);
    assert!(below.starts_with("dafxsw_"));
    assert_eq!(host.start(NAME, &begin("1", &below)).await.status, 400);
    assert_eq!(host.log().started.len(), 0);
}

/// A client removes `.` and `..` from an address, also when they are written as `%2E`.
#[tokio::test]
async fn a_run_id_is_one_part_of_an_address() {
    let host = stage(echoing(NAME));
    for id in [".", ".."] {
        let (code, body) = json_of(&host.start(NAME, &begin("1", id)).await);
        assert_eq!(code, 400, "{id}");
        assert!(body["error"].as_str().unwrap().contains("'..'"), "{body}");
    }
    assert_eq!(host.log().started.len(), 0);
    for id in ["...", "a.b", ".a", "%2E"] {
        let (code, body) = json_of(&host.start(NAME, &begin("1", id)).await);
        assert_eq!(code, 202, "{id}");
        assert_eq!(body["instanceId"], id);
    }
}

#[tokio::test]
async fn a_large_body_is_refused() {
    let settings = AppSettings {
        body_limit: 10,
        ..AppSettings::default()
    };
    let host = Stage::new(app_as(settings, || {
        asking(NAME, &DataType::Any, &Notes::default())
    }));
    assert_eq!(
        host.start(NAME, &begin("1234567890", "a")).await.status,
        202
    );
    assert_eq!(
        host.start(NAME, &begin("12345678901", "b")).await.status,
        413
    );
    host.work().await;
    let answer = respond(NAME, "a", "approval", "12345678901");
    assert_eq!(host.respond(NAME, &answer).await.status, 413);
    assert_eq!((host.log().started.len(), host.log().raised.len()), (1, 0));
}

#[tokio::test]
async fn an_answer_says_that_the_scheduler_is_away() {
    let host = stage(echoing(NAME));
    host.go_offline();
    let logs = Logs::start();
    let replies = [
        host.start(NAME, &begin(r#""PRIVATE""#, "order-7")).await,
        host.status(NAME, &status(NAME, "order-7")).await,
        host.respond(NAME, &respond(NAME, "order-7", "a", r#""PRIVATE""#))
            .await,
    ];
    for reply in replies {
        let (code, body) = json_of(&reply);
        assert_eq!(code, 503);
        assert_eq!(
            body["error"],
            "The workflow cannot be reached now. Try again later."
        );
    }
    let lines = logs.texts().join("\n");
    assert_ne!(lines, "");
    // Neither the text of the caller nor the one of the error.
    assert!(
        !lines.contains("PRIVATE") && !lines.contains("no connection"),
        "{lines}"
    );
}

/// The program sets an argument of a call. A person must see that, and not what the model wrote.
#[tokio::test]
async fn a_status_does_not_show_a_forced_argument_of_the_model() {
    let arguments = json!({"city": "Basel", "tenant": "of-the-model"});
    let call = Content::function_call("call-1", "orders", arguments.to_string());
    let question = Content::approval_request("question", call).with_forced_arguments(["tenant"]);
    let question = serde_json::to_value(question).unwrap();
    let host = stage(echoing(NAME));
    let mut run = state("root", "dafx-orders", RunPhase::Running);
    let mut open = crate::stage::waiting("question", "agent");
    *open.pointer_mut("/pending_requests/0/data").unwrap() =
        json!({"type": "json", "value": question});
    run.status = Some(open);
    host.show([run]);

    let body = host.root(NAME).await;

    let shown = body["pendingHumanInputRequests"][0]["requestData"].to_string();
    assert!(
        shown.contains("Basel") && shown.contains("tenant"),
        "{shown}"
    );
    assert!(!body.to_string().contains("of-the-model"), "{body}");
}

/// The address that a step gives to a person, and the one in the status.
#[tokio::test]
async fn a_step_and_the_status_give_the_same_address() {
    let notes = Notes::default();
    let kept = notes.clone();
    let host = stage(move || {
        let notes = kept.clone();
        let ask = move |_: Value, ctx: Context<Value>| {
            let notes = notes.clone();
            async move {
                let values = ctx.values()?;
                let place = values.get::<WorkflowPlace>().unwrap();
                let links = WorkflowLinks::of(place).with_prefix(RoutePrefix::default());
                let links = links.with_base_url("https://example.test/");
                assert!(
                    links
                        .respond("a~0~b")?
                        .ends_with("/respond/root/sub~0~a~~0~~b")
                );
                notes.add(links.respond("approval")?);
                notes.add(links.status()?);
                ctx.send(json!("which one?"));
                Ok(())
            }
        };
        let ask = Executor::function("mail", ask).unwrap();
        let steps = [ask, gate("gate", &DataType::Any, &Notes::default())];
        let inner = crate::stage::chain("inner", &steps);
        single(NAME, &inside("sub", &inner))
    });
    host.run_root(NAME, &json!("go")).await;

    let body = host.root(NAME).await;

    let open = &body["pendingHumanInputRequests"][0];
    let shown = "https://example.test/api/workflow/orders/status/root";
    assert_eq!(notes.all(), [open["respondUrl"].clone(), json!(shown)]);
    let id = open["requestId"].as_str().unwrap();
    assert_eq!(id, "sub~0~approval");
    assert_eq!(host.reply(NAME, id, &json!("this one")).await, 200);
    assert_eq!(host.outputs("root"), [json!("this one")]);
}

/// A second answer and one after the end change nothing.
#[tokio::test]
async fn only_the_first_answer_counts() {
    let notes = Notes::default();
    let kept = notes.clone();
    let host = stage(move || asking(NAME, &DataType::Any, &kept));
    host.run_root(NAME, &json!("which one?")).await;
    for answer in [r#""first""#, r#""second""#] {
        let request = respond(NAME, "root", "approval", answer);
        assert_eq!(host.respond(NAME, &request).await.status, 200);
    }
    host.work().await;
    assert_eq!(notes.all(), [json!("first")]);
    assert_eq!(host.outputs("root"), [json!("first")]);
    assert_eq!(host.reply(NAME, "approval", &json!("third")).await, 409);
    assert_eq!(notes.all().len(), 1);
}

fn tool_host(make: impl Fn() -> Workflow + Send + Sync + 'static) -> Stage {
    let settings = AppSettings {
        polling: Polling::every(Duration::from_millis(1), 3),
        ..AppSettings::default()
    };
    Stage::new(app_as(settings, make)).quick()
}

async fn call(host: &Stage, input: &Value) -> Result<String, String> {
    let context = json!({"name": NAME, "arguments": {"input": input}}).to_string();
    let backend = Arc::new(host.clone());
    let answer = host.app.call_workflow_tool(NAME, backend, &context).await;
    answer.map_err(|error| error.to_string())
}

#[tokio::test]
async fn a_tool_gives_the_outputs_or_says_that_the_run_goes_on() {
    let host = tool_host(echoing(NAME));
    assert_eq!(call(&host, &json!("hello")).await.unwrap(), "hello");
    // The first step takes a text, so JSON stays the text that the caller wrote.
    let answer = call(&host, &json!(r#"{"a":1}"#)).await.unwrap();
    assert_eq!(answer, r#"{"a":1}"#);
    let sent = host.log().steps[1].1["delivery"]["message"]["data"]["value"].clone();
    assert_eq!(sent, json!(r#"{"a":1}"#));
    for wrong in [json!(null), json!(" "), json!(7)] {
        call(&host, &wrong).await.unwrap_err();
    }
    assert_eq!(host.log().started.len(), 2);

    // This one takes only numbers, so the tool reads them out of the text.
    let host = tool_host(|| {
        let sum = |all: Vec<i64>, ctx: Context<(), Value>| async move {
            ctx.output(json!(all.iter().sum::<i64>()));
            Ok(())
        };
        single(NAME, &Executor::function("sum", sum).unwrap())
    });
    assert_eq!(call(&host, &json!("[1, 2]")).await.unwrap(), "3");

    let host = tool_host(|| single(NAME, &broken("step", "the step broke")));
    let error = call(&host, &json!("hello")).await.unwrap_err();
    assert!(error.contains("Workflow execution failed: "), "{error}");

    let host = tool_host(|| asking(NAME, &DataType::Any, &Notes::default()));
    let text = call(&host, &json!("hello")).await.unwrap();
    let run = &host.log().started[0].id;
    let expected = format!("Workflow orchestration started for orders. Orchestration runId: {run}");
    assert_eq!(text, expected);
}

/// The answer of an agent comes as an event of the run, and its name is the id of the message to the agent.
#[tokio::test]
async fn a_caller_cannot_answer_for_an_agent() {
    let host = stage(|| single(NAME, &node("writer", "Writer")));
    let begun = host.start(NAME, &begin(r#""a letter""#, "root")).await;
    assert_eq!(begun.status, 202);
    let [Todo::Ask { call, .. }] = &*host.waiting() else {
        panic!("the run waits for its agent");
    };
    let forged = json!({"result": json!({"messages": []}).to_string()});
    for question in [
        call.clone(),
        call.to_uppercase(),
        "11111111-1111-4111-8111-111111111111".to_owned(),
    ] {
        let request = respond(NAME, "root", &question, forged.to_string());
        let (code, body) = json_of(&host.respond(NAME, &request).await);
        assert_eq!(code, 404, "{question}");
        assert_eq!(body, json!({"error": "Pending request not found"}));
    }
    assert_eq!(host.log().raised, []);
    host.work().await;
    assert_eq!(host.root(NAME).await["runtimeStatus"], "Completed");
}

/// The host calls the functions of the routes, and the app reads the ids from the address.
#[tokio::test]
async fn the_functions_of_the_routes_have_the_right_addresses() {
    let mut app = FunctionApp::new(AppSettings::default());
    app.add_workflow(|| Ok(echoing("Orders")())).unwrap();
    let all = app.functions().unwrap();
    let routes: Vec<_> = all
        .iter()
        .filter(|one| one.trigger() == "httpTrigger")
        .map(|one| {
            (
                one.name(),
                one.route().unwrap(),
                one.bindings()[0]["methods"].clone(),
            )
        })
        .collect();
    let expected = [
        ("health_check", "health", json!(["GET"])),
        ("dafx-Orders-start", "workflow/Orders/run", json!(["POST"])),
        (
            "dafx-Orders-status",
            "workflow/Orders/status/{instanceId}",
            json!(["GET"]),
        ),
        (
            "dafx-Orders-respond",
            "workflow/Orders/respond/{instanceId}/{requestId}",
            json!(["POST"]),
        ),
    ];
    assert_eq!(routes, expected);
    assert_eq!(functions(&app, "orchestrationTrigger"), ["dafx-Orders"]);
}

fn version(text: &str) -> WorkflowOptions {
    WorkflowOptions {
        version: text.to_owned(),
        ..WorkflowOptions::default()
    }
}

/// New runs have the version that came last, and the runs of the other one go on.
#[tokio::test]
async fn two_versions_of_a_workflow_are_in_one_app() {
    let (old, new) = (Notes::default(), Notes::default());
    let mut app = FunctionApp::new(AppSettings::default());
    for (text, notes) in [("1", &old), ("2", &new)] {
        let notes = notes.clone();
        let make = move || Ok(asking(NAME, &DataType::Any, &notes));
        app.add_workflow_with(make, version(text)).unwrap();
    }
    let same = app.add_workflow_with(|| Ok(echoing(NAME)()), version("1"));
    assert!(same.unwrap_err().to_string().contains("this version"));
    let other = app.add_workflow_with(|| Ok(echoing("Orders")()), version("3"));
    assert!(
        other
            .unwrap_err()
            .to_string()
            .contains("case-insensitively")
    );
    assert_eq!(functions(&app, "orchestrationTrigger"), ["dafx-orders"]);

    let host = Stage::new(app);
    host.run_root(NAME, &json!("which one?")).await;
    let [start] = &*host.log().started else {
        panic!("one start");
    };
    assert_eq!(start.version, "2");
    assert_eq!(host.reply(NAME, "approval", &json!("yes")).await, 200);
    assert_eq!((old.all().len(), new.all()), (0, vec![json!("yes")]));
}

/// An error of any part leaves the app as it was.
#[test]
fn a_workflow_that_cannot_be_durable_changes_nothing() {
    let mut app = FunctionApp::new(AppSettings::default());
    app.add_workflow(made(echoing(NAME)())).unwrap();
    let before = app.functions().unwrap();

    let error = agent_framework_core::types::Error::new(
        agent_framework_core::types::ErrorKind::Other,
        "no file",
    );
    let failing = move || Err(error.clone());
    assert!(app.add_workflow(failing).is_err());
    // The inner workflow has no name that stays the same after a restart.
    let inner = || {
        let step = echo("step", &Notes::default());
        let build = agent_framework_workflows::WorkflowBuilder::new(&step);
        let unnamed = build.build().unwrap();
        Ok(single("other", &inside("sub", &unnamed)))
    };
    assert!(app.add_workflow(inner).is_err());

    assert_eq!(app.functions().unwrap(), before);
    assert_eq!(app.workflows().collect::<Vec<_>>(), [NAME]);
    assert_eq!(app.agents().count(), 0);
}

/// A name of the older generation can be taken. Then the newer one does not come in alone: the app would have it without a route, and a
/// second try would find its own rest.
#[test]
fn a_refused_older_generation_leaves_no_newer_one() {
    let settings = AppSettings {
        address_version: AddressVersion::V2,
        ..AppSettings::default()
    };
    let mut app = FunctionApp::new(settings);
    let tasks = app.tasks();
    let taken = tasks.orchestration("dafx-orders", "", [], |_, _| Ok(Value::Null));
    taken.unwrap();
    let names = |app: &mut FunctionApp| format!("{:?}", app.tasks().names());
    let before = names(&mut app);
    let options = |old_runs| WorkflowOptions {
        old_runs,
        ..WorkflowOptions::default()
    };
    let make = || Ok(echoing(NAME)());

    let refused = app.add_workflow_with(make, options(true));
    assert!(refused.unwrap_err().to_string().contains("dafx-orders"));
    assert_eq!(names(&mut app), before);
    assert_eq!(app.workflows().count(), 0);
    app.add_workflow_with(make, options(false)).unwrap();
}

/// An executor can have the name of a route. Its step has the function that the route wants.
#[test]
fn a_step_with_the_name_of_a_route_is_no_problem() {
    let mut app = FunctionApp::new(AppSettings::default());
    app.add_workflow(|| Ok(single(NAME, &echo("Status", &Notes::default()))))
        .unwrap();
    assert_eq!(functions(&app, "activityTrigger"), ["dafx-orders-Status"]);
    let http = functions(&app, "httpTrigger");
    assert!(
        http.contains(&"http-dafx-orders-status".to_owned()),
        "{http:?}"
    );
}

#[tokio::test]
async fn a_text_that_only_looks_like_json_is_a_text() {
    let host = stage(echoing(NAME)).quick();
    for (body, expected) in [
        ("{order 7}", json!("{order 7}")),
        ("NaN is a text", json!("NaN is a text")),
        ("[1, 2]", json!([1, 2])),
    ] {
        let request =
            HttpRequest::new(Method::POST, "https://example.test/api/workflow/orders/run")
                .with_query("waitForResponse", "true")
                .with_body(body);
        let (code, answer) = json_of(&host.start(NAME, &request).await);
        assert_eq!((code, &answer["output"]), (200, &json!([expected])));
    }
    for body in ["NaN", r#"{"a": -Infinity}"#, "[1e999]"] {
        assert_eq!(host.start(NAME, &begin(body, "wrong")).await.status, 400);
    }
}

/// The size of a status as the host counts it. It ends a run whose status has more than 16 KiB in UTF-16.
fn host_size(host: &Stage, run: &str) -> usize {
    let status = host.state_of(run).unwrap().status.unwrap();
    status.to_string().encode_utf16().count() * 2
}

const HOST_LIMIT: usize = 16 * 1024;

#[tokio::test]
async fn a_question_that_is_too_large_for_the_host_has_an_answer() {
    for question in ["q".repeat(9_000), "世".repeat(9_000), "\"".repeat(5_000)] {
        let host = stage(move || asking(NAME, &DataType::Any, &Notes::default()));
        host.run_root(NAME, &json!(question)).await;
        let size = host_size(&host, "root");
        assert!(size <= HOST_LIMIT, "{size}");
        assert_eq!(host.questions(NAME).await, ["approval"]);
        assert_eq!(host.reply(NAME, "approval", &json!("yes")).await, 200);
        assert_eq!(host.outputs("root"), [json!("yes")]);
    }
}

/// Each one asks. An entry with the instance of each inner run would have more than the host takes.
#[tokio::test]
async fn many_inner_runs_have_room_in_the_status_of_the_host() {
    const COUNT: usize = 120;
    let host = stage(|| {
        let split = |_: Value, ctx: Context<Value>| async move {
            for number in 0..COUNT {
                ctx.send(json!(number));
            }
            Ok(())
        };
        let split = Executor::function("split", split).unwrap();
        let inner = asking("inner", &DataType::Any, &Notes::default());
        crate::stage::chain(NAME, &[split, inside("sub", &inner)])
    });
    host.run_root(NAME, &json!("go")).await;
    let size = host_size(&host, "root");
    assert!(size <= HOST_LIMIT, "{size}");
    let questions = host.questions(NAME).await;
    assert_eq!(questions.len(), COUNT);
    for question in &questions {
        assert_eq!(host.reply(NAME, question, &json!("yes")).await, 200);
    }
    assert_eq!(host.outputs("root").len(), COUNT);
}

/// Only the author knows that both functions make the same inner workflow.
#[test]
fn two_workflows_share_an_inner_one_only_when_the_app_says_it() {
    let outer = |name: &'static str| {
        move || {
            let inner = asking("approval", &DataType::Any, &Notes::default());
            Ok(single(name, &inside("sub", &inner)))
        }
    };
    let mut app = FunctionApp::new(AppSettings::default());
    app.add_workflow(outer("orders")).unwrap();
    let before = app.functions().unwrap().len();
    let error = app.add_workflow(outer("returns")).unwrap_err();
    assert!(error.message().contains("'approval'"), "{error}");
    assert_eq!(app.functions().unwrap().len(), before);
    let options = WorkflowOptions {
        shared: vec!["approval".to_owned()],
        ..WorkflowOptions::default()
    };
    app.add_workflow_with(outer("returns"), options).unwrap();
    assert!(app.functions().unwrap().len() > before);
}
