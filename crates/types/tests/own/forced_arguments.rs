//! What a person sees of a call when the program sets some of its arguments.

use agent_framework_types::{Content, SET_BY_THE_PROGRAM};
use serde_json::{Value, json};

fn request(arguments: &Value) -> Content {
    let call = Content::function_call("call-1", "orders", arguments.to_string());
    Content::approval_request("question", call)
}

fn shown(request: &Content) -> Value {
    let call = request.shown_call().unwrap();
    call.as_function_call().unwrap().arguments_map().into()
}

#[test]
fn a_person_sees_that_the_program_sets_an_argument() {
    for given in [
        json!({"city": "Basel", "tenant": "t-2"}),
        json!({"city": "Basel", "tenant": 7}),
        json!({"city": "Basel"}),
    ] {
        let request = request(&given).with_forced_arguments(["tenant"]);
        let expected = json!({"city": "Basel", "tenant": SET_BY_THE_PROGRAM});
        assert_eq!(shown(&request), expected);
        // The call that runs is the one of the model.
        let call = &request.as_approval_request().unwrap().function_call;
        let call = call.as_function_call().unwrap();
        assert_eq!(Value::from(call.arguments_map()), given);
        // A store and a screen keep the names.
        let read: Content = serde_json::from_value(json!(request)).unwrap();
        assert_eq!(shown(&read), expected);
        let names: Vec<_> = read.forced_arguments().collect();
        assert_eq!(names, ["tenant"]);
    }
}

#[test]
fn a_request_without_such_arguments_shows_the_call_as_it_is() {
    let request = request(&json!({"city": "Basel"}));
    let same = request.clone().with_forced_arguments([""; 0]);
    assert_eq!(same, request);
    let call = &*request.as_approval_request().unwrap().function_call;
    assert_eq!(request.shown_call().as_deref(), Some(call));
    assert_eq!(Content::text("no question").shown_call(), None);
}
