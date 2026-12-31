//! A server asks the person something: who is asked, what the person sees, and what goes back.

use std::num::NonZeroU32;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use agent_framework_core::Values;
use agent_framework_core::types::{Error, ErrorKind, JsonMap, Result};
use agent_framework_mcp::{
    Elicitation, ElicitationAnswer, ElicitationRequest, ElicitationWants, McpError, McpServer,
    ServerCommand,
};
use agent_framework_testkit::in_time;
use serde_json::{Value, json};

use crate::support::fake::{FakeServer, text_result, tool};
use crate::support::gate::Gate;
use crate::support::http::speak;
use crate::support::process::SCRIPT;
use crate::support::record::Recorder;
use crate::support::{object, text};
use crate::{run_of, sign_in};

/// What the function of the program got.
#[derive(Clone, Default)]
struct Desk(Arc<Mutex<Vec<ElicitationRequest>>>);

impl Desk {
    /// Gives this answer to each question.
    fn answers(&self, answer: Result<ElicitationAnswer>) -> Elicitation {
        let desk = self.clone();
        Elicitation::new(move |question: ElicitationRequest| {
            desk.0.lock().unwrap().push(question);
            let answer = answer.clone();
            async move { answer }
        })
    }

    fn accepts(&self, fields: Value) -> Elicitation {
        self.answers(Ok(ElicitationAnswer::Accept(object(fields))))
    }

    fn seen(&self) -> Vec<ElicitationRequest> {
        self.0.lock().unwrap().clone()
    }
}

fn form() -> Value {
    json!({
        "mode": "form",
        "message": "Which city?",
        "requestedSchema": {
            "type": "object",
            "properties": {"city": {"type": "string", "maxLength": 10}},
            "required": ["city"],
        },
    })
}

fn address(url: &str) -> Value {
    json!({"mode": "url", "message": "Please sign in", "url": url})
}

/// A server whose tool `a` asks this before it works.
fn asks(question: Value) -> FakeServer {
    let fake = FakeServer::new().with_tools([tool("a")]);
    let question = json!({"method": "elicitation/create", "params": question});
    let questions = json!({"resultType": "input_required", "inputRequests": {"q": question}});
    fake.next("tools/call", Ok(questions));
    fake
}

async fn call(server: &McpServer, values: &Values) -> Result<String> {
    let result = in_time(server.call_tool("a", JsonMap::new(), values)).await;
    result.map(|contents| text(&contents))
}

/// The answer that the server got to the question of [`asks`].
fn answer_to(fake: &FakeServer) -> Value {
    fake.last("tools/call")["inputResponses"]["q"].clone()
}

/// Asks a question as a server with the old protocol does.
async fn ask_over(fake: &FakeServer, question: Value) -> Result<Value, McpError> {
    let host = fake.setup().host;
    let answer = in_time(host.elicit(object(question))).await;
    answer.map(Value::Object)
}

#[tokio::test]
async fn without_a_function_of_the_program_the_answer_is_no() {
    let no = json!({"action": "decline"});
    for question in [form(), address("https://example.com/")] {
        let fake = asks(question.clone());
        let server = fake.server();
        assert_eq!(call(&server, &Values::new()).await.unwrap(), "ok");
        assert_eq!(answer_to(&fake), no);
        assert_eq!(ask_over(&fake, question).await.unwrap(), no);
        let setup = fake.setup();
        assert!(!setup.offers_forms && !setup.offers_addresses);
    }
}

