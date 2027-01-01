//! Tests that the Python version does not have.
#![cfg(test)]

#[path = "../common/service.rs"]
mod service;

use agent_framework_core::types::{Content, Error, FinishReason, Message, Role};
use agent_framework_core::{ChatOptions, Tool, ToolChoice};
use agent_framework_testkit::{FakeTransport, HttpReply};
use agent_framework_typesafe::plan::{PreviousCalls, ToolCallPlan};
use agent_framework_typesafe::{
    Answer, Question, Questions, SystemOneResponse, TypeSafeChatClient,
};
use http::StatusCode;
use serde_json::{Value, json};

use service::{
    ask, asking, body, choice, client_of, hello, noul, reply, send, usual_reply, with_tool,
};

fn plan(tool: Tool, choice: &ToolChoice) -> Result<Option<ToolCallPlan>, Error> {
    ToolCallPlan::new(&[tool], choice, &Questions::new(), &PreviousCalls::new())
}

/// The variants have descriptions, so `schemars` writes one constant for each.
#[derive(serde::Deserialize, schemars::JsonSchema)]
enum City {
    /// In France.
    Paris,
    /// In Italy.
    Rome,
}

#[derive(serde::Deserialize, schemars::JsonSchema)]
#[expect(dead_code, reason = "only its schema counts")]
struct Trip {
    /// Where to go.
    city: City,
    fast: Option<bool>,
}

#[test]
fn arguments_of_a_rust_type_become_questions() {
    let tool = Tool::new("travel", "Travels.", async |_: Trip| "done");
    let plan = plan(tool, &ToolChoice::REQUIRED).unwrap().unwrap();
    let names: Vec<_> = plan.questions().names().collect();
    let expected = [
        "__af_tool__.t0.a0.value",
        "__af_tool__.t0.a1.present",
        "__af_tool__.t0.a1.value",
    ];
    assert_eq!(names, expected);
    let answers = body(json!({
        "__af_tool__.t0.a0.value": choice("v1"),
        "__af_tool__.t0.a1.present": noul(0.4),
    }));
    let answers = SystemOneResponse::read(answers.to_string().as_bytes()).unwrap();
    let (_, arguments) = plan.read(&answers).unwrap().unwrap();
    assert_eq!(Value::from(arguments), json!({"city": "Rome"}));
}

#[test]
fn a_definition_that_points_to_itself_has_an_end() {
    let again = json!({"anyOf": [{"$ref": "#/$defs/again"}, {"type": "null"}]});
    let schema = json!({
        "$defs": {"again": again},
        "type": "object",
        "properties": {"value": {"$ref": "#/$defs/again"}},
    });
    let error = plan(Tool::declaration("x", "", schema), &ToolChoice::REQUIRED);
    let error = error.err().unwrap();
    assert!(error.message().contains("nested too deeply"));
}

fn turn() -> Vec<Message> {
    let call = Content::function_call("1", "noop", serde_json::Map::new());
    vec![
        Message::user("go"),
        Message::new(Role::ASSISTANT, vec![call]),
    ]
}

#[test]
fn the_model_answers_after_its_last_tool() {
    let server = FakeTransport::new().otherwise(reply(json!({
        "urgent": noul(0.9), "__af_tool__.route": choice("t0"),
    })));
    let tool = || with_tool(Tool::declaration("noop", "", json!({})));
    let client = client_of(&server);
    let reason = |messages, options| {
        let answer = send(&client, messages, options).unwrap();
        answer.finish_reason.unwrap()
    };
    assert_eq!(reason(turn(), tool()), FinishReason::STOP);
    // A person asked again, so the count begins again.
    let mut next = turn();
    next.push(Message::user("once more"));
    assert_eq!(reason(next, tool()), FinishReason::TOOL_CALLS);
    // The program asks for a tool, so the count does not matter.
    let options = ChatOptions {
        tool_choice: Some(ToolChoice::REQUIRED),
        ..tool()
    };
    assert_eq!(reason(turn(), options), FinishReason::TOOL_CALLS);
}

/// Without a tool the names are reserved too: an answer with such a name would be taken for one about a tool in the next request.
#[test]
fn a_reserved_name_is_refused_without_a_tool() {
    let own = Questions::new().with("__af_tool__.route", Question::noul("?"));
    let options = ChatOptions {
        response_format: Some(own.into()),
        ..ChatOptions::default()
    };
    assert!(ask(options).unwrap_err().message().contains("reserved"));
}

