//! A screen shows that the program sets an argument, and gives no way to write it.

use agent_framework_ag_ui::{AgUiAgent, AgUiWorkflow};
use agent_framework_core::types::{Content, FunctionCall, SET_BY_THE_PROGRAM};
use agent_framework_testkit::FakeClient;

use crate::support::scopes::{as_agent, only, workflow_of};
use crate::support::workflow::{Open, starts, texts};
use crate::support::*;

const QUESTION: &str = "c1";

fn question(arguments: &Value) -> Value {
    json!({
        "type": "function_approval_request",
        "id": QUESTION,
        "function_call": call("orders", QUESTION, arguments.clone()),
        "additional_properties": {"_forced_arguments": ["tenant"]},
    })
}

#[test]
fn a_screen_sees_that_the_program_sets_an_argument() {
    for given in [
        json!({"city": "Basel", "tenant": "t-2"}),
        json!({"city": "Basel"}),
    ] {
        let rules = json!({
            "town": {"tool": "orders", "tool_argument": "city"},
            "customer": {"tool": "orders", "tool_argument": "tenant"},
        });
        let mut flow = Flow::new().predict(&rules);
        let events = flow.emit(&question(&given));
        let shown = json!({"city": "Basel", "tenant": SET_BY_THE_PROGRAM});
        let custom = items(&events).find(|event| event["name"] == "function_approval_request");
        assert_eq!(
            custom.unwrap()["value"]["function_call"]["arguments"],
            shown
        );
        let interrupt = &flow.interrupts()[0];
        let call = &interrupt["metadata"]["agent_framework"]["function_call"];
        assert_eq!(call["arguments"], shown);
        assert!(!events.to_string().contains("t-2"), "{events}");
        assert!(!interrupt.to_string().contains("t-2"), "{interrupt}");
        // The person can change the city alone.
        let fields = &interrupt["responseSchema"]["properties"];
        assert_eq!(fields["city"]["type"], "string");
        assert_eq!(fields["tenant"], Value::Null);
        assert_eq!(fields["editedArgs"]["required"], json!(["city"]));
        assert_eq!(fields["editedArgs"]["properties"]["tenant"], Value::Null);
        // The state does not take a value that does not count.
        assert_eq!(flow.state(), json!({"town": "Basel"}));
    }
}

const FORMS: [&str; 3] = ["agent", "workflow", "workflow agent"];

/// A server whose program sets the tenant, in one of its forms. The tool writes what it gets; a real one does not take the value of the
/// model.
fn talk(form: &str) -> (Talk, Ran) {
    let ran = Ran::new();
    let orders = ran.guarded("orders", &["city", "tenant"], "Orders of");
    let orders = orders.change(|spec| spec.forced_arguments = ["tenant".to_owned()].into());
    let arguments = json!({"city": "Basel", "tenant": "t-2"});
    let client = FakeClient::new([calls("orders", QUESTION, arguments), says("Done")]);
    let agent = chat_agent(&client, orders);
    let talk = match form {
        "agent" => Talk::new(AgUiAgent::new(agent), "thread"),
        "workflow" => Talk::new(AgUiWorkflow::new(workflow_of(agent)), "thread"),
        _ => Talk::new(AgUiAgent::new(as_agent(&workflow_of(agent))), "thread"),
    };
    (talk, ran)
}

/// The errors after this answer, and what the tool got.
async fn answered(form: &str, payload: impl Fn(&Value) -> Value) -> (Value, Vec<String>) {
    let (talk, ran) = talk(form);
    let events = talk.say("Which orders?").await;
    let question = interrupts_in(&events)[0].clone();
    assert!(!question.to_string().contains("t-2"), "{form}: {question}");
    let events = talk
        .resume(&[answer(question["id"].clone(), &payload(&question))])
        .await;
    (codes(&events), ran.all())
}

/// The value of the model for the argument stays in the call. Nobody uses it.
#[tokio::test]
async fn a_person_changes_the_other_arguments() {
    for (payload, city) in [
        (json!({"approved": true}), "Basel"),
        (json!({"approved": true, "city": "Bern"}), "Bern"),
        (
            json!({"approved": true, "editedArgs": {"city": "Bern"}}),
            "Bern",
        ),
    ] {
        let (errors, ran) = answered("agent", |_| payload.clone()).await;
        assert_eq!(errors, json!([]), "{payload}");
        assert_eq!(ran, [format!("orders:{city}:t-2")], "{payload}");
    }
}