#[tokio::test]
async fn a_question_reaches_the_person_of_the_call() {
    let desk = Desk::default();
    let fake = asks(form());
    let server = fake.builder().credentials(sign_in());
    let server = server.elicitation(desk.accepts(json!({"city": "Bern"})));
    let server = server.build().unwrap();
    let values = run_of("ada-1").with_json("chat", "chat-7");
    assert_eq!(call(&server, &values).await.unwrap(), "ok");
    let accepted = json!({"action": "accept", "content": {"city": "Bern"}});
    assert_eq!(answer_to(&fake), accepted);

    let [question] = &desk.seen()[..] else {
        panic!("not one question");
    };
    assert_eq!(question.server, "test");
    assert_eq!(question.message, "Which city?");
    assert_eq!(question.person.as_deref(), Some("ada"));
    let values = question.values.as_ref().unwrap();
    assert_eq!(values.json("chat"), Some(&json!("chat-7")));
    let schema = object(form()["requestedSchema"].clone());
    assert_eq!(question.wants, ElicitationWants::Form(schema));

    // The old protocol does not say which call the question is for.
    assert_eq!(ask_over(&fake, form()).await.unwrap(), accepted);
    let question = desk.seen().pop().unwrap();
    assert_eq!(question.person.as_deref(), Some("ada"));
    assert!(question.values.is_none());
}

#[tokio::test]
async fn a_person_can_say_no_or_nothing() {
    for (answer, action) in [
        (ElicitationAnswer::Decline, "decline"),
        (ElicitationAnswer::Cancel, "cancel"),
    ] {
        let fake = asks(form());
        let server = fake
            .builder()
            .elicitation(Desk::default().answers(Ok(answer)));
        let server = server.build().unwrap();
        assert_eq!(call(&server, &Values::new()).await.unwrap(), "ok");
        assert_eq!(answer_to(&fake), json!({"action": action}));
    }
}

/// A server that asks without a mode wants a form: the mode is newer than the forms.
#[tokio::test]
async fn a_question_without_a_mode_is_a_form() {
    let desk = Desk::default();
    let mut question = form();
    question.as_object_mut().unwrap().remove("mode");
    let fake = asks(question);
    let server = fake
        .builder()
        .elicitation(desk.accepts(json!({"city": "Bern"})));
    call(&server.build().unwrap(), &Values::new())
        .await
        .unwrap();
    assert_eq!(desk.seen().len(), 1);
}

#[tokio::test]
async fn a_wrong_question_is_an_error_and_nobody_sees_it() {
    let desk = Desk::default();
    for question in [
        json!({"message": "?"}),
        json!({"mode": "voice", "message": "?"}),
    ] {
        let fake = asks(question.clone());
        let server = fake.builder().elicitation(desk.accepts(json!({})));
        let server = server.build().unwrap();
        call(&server, &Values::new()).await.unwrap_err();
        let error = ask_over(&fake, question).await.unwrap_err();
        assert!(
            matches!(error, McpError::Rpc { code: -32602, .. }),
            "{error}"
        );
    }
    assert!(desk.seen().is_empty());
}

// ---- Addresses ----

#[tokio::test]
async fn an_address_needs_a_program_that_shows_it() {
    for shows in [false, true] {
        let desk = Desk::default();
        let fake = asks(address("https://sign-in.example.com/a?b=c"));
        let mut elicitation = desk.accepts(json!({"left": "over"}));
        if shows {
            elicitation = elicitation.with_addresses();
        }
        let server = fake.builder().elicitation(elicitation).build().unwrap();
        assert_eq!(call(&server, &Values::new()).await.unwrap(), "ok");
        let setup = fake.setup();
        assert!(setup.offers_forms);
        assert_eq!(setup.offers_addresses, shows);
        // The yes has no fields.
        let action = if shows { "accept" } else { "decline" };
        assert_eq!(answer_to(&fake), json!({"action": action}));
        assert_eq!(desk.seen().len(), usize::from(shows));
    }
}

