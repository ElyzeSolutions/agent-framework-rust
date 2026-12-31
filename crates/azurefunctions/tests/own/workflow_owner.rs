//! A run of a workflow belongs to the caller that started it.

use std::sync::Arc;
use std::time::Duration;

use agent_framework_azurefunctions::{AppSettings, HttpReply, HttpRequest};
use agent_framework_durable::Polling;
use agent_framework_hosting::Owner;
use agent_framework_hosting::web::OwnerRule;
use agent_framework_workflows::DataType;
use http::request::Parts;
use serde_json::{Value, json};

use crate::stage::{Notes, Stage, app_as, asking, json_of, respond, start, status};

const NAME: &str = "orders";
const HEADER: &str = "X-MS-CLIENT-PRINCIPAL-ID";

/// Each run asks the question `approval`. The sign-in writes the person into a header.
fn host() -> (Stage, Notes) {
    let person = |request: &Parts| {
        let id = request.headers.get(HEADER)?;
        Owner::new(id.to_str().ok()?).ok()
    };
    let settings = AppSettings {
        owner: Some(OwnerRule::new(person)),
        // A tool does not wait for a person here.
        polling: Polling::every(Duration::from_millis(1), 3),
        ..AppSettings::default()
    };
    let notes = Notes::default();
    let kept = notes.clone();
    let app = app_as(settings, move || asking(NAME, &DataType::Any, &kept));
    (Stage::new(app).quick(), notes)
}

fn of(person: &str, request: HttpRequest) -> HttpRequest {
    request.with_header(HEADER, person)
}

async fn begin(host: &Stage, person: &str, id: &str) -> (u16, Value) {
    let request = start(NAME, r#""which one?""#).with_query("runId", id);
    json_of(&host.start(NAME, &of(person, request)).await)
}

/// The id of a new run, as the caller gets it.
async fn started(host: &Stage, person: &str, id: &str) -> String {
    let (code, body) = begin(host, person, id).await;
    assert_eq!(code, 202, "{body}");
    body["instanceId"].as_str().unwrap().to_owned()
}

async fn look(host: &Stage, person: &str, run: &str) -> HttpReply {
    host.status(NAME, &of(person, status(NAME, run))).await
}

async fn decide(host: &Stage, person: &str, run: &str, question: &str) -> HttpReply {
    let request = respond(NAME, run, question, r#""yes""#);
    host.respond(NAME, &of(person, request)).await
}

/// Another caller gets the same answers as for a run that nobody has.
#[tokio::test]
async fn nobody_sees_or_answers_the_run_of_another_person() {
    let (host, notes) = host();
    let run = started(&host, "anna", "order-7").await;
    assert!(
        run.starts_with("order-7-") && !run.contains("anna"),
        "{run}"
    );

    for id in [run.as_str(), "order-7"] {
        let expected = look(&host, "ben", "order-8").await;
        assert_eq!(expected.status, 404);
        assert_eq!(look(&host, "ben", id).await, expected);
        for question in ["approval", "other", "sub~0~approval"] {
            let expected = decide(&host, "ben", "order-8", question).await;
            assert_eq!(expected.status, 404);
            assert_eq!(decide(&host, "ben", id, question).await, expected);
        }
    }
    assert_eq!(host.log().raised, []);
    assert_eq!(notes.all(), [Value::Null; 0]);

    // The id counts with and without its mark.
    for id in [run.as_str(), "order-7"] {
        let (code, body) = json_of(&look(&host, "anna", id).await);
        assert_eq!((code, &body["instanceId"]), (200, &json!(run)));
        let open = &body["pendingHumanInputRequests"][0];
        let url = format!("https://example.test/api/workflow/orders/respond/{run}/approval");
        assert_eq!(open["respondUrl"], url);
    }
    assert_eq!(decide(&host, "anna", &run, "approval").await.status, 200);
    host.work().await;
    assert_eq!(notes.all(), [json!("yes")]);
    assert_eq!(look(&host, "ben", &run).await.status, 404);
}

#[tokio::test]
async fn the_same_run_id_of_two_people_is_two_runs() {
    let (host, _) = host();
    let first = started(&host, "anna", "order-7").await;
    let second = started(&host, "ben", "order-7").await;
    assert_ne!(first, second);

    // A request that comes twice starts one run, with the short id and with the whole one.
    for id in ["order-7", first.as_str()] {
        assert_eq!(begin(&host, "anna", id).await.0, 409);
    }
    // The id of another person is only a text.
    let third = started(&host, "ben", &first).await;
    assert!(third.starts_with(&first) && third != first);
    assert_eq!(host.log().started.len(), 3);
}

#[tokio::test]
async fn a_caller_without_a_sign_in_has_no_runs() {
    let (host, _) = host();
    let run = started(&host, "anna", "order-7").await;
    let looks = host.log().looks;

    for person in ["", " "] {
        let (code, body) = begin(&host, person, "order-8").await;
        assert_eq!(
            (code, &body["error"]),
            (401, &json!("The caller is not signed in."))
        );
        assert_eq!(look(&host, person, &run).await.status, 401);
        assert_eq!(decide(&host, person, &run, "approval").await.status, 401);
    }

    let log = host.log();
    assert_eq!(
        (log.started.len(), log.raised.len(), log.looks),
        (1, 0, looks)
    );
}

/// The scheduler takes 100 characters, and the mark of the caller needs 33 of them.
#[tokio::test]
async fn a_long_run_id_must_have_room_for_the_mark() {
    let (host, _) = host();
    let (code, body) = begin(&host, "anna", &"x".repeat(68)).await;
    let text = "'runId' must have at most 67 characters in this app.";
    assert_eq!((code, &body["error"]), (400, &json!(text)));
    let run = started(&host, "anna", &"x".repeat(67)).await;
    assert_eq!(run.len(), 100);
    assert_eq!(look(&host, "anna", &run).await.status, 200);
}

/// The host writes the headers of the request into the context of the tool.
#[tokio::test]
async fn a_run_of_a_tool_belongs_to_its_caller() {
    let (host, _) = host();
    let backend = || Arc::new(host.clone());
    let context = |person: &str| {
        json!({
            "name": NAME,
            "arguments": {"input": "which one?"},
            "transport": {
                "name": "http-streamable",
                "properties": {"headers": {HEADER: person}},
            },
        })
        .to_string()
    };
    let nobody = context(" ");
    let work = host.app.call_workflow_tool(NAME, backend(), &nobody);
    work.await.unwrap_err();
    assert_eq!(host.log().started.len(), 0);

    // The run waits for a person, so the time of the tool ends.
    let anna = context("anna");
    let text = host.app.call_workflow_tool(NAME, backend(), &anna);
    let text = text.await.unwrap();
    let (_, run) = text.rsplit_once(' ').unwrap();
    assert_eq!(look(&host, "anna", run).await.status, 200);
    assert_eq!(look(&host, "ben", run).await.status, 404);
}