#[test]
fn all_kinds_of_answers_are_read() {
    let score = json!({
        "type": "score", "score": 1.7, "confidence": 0.8,
        "legend": {"0": "low", "1": {"text": "middle"}, "2": "high"},
        "probabilities": {"0": 0.1, "1": 0.1, "2": 0.8},
    });
    let place = json!({"top": 0.1, "bottom": 0.2, "left": 0.3, "right": 0.4});
    let answers = json!({
        "score": score,
        "place": {"type": "box", "box": place, "confidence": null},
        "later": {"type": "a kind of tomorrow"},
    });
    let read = SystemOneResponse::read(body(answers).to_string().as_bytes()).unwrap();
    assert_eq!(read.score("score"), Some(1.7));
    assert!(matches!(&read.answers["score"], Answer::Score { legend, .. } if legend[&2] == "high"));
    assert!(
        matches!(&read.answers["place"], Answer::Box { r#box, .. } if (r#box.top - 0.1).abs() < 1e-9)
    );
    assert!(!read.answers.contains_key("later"));
    let again = serde_json::to_vec(&read).unwrap();
    assert_eq!(SystemOneResponse::read(&again).unwrap(), read);
}

#[test]
fn a_missing_answer_is_an_error() {
    let server = FakeTransport::new().reply(reply(json!({"other": noul(1.0)})));
    let error = send(&client_of(&server), hello(), asking()).unwrap_err();
    assert!(
        error
            .message()
            .contains("missing configured answers: urgent")
    );
}

#[test]
fn a_score_after_a_tool_is_short() {
    for (number, text) in [
        (2.0, "2"),
        (0.0, "0"),
        (1.234_567_89, "1.23457"),
        (0.012_345_678, "0.0123457"),
        (123_456.7, "123457"),
        (9.999_999_9, "10"),
        (0.000_012_345_678, "1.23457e-05"),
        (0.000_099_999_99, "0.0001"),
        (1_234_567.0, "1.23457e+06"),
        (999_999.9, "1e+06"),
    ] {
        let score = json!({
            "type": "score", "score": number, "confidence": 1.0, "legend": {}, "probabilities": {},
        });
        let server = FakeTransport::new().reply(reply(json!({"level": score})));
        let mut messages = turn();
        let result = Content::function_result("1", "done");
        messages.push(Message::new(Role::TOOL, vec![result]));
        let level = Questions::new().with("level", Question::score(["low", "high"]));
        let options = ChatOptions {
            response_format: Some(level.into()),
            ..ChatOptions::default()
        };
        let answer = send(&client_of(&server), messages, options).unwrap();
        assert_eq!(answer.text(), format!("done\nlevel: {text}"));
    }
}

#[test]
fn an_error_names_the_field_and_not_its_value() {
    let entry = json!({"loc": ["body", "state"], "msg": "Field required", "input": "a secret"});
    let refusal = json!({"detail": [entry]}).to_string();
    let refusal = HttpReply::status(StatusCode::UNPROCESSABLE_ENTITY, refusal);
    let refusal = refusal.with_header("x-typesafe-request-id", "r-1");
    let server = FakeTransport::new().reply(refusal);
    let error = send(&client_of(&server), hello(), asking()).unwrap_err();
    let expected = "Invalid TypeSafe request: 422 state: Field required (request_id=r-1)";
    assert_eq!(error.message(), expected);
    assert!(!format!("{error:?}").contains("secret"));
}

#[test]
fn no_secret_is_shown() {
    let client = TypeSafeChatClient::builder()
        .api_key("a-secret-key")
        .base_url("https://typesafe.example")
        .connect_with(|_| Ok(FakeTransport::new().reply(usual_reply())))
        .build()
        .unwrap();
    assert!(!format!("{client:?}").contains("secret"));
    for url in [
        "typesafe.example",
        "https://name:letmein@typesafe.example",
        "https://typesafe.example/?key=letmein",
    ] {
        let client = TypeSafeChatClient::builder().api_key("k").base_url(url);
        let error = client.build().unwrap_err();
        assert!(!error.message().contains("letmein"));
    }
}

/// With a tool that must run, the model never had the word for no tool.
#[test]
fn no_tool_is_no_answer_when_one_must_run() {
    let tool = || Tool::declaration("noop", "", json!({}));
    let answers = body(json!({"__af_tool__.route": choice("none")}));
    let answers = SystemOneResponse::read(answers.to_string().as_bytes()).unwrap();
    let two = [tool(), Tool::declaration("other", "", json!({}))];
    let read = |choice: &ToolChoice| {
        let plan = ToolCallPlan::new(&two, choice, &Questions::new(), &PreviousCalls::new());
        let plan = plan.unwrap().unwrap();
        plan.read(&answers).map(|call| call.is_some())
    };
    assert!(!read(&ToolChoice::AUTO).unwrap());
    read(&ToolChoice::REQUIRED).unwrap_err();
}

/// A value that breaks the schema would only fail when the tool runs.
#[test]
fn values_that_do_not_fit_their_type_are_refused() {
    let plan_of = |value: Value| {
        let schema = json!({
            "type": "object", "properties": {"value": value}, "required": ["value"],
        });
        plan(Tool::declaration("x", "", schema), &ToolChoice::REQUIRED)
    };
    for wrong in [
        json!({"type": "string", "const": 1}),
        json!({"type": "integer", "enum": [1, "two"]}),
    ] {
        let error = plan_of(wrong).err().unwrap();
        assert!(
            error.message().contains("does not match declared type"),
            "{error}"
        );
    }
    plan_of(json!({"type": ["string", "null"], "enum": ["a", null]})).unwrap();
    // `1` fits both parts, so it fits no `oneOf`.
    let one_of = json!({"oneOf": [{"const": 1}, {"const": 1.0}, {"const": 2}, {"const": 3}]});
    let plan = plan_of(one_of).unwrap().unwrap();
    let asked = Value::from(plan.questions().to_json()).to_string();
    assert!(asked.contains('3') && !asked.contains("1.0"), "{asked}");
}