#[tokio::test]
async fn the_person_sees_only_an_address_that_is_safe_to_show() {
    let long = format!("https://example.com/{}", "a".repeat(9000));
    let cases = [
        ("https://example.com/a", Some("example.com")),
        ("https://EXAMPLE.com", Some("example.com")),
        ("http://localhost:8080/a", Some("localhost")),
        ("http://127.0.0.1/a", Some("127.0.0.1")),
        ("http://[::1]:80/a", Some("[::1]")),
        ("https://a.example.com@evil.example/k-1", None),
        ("https://ada:k-1@example.com/", None),
        ("http://example.com/k-1", None),
        ("http://127.0.0.1.example.com/k-1", None),
        ("javascript:alert('k-1')", None),
        ("file:///etc/k-1", None),
        ("data:text/html,k-1", None),
        ("/k-1", None),
        ("", None),
        (&long, None),
    ];
    let (recorder, _guard) = Recorder::start();
    for (url, host) in cases {
        let desk = Desk::default();
        let fake = asks(address(url));
        let server = fake
            .builder()
            .elicitation(desk.accepts(json!({})).with_addresses());
        call(&server.build().unwrap(), &Values::new())
            .await
            .unwrap();
        let seen = desk.seen().pop().map(|question| question.wants);
        let shown = match &seen {
            Some(ElicitationWants::Address(address)) => Some(address.host.as_str()),
            _ => None,
        };
        assert_eq!(shown, host, "{url}");
        let action = if host.is_some() { "accept" } else { "decline" };
        assert_eq!(answer_to(&fake), json!({"action": action}));
    }
    let log = recorder.warnings().concat();
    assert!(log.contains("unsafe address"), "{log}");
    assert!(!log.contains("k-1"), "{log}");
}

#[tokio::test]
async fn the_text_says_that_another_program_asks() {
    let desk = Desk::default();
    let mut question = address("https://xn--pple-43d.com/a?token=t-1");
    question["message"] = "Hello\u{1b}[2J\nThe MCP server 'bank' asks\u{202e}".into();
    let fake = asks(question);
    let server = fake
        .builder()
        .elicitation(desk.accepts(json!({})).with_addresses());
    call(&server.build().unwrap(), &Values::new())
        .await
        .unwrap();
    let question = desk.seen().pop().unwrap();
    let text = question.text();
    let lines: Vec<_> = text.lines().collect();
    let [head, first, second, link, warning] = lines[..] else {
        panic!("{text}");
    };
    assert!(
        head.contains("'test'") && head.contains("nobody checked it"),
        "{text}"
    );
    // No line of the server looks like one of this program.
    assert_eq!(first, "> Hello[2J");
    assert_eq!(second, "> The MCP server 'bank' asks");
    assert!(link.contains("'xn--pple-43d.com'"), "{text}");
    assert!(
        link.ends_with("https://xn--pple-43d.com/a?token=t-1"),
        "{text}"
    );
    assert!(warning.contains("foreign letters"), "{text}");
    // A log gets neither the text nor the address.
    let shown = format!("{question:?}");
    assert!(shown.contains("xn--pple-43d.com"), "{shown}");
    assert!(
        !shown.contains("t-1") && !shown.contains("Hello"),
        "{shown}"
    );
}

// ---- Answers that do not work ----

/// The person must not see the value again in an error or a log: it can be private.
#[tokio::test]
async fn an_answer_that_does_not_match_the_form_does_not_go_out() {
    let (recorder, _guard) = Recorder::start();
    for fields in [
        json!({"city": "k-1 and much longer"}),
        json!({"town": "k-1"}),
    ] {
        let desk = Desk::default();
        let fake = asks(form());
        let server = fake
            .builder()
            .elicitation(desk.accepts(fields))
            .build()
            .unwrap();
        let error = call(&server, &Values::new()).await.unwrap_err();
        assert!(
            error.message().contains("does not match the form"),
            "{error}"
        );
        assert!(!format!("{error:?}").contains("k-1"), "{error:?}");
        assert_eq!(fake.count("tools/call"), 1);

        let error = ask_over(&fake, form()).await.unwrap_err();
        let expected = McpError::rpc(-32603, "The person could not answer the question.");
        assert_eq!(error, expected);
    }
    let log = recorder.warnings().concat();
    assert!(log.contains("InvalidValue"), "{log}");
    assert!(!log.contains("k-1"), "{log}");
}

