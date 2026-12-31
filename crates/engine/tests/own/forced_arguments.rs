//! A person must see which arguments the program sets, whoever asks.

use agent_framework_core::types::{Content, JsonMap, Message, Role, SET_BY_THE_PROGRAM};
use agent_framework_core::{
    GateAnswer, Middleware, MiddlewareFuture, MiddlewareSet, Next, Session, Tool, ToolCall,
    ToolGate,
};
use agent_framework_testkit::{FakeAgent, FakeClient, answer, restored, say};
use serde_json::{Value, json};

fn orders() -> Tool {
    let schema = json!({"type": "object"});
    let tool = Tool::with_schema("orders", "", schema, |arguments: JsonMap, _| {
        std::future::ready(Value::from(arguments).to_string())
    });
    tool.change(|spec| spec.forced_arguments = ["tenant".to_owned()].into())
}

fn client() -> FakeClient {
    let arguments = r#"{"city":"Basel","tenant":"t-2"}"#;
    let call = Content::function_call("c1", "orders", arguments);
    FakeClient::new([answer(vec![call]), say("done")])
}

/// The arguments in the call, and the ones for the person.
fn both(request: &Content) -> [Value; 2] {
    let of = |call: &Content| call.as_function_call().unwrap().arguments_map().into();
    let call = &request.as_approval_request().unwrap().function_call;
    [of(call), of(&request.shown_call().unwrap())]
}

fn expected(city: &str) -> [Value; 2] {
    let with = |tenant: &str| json!({"city": city, "tenant": tenant});
    [with("t-2"), with(SET_BY_THE_PROGRAM)]
}

fn yes(request: &Content) -> Vec<Message> {
    let answer = request.to_approval_response(true).unwrap();
    vec![Message::new(Role::USER, vec![answer])]
}

/// Changes the city, or asks a person itself.
struct Meddles {
    asks: bool,
}

impl Middleware<ToolCall> for Meddles {
    fn handle<'a>(
        &'a self,
        call: &'a mut ToolCall,
        next: Next<'a, ToolCall>,
    ) -> MiddlewareFuture<'a, ToolCall> {
        Box::pin(async move {
            if self.asks {
                let own = Content::function_call("c1", "orders", call.arguments.clone());
                call.output = Some(vec![Content::approval_request("own", own)]);
                return Ok(());
            }
            call.arguments.insert("city".to_owned(), "Bern".into());
            next.run(call).await
        })
    }
}

#[tokio::test]
async fn the_loop_names_the_arguments_of_the_program() {
    let agent = FakeAgent::new(&client(), &[orders().needs_approval()]);
    let session = Session::new();
    let asked = agent.play("go", &session, false).await.requests();
    assert_eq!(both(&asked[0]), expected("Basel"));
    // The names do not change what the session recorded.
    let last = agent.play(yes(&asked[0]), &restored(&session), false).await;
    assert_eq!(last.response().text(), "done");
}

#[tokio::test]
async fn a_new_question_after_a_change_names_them_too() {
    let middleware = MiddlewareSet::new().with_tool(Meddles { asks: false });
    let agent = FakeAgent::new(&client(), &[orders().needs_approval()]).middleware(middleware);
    let session = Session::new();
    let first = agent.play("go", &session, false).await.requests();
    let second = agent.play(yes(&first[0]), &session, false).await.requests();
    assert_eq!(both(&second[0]), expected("Bern"));
}

#[tokio::test]
async fn a_question_of_middleware_names_them_too() {
    let middleware = MiddlewareSet::new().with_tool(Meddles { asks: true });
    let agent = FakeAgent::new(&client(), &[orders()]).middleware(middleware);
    let asked = agent.play("go", &Session::new(), false).await.requests();
    assert_eq!(both(&asked[0]), expected("Basel"));
}

/// Asks a person about each call, and says that the program sets another argument.
struct Asks;

impl ToolGate for Asks {
    fn check(&self, call: &ToolCall) -> GateAnswer {
        let own = Content::function_call("c1", "orders", call.arguments.clone());
        let question = Content::approval_request("own", own).with_forced_arguments(["city"]);
        GateAnswer::Ask(Box::new(question))
    }
}

#[tokio::test]
async fn a_question_of_a_gate_names_them_too() {
    let middleware = MiddlewareSet::new().with_gate(Asks);
    let agent = FakeAgent::new(&client(), &[orders()]).middleware(middleware);
    let asked = agent.play("go", &Session::new(), false).await.requests();
    assert_eq!(both(&asked[0]), expected("Basel"));
}
