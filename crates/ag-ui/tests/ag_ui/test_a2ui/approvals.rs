//! Questions to a person come before a surface.

use agent_framework_agent::ChatAgent;
use agent_framework_core::types::{Message, Role};
use agent_framework_core::{MiddlewareSet, Session, ToolCall, from_fn};
use agent_framework_testkit::tool;

use super::*;
use crate::support::{Acting, Ran, call_with_id};

/// All parts of a run.
async fn contents_of(agent: &dyn Agent, input: Message, session: Option<&Session>) -> Vec<Content> {
    let mut request = RunRequest::new(input);
    request.session = session.cloned();
    let mut stream = agent.respond(request);
    in_time(async {
        let mut contents = Vec::new();
        while let Some(update) = stream.next().await {
            contents.extend(update.unwrap().contents);
        }
        contents
    })
    .await
}

/// The questions, each with the name of its tool.
fn questions(contents: &[Content]) -> Vec<(&Content, &str)> {
    contents
        .iter()
        .filter_map(|content| {
            let call = content
                .as_approval_request()?
                .function_call
                .as_function_call()?;
            Some((content, call.name.as_str()))
        })
        .collect()
}

fn names(contents: &[Content]) -> Vec<&str> {
    questions(contents)
        .into_iter()
        .map(|(_, name)| name)
        .collect()
}

/// The texts of the results of this call.
fn results(contents: &[Content], call_id: &str) -> Vec<String> {
    let results = contents.iter().filter_map(Content::as_function_result);
    let results = results.filter(|result| result.call_id == call_id);
    results.map(|result| result.text().to_string()).collect()
}

fn decision(question: &Content, is_approved: bool) -> Message {
    Message::new(
        Role::USER,
        vec![question.to_approval_response(is_approved).unwrap()],
    )
}

/// A middleware of the program asks about each surface.
#[tokio::test]
async fn test_a2ui_preserves_application_approval_requests() {
    for is_approved in [false, true] {
        let ask = from_fn(|call: &mut ToolCall, next| {
            Box::pin(async move {
                if call.is_approved() {
                    return next.run(call).await;
                }
                let (id, call_id) = (call.context.id.clone(), call.context.call_id.clone());
                let arguments = Value::Object(call.arguments.clone()).to_string();
                let mut asked = Content::function_call(call_id, call.tool().name(), arguments);
                if let ContentKind::FunctionCall(body) = &mut asked.kind {
                    body.id = Some(id.clone());
                }
                call.output = Some(vec![Content::approval_request(id, asked)]);
                Ok(())
            })
        });
        let surface = call_with_id(
            "application-ui-approval",
            "generate_a2ui",
            "g1",
            json!({"intent": "create"}),
        );
        let planner = FakeClient::new([reply(&[json!([surface])]), says("Done.")]);
        let inner = ChatAgent::builder(planner).middleware(MiddlewareSet::new().with_tool(ask));
        let designer = designer(&card());
        let agent = A2uiAgent::new(Arc::new(inner.build().unwrap()), a2ui(&designer));
        let session = Session::new();

        let paused = contents_of(&agent, Message::user("Make a card"), Some(&session)).await;
        let asked = questions(&paused);
        assert_eq!(asked.len(), 1);
        let request = asked[0].0.as_approval_request().unwrap();
        assert_eq!(request.id, "application-ui-approval");
        assert_eq!(
            request.function_call.as_function_call().unwrap().call_id,
            "g1"
        );
        assert_eq!(designer.calls(), 0);
        assert!(
            paused
                .iter()
                .all(|content| content.as_function_result().is_none())
        );

        let resumed = contents_of(&agent, decision(asked[0].0, is_approved), Some(&session)).await;
        assert_eq!(names(&resumed), [""; 0]);
        assert_eq!(designer.calls(), usize::from(is_approved));
        let results = results(&resumed, "g1");
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].contains("rejected"), !is_approved, "{results:?}");
    }
}