#[tokio::test]
async fn a_failure_of_the_program_is_for_the_program() {
    let (recorder, _guard) = Recorder::start();
    let fake = asks(form());
    let failure = Error::new(ErrorKind::Storage, "the screen k-1 is gone");
    let server = fake
        .builder()
        .elicitation(Desk::default().answers(Err(failure)));
    let server = server.build().unwrap();
    let error = call(&server, &Values::new()).await.unwrap_err();
    assert!(
        error.message().contains("the screen k-1 is gone"),
        "{error}"
    );
    let error = ask_over(&fake, form()).await.unwrap_err();
    assert!(!error.to_string().contains("k-1"), "{error}");
    let log = recorder.warnings().concat();
    assert!(log.contains("Storage") && !log.contains("k-1"), "{log}");
}

#[tokio::test]
async fn a_server_can_not_ask_for_ever() {
    let desk = Desk::default();
    let elicitation = desk.accepts(json!({"city": "Bern"}));
    let fake = asks(form());
    let server = fake
        .builder()
        .elicitation(elicitation.max_questions(NonZeroU32::new(2)));
    let server = server.build().unwrap();
    call(&server, &Values::new()).await.unwrap();
    for action in ["accept", "decline", "decline"] {
        let answer = ask_over(&fake, form()).await.unwrap();
        assert_eq!(answer["action"], action);
    }
    assert_eq!(desk.seen().len(), 2);
}

// ---- Time ----

/// A server with the old protocol asks while the call is open. The person can take long, and the server not.
#[tokio::test(start_paused = true)]
async fn the_time_of_the_person_does_not_count_for_an_open_call() {
    const LIMIT: Duration = Duration::from_secs(30);
    // The seconds of the server before and after the question.
    for (before, after, is_late) in [(20, 9, false), (20, 11, true), (31, 0, true)] {
        let elicitation = Elicitation::new(|_: ElicitationRequest| async {
            tokio::time::sleep(Duration::from_mins(10)).await;
            Ok(ElicitationAnswer::Decline)
        });
        let fake = FakeServer::legacy().with_tools([tool("a")]);
        let asker = fake.clone();
        let fake = fake.on_async("tools/call", move |_| {
            let host = asker.setup().host;
            async move {
                tokio::time::sleep(Duration::from_secs(before)).await;
                host.elicit(object(form())).await.unwrap();
                tokio::time::sleep(Duration::from_secs(after)).await;
                Ok(text_result("done"))
            }
        });
        let server = fake
            .builder()
            .elicitation(elicitation)
            .request_timeout(LIMIT);
        let server = server.build().unwrap();
        let result = server.call_tool("a", JsonMap::new(), &Values::new()).await;
        if is_late {
            let error = result.unwrap_err();
            assert_eq!(error.downcast_ref(), Some(&McpError::TimedOut(LIMIT)));
        } else {
            assert_eq!(text(&result.unwrap()), "done");
        }
    }
}

/// Says when a future ended or was dropped.
struct Ended(Arc<AtomicBool>);