/// The agent inside has the call in its record, and a change would get lost.
#[tokio::test]
async fn a_person_cannot_change_what_an_agent_in_a_workflow_runs() {
    for form in ["workflow", "workflow agent"] {
        for (payload, is_right) in [
            (json!({"approved": true}), true),
            (
                json!({"approved": true, "editedArgs": {"city": "Basel"}}),
                true,
            ),
            (json!({"approved": true, "city": "Bern"}), false),
            (
                json!({"approved": true, "editedArgs": {"city": "Bern"}}),
                false,
            ),
        ] {
            let (talk, ran) = talk(form);
            let events = talk.say("Which orders?").await;
            let question = interrupts_in(&events)[0].clone();
            let fields = &question["responseSchema"]["properties"];
            assert_eq!(fields["city"], Value::Null, "{form}: {question}");
            assert_eq!(fields["editedArgs"], Value::Null, "{form}: {question}");
            let id = &question["id"];
            let events = talk.resume(&[answer(id.clone(), &payload)]).await;
            assert_eq!(codes(&events) == json!([]), is_right, "{form}: {payload}");
            if !is_right {
                // Nothing ran, and the question still waits.
                assert_eq!(ran.all(), [""; 0], "{form}: {payload}");
                no_error(&talk.resume(&[agree(id.clone())]).await);
            }
            assert_eq!(ran.all(), ["orders:Basel:t-2"], "{form}: {payload}");
        }
    }
}

/// An executor asks by itself. An empty id of the call is no id: nobody has this call in a record.
#[tokio::test]
async fn a_person_can_change_what_an_executor_asks() {
    for id in [None, Some("")] {
        for is_agent in [false, true] {
            let mut asked =
                FunctionCall::new(QUESTION, "orders", object(&json!({"city": "Basel"})));
            asked.id = id.map(str::to_owned);
            let question = Content::approval_request(QUESTION, asked);
            let executor = starts("orders", move |ctx| {
                ctx.ask_with_id::<_, Content>(QUESTION, question.clone());
                async { Ok(()) }
            });
            let executor =
                executor.on_answer(|_: Content, answer: Content, ctx: Open| async move {
                    let answer = answer.as_approval_response().unwrap();
                    let call = answer.function_call.as_deref().unwrap();
                    let arguments = call.as_function_call().unwrap().arguments_map();
                    ctx.output(arguments["city"].as_str().unwrap().to_owned());
                    Ok(())
                });
            let workflow = only(&executor.build().unwrap());
            let talk = if is_agent {
                Talk::new(AgUiAgent::new(as_agent(&workflow)), "thread")
            } else {
                Talk::new(AgUiWorkflow::new(workflow), "thread")
            };
            let events = talk.say("Which orders?").await;
            assert_eq!(codes(&events), json!([]), "{id:?} {is_agent}: {events}");
            let question = interrupts_in(&events)[0].clone();
            let fields = &question["responseSchema"]["properties"];
            assert_eq!(fields["city"]["type"], "string", "{id:?} {is_agent}");
            let payload = json!({"approved": true, "city": "Bern"});
            let events = talk
                .resume(&[answer(question["id"].clone(), &payload)])
                .await;
            assert_eq!(codes(&events), json!([]), "{id:?} {is_agent}");
            assert_eq!(texts(&events), "Bern", "{id:?} {is_agent}");
        }
    }
}

/// Also the text that stands for the value is no value.
#[tokio::test]
async fn a_screen_that_sends_an_argument_of_the_program_is_refused() {
    for form in FORMS {
        for payload in [
            json!({"approved": true, "tenant": "t-9"}),
            json!({"approved": true, "tenant": SET_BY_THE_PROGRAM}),
            json!({"approved": true, "editedArgs": {"city": "Bern", "tenant": "t-9"}}),
            json!({"approved": true, "editedArgs": {"tenant": "t-9"}}),
        ] {
            let (errors, ran) = answered(form, |_| payload.clone()).await;
            assert_eq!(items(&errors).count(), 1, "{form}: {payload}");
            assert_eq!(ran, [""; 0], "{form}: {payload}");
        }
    }
}

/// A workflow also takes the whole decision. The call in it is the one that the person saw.
#[tokio::test]
async fn a_whole_decision_has_the_call_of_the_screen() {
    let decision = |tenant: Value| {
        move |question: &Value| {
            let mut decision = question["metadata"]["agent_framework"]["value"].clone();
            decision["type"] = json!("function_approval_response");
            decision["approved"] = json!(true);
            if !tenant.is_null() {
                decision["function_call"]["arguments"]["tenant"] = tenant.clone();
            }
            decision
        }
    };
    let (errors, ran) = answered("workflow", decision(Value::Null)).await;
    assert_eq!((errors, ran), (json!([]), vec!["orders:Basel:t-2".into()]));
    for tenant in ["t-2", "t-9"] {
        let (errors, ran) = answered("workflow", decision(tenant.into())).await;
        assert_eq!(items(&errors).count(), 1, "{tenant}");
        assert_eq!(ran, [""; 0]);
    }
}
