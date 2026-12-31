//! A screen shows that the program sets an argument, and gives no way to write it.

use agent_framework_core::types::SET_BY_THE_PROGRAM;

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
        assert_eq!(fields["editedArgs"], Value::Null);
        // The state does not take a value that does not count.
        assert_eq!(flow.state(), json!({"town": "Basel"}));
    }
}

/// From the question to the tool, with a change that the screen allows.
#[tokio::test]
async fn a_person_changes_another_argument() {
    let ran = Ran::new();
    let orders = ran.guarded("orders", &["city", "tenant"], "Orders of");
    let orders = orders.change(|spec| spec.forced_arguments = ["tenant".to_owned()].into());
    let arguments = json!({"city": "Basel", "tenant": "t-2"});
    let client = agent_framework_testkit::FakeClient::new([
        agent_framework_testkit::answer(vec![content(&call("orders", QUESTION, arguments))]),
        agent_framework_testkit::say("Done"),
    ]);
    let talk = Talk::new(screen(&client, orders), "thread");
    let asked = talk.ask("Which orders?").await;
    assert_eq!(
        asked[0]["responseSchema"]["properties"]["tenant"],
        Value::Null
    );
    let yes = answer(
        asked[0]["id"].clone(),
        &json!({"approved": true, "city": "Bern"}),
    );
    let events = talk.resume(&[yes]).await;
    assert_eq!(codes(&events), json!([]), "{events}");
    // This tool only writes what it gets. A tool that sets the value itself does not take it.
    assert_eq!(ran.all(), ["orders:Bern:t-2"]);
}