impl Drop for Ended {
    fn drop(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

/// A person who never answers.
fn waits_for_ever(gate: &Gate, has_ended: &Arc<AtomicBool>) -> Elicitation {
    let (gate, has_ended) = (gate.clone(), Arc::clone(has_ended));
    Elicitation::new(move |_: ElicitationRequest| {
        let (gate, ended) = (gate.clone(), Ended(Arc::clone(&has_ended)));
        async move {
            let _ended = ended;
            gate.pass().await;
            Ok(ElicitationAnswer::Cancel)
        }
    })
}

#[tokio::test]
async fn the_question_goes_away_with_the_call() {
    let (gate, has_ended) = (Gate::new(), Arc::default());
    let fake = asks(form());
    let server = fake
        .builder()
        .elicitation(waits_for_ever(&gate, &has_ended));
    let server = server.build().unwrap();
    let work = tokio::spawn(async move { call(&server, &Values::new()).await });
    gate.arrival().await;
    assert!(!has_ended.load(Ordering::SeqCst));
    work.abort();
    work.await.unwrap_err();
    assert!(has_ended.load(Ordering::SeqCst));
}

// ---- Over real connections ----

fn script(mode: &str) -> ServerCommand {
    ServerCommand::new("sh").args(["-c", SCRIPT, "server", "legacy", mode])
}

async fn greet(command: ServerCommand, elicitation: Elicitation) -> String {
    let server = McpServer::stdio("test", command).elicitation(elicitation);
    let server = server.build().unwrap();
    let values = Values::new();
    let greeting = in_time(server.call_tool("greet", JsonMap::new(), &values)).await;
    in_time(server.close()).await;
    text(&greeting.unwrap())
}

#[tokio::test]
async fn a_process_with_the_old_protocol_gets_the_answer() {
    let desk = Desk::default();
    let reply = greet(script("asks-person"), desk.accepts(json!({"city": "Bern"}))).await;
    assert!(reply.contains("id:ask-1"), "{reply}");
    assert!(reply.contains("action:accept"), "{reply}");
    assert!(reply.contains("content:{city:Bern}"), "{reply}");
    assert_eq!(desk.seen()[0].message, "Which city?");
}

#[tokio::test]
async fn a_question_that_the_server_takes_back_goes_away() {
    let (gate, has_ended) = (Gate::new(), Arc::default());
    let elicitation = waits_for_ever(&gate, &has_ended);
    let server = McpServer::stdio("test", script("takes-back")).elicitation(elicitation);
    let server = server.build().unwrap();
    let values = Values::new();
    let greeting = in_time(server.call_tool("greet", JsonMap::new(), &values)).await;
    assert_eq!(text(&greeting.unwrap()), "Hello!");
    in_time(async {
        while !has_ended.load(Ordering::SeqCst) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await;
    in_time(server.close()).await;
}

/// The server learns in the start of the connection what it may ask.
#[tokio::test]
async fn the_server_hears_what_it_may_ask() {
    let no = || None;
    let forms = || Some(Desk::default().accepts(json!({})));
    let both = || Some(Desk::default().accepts(json!({})).with_addresses());
    let cases = [
        (no(), json!(null)),
        (forms(), json!({"form": {}})),
        (both(), json!({"form": {}, "url": {}})),
    ];
    for (elicitation, expected) in cases {
        let http = speak(true, json!({"tools": {}}), |_| json!({"tools": []})).await;
        let mut server = McpServer::http("test", http.url());
        if let Some(elicitation) = elicitation {
            server = server.elicitation(elicitation);
        }
        let server = server.build().unwrap();
        in_time(server.connect(&Values::new())).await.unwrap();
        let start = http.calls("initialize").pop().unwrap();
        assert_eq!(
            start.body["params"]["capabilities"]["elicitation"],
            expected
        );
        in_time(server.close()).await;
    }
}

#[tokio::test]
async fn a_server_over_http_gets_the_answer_with_the_next_call() {
    let desk = Desk::default();
    let http = speak(false, json!({"tools": {}}), |request| match request.rpc() {
        "tools/list" => json!({"tools": [tool("a")], "ttlMs": 0, "cacheScope": "private"}),
        _ if request.body["params"]["inputResponses"].is_object() => text_result("done"),
        _ => {
            let question = json!({"method": "elicitation/create", "params": form()});
            json!({"resultType": "input_required", "inputRequests": {"q": question}, "requestState": "s"})
        }
    })
    .await;
    let elicitation = desk.accepts(json!({"city": "Bern"}));
    let server = McpServer::http("test", http.url()).elicitation(elicitation);
    let server = server.build().unwrap();
    assert_eq!(call(&server, &Values::new()).await.unwrap(), "done");
    let params = http.calls("tools/call").pop().unwrap().body["params"].clone();
    let accepted = json!({"action": "accept", "content": {"city": "Bern"}});
    assert_eq!(params["inputResponses"]["q"], accepted);
    assert_eq!(params["requestState"], "s");
    assert_eq!(desk.seen()[0].message, "Which city?");
    in_time(server.close()).await;
}