/// An agent that nobody can look into asks for itself.
#[tokio::test]
async fn test_a2ui_opaque_agent_approval_stops_rendering() {
    let asks = Acting::new(|_, out| {
        Box::pin(async move {
            let call = Content::function_call("g1", "generate_a2ui", r#"{"intent":"create"}"#);
            let question = Content::approval_request("application-ui", call.clone());
            out.send(AgentResponseUpdate::new(vec![call, question]))
                .await;
            Ok(())
        })
    });
    let designer = designer(&card());
    let agent = A2uiAgent::new(Arc::new(asks), a2ui(&designer));
    let kinds = drive(&agent).await;
    assert_eq!(
        of(&kinds, "approval", "generate_a2ui"),
        [&json!(["approval", "generate_a2ui", "application-ui"])]
    );
    assert!(kinds.iter().all(|kind| kind[0] != "result"));
    assert_eq!(designer.calls(), 0);
}

/// The model wants money to go and a surface about it.
fn money_and_surface() -> Reply {
    let arguments = json!({"intent": "create", "target_surface_id": "approval-surface"});
    let surface = call("generate_a2ui", "generate-1", arguments);
    reply(&[json!([call("wire_money", "wire-1", "{}"), surface])])
}

/// Without a session nobody remembers the second call, so the question must have both.
#[tokio::test]
async fn test_core_a2ui_approval_pause_preserves_required_requests() {
    for has_session in [false, true] {
        let ran = Ran::new();
        let planner = FakeClient::new([money_and_surface(), money_and_surface()]);
        let inner = chat_agent(&planner, ran.guarded("wire_money", &[], "sent"));
        let designer = designer(&card());
        let agent = A2uiAgent::new(Arc::new(inner.clone()), a2ui(&designer));
        let session = || has_session.then(Session::new);
        let contents = contents_of(&agent, Message::user("make a card"), session().as_ref()).await;
        let expected: &[&str] = if has_session {
            &["wire_money"]
        } else {
            &["wire_money", "generate_a2ui"]
        };
        assert_eq!(names(&contents), expected);
        assert_eq!(ran.all(), [""; 0]);
        assert_eq!(designer.calls(), 0);
        assert_eq!(results(&contents, "generate-1"), [""; 0]);

        // The agent alone asks the same for a normal tool.
        let mut request = RunRequest::new("make a card");
        request.session = session();
        request
            .options
            .tools
            .push(tool("generate_a2ui", &[], |_| String::new()));
        let kinds = drive_with(&inner, request).await;
        let asked = kinds.iter().filter(|kind| kind[0] == "approval");
        let asked: Vec<_> = asked.map(|kind| kind[1].as_str().unwrap()).collect();
        assert_eq!(asked, expected);
    }
}

#[tokio::test]
async fn test_core_a2ui_approval_resume_completes_retained_generate_handoff() {
    let ran = Ran::new();
    let planner = FakeClient::new([money_and_surface(), says("Done.")]);
    let inner = chat_agent(&planner, ran.guarded("wire_money", &[], "sent"));
    let designer = FakeClient::new((0..5).map(|_| says("No render call")));
    let agent = A2uiAgent::new(Arc::new(inner), a2ui(&designer));
    let session = Session::new();
    let first = contents_of(&agent, Message::user("make a card"), Some(&session)).await;
    assert_eq!(names(&first), ["wire_money"]);
    assert_eq!((ran.all().len(), designer.calls()), (0, 0));

    let yes = decision(questions(&first)[0].0, true);
    let resumed = contents_of(&agent, yes, Some(&session)).await;
    assert_eq!(ran.all(), ["wire_money"]);
    assert_eq!((designer.calls(), planner.calls()), (3, 2));
    let results = results(&resumed, "generate-1");
    assert_eq!(results.len(), 1);
    let envelope: Value = serde_json::from_str(&results[0]).unwrap();
    assert_eq!(envelope["code"], "a2ui_recovery_exhausted");
}
