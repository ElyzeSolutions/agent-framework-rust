//! Tools that wait for a person beside a surface that a second model designs.

use std::sync::Arc;

use agent_framework_ag_ui::{A2ui, A2uiAgent};
use agent_framework_core::types::Message;
use agent_framework_core::{Agent, ToolCall, Turn, from_fn};

use super::*;

/// How an agent makes surfaces.
#[derive(Debug, Clone, Copy)]
pub(super) enum Surfaces {
    None,
    /// The program puts the tool around the agent.
    Manual,
    /// The server does it for a request.
    Automatic,
}

impl Surfaces {
    pub(super) const ALL: [Self; 3] = [Self::None, Self::Manual, Self::Automatic];

    pub(super) fn around(
        self,
        agent: impl Agent + 'static,
        designer: &FakeClient,
        options: AgUiOptions,
    ) -> AgUiAgent {
        let a2ui = A2ui::new(Arc::new(designer.clone()));
        match self {
            Self::None => AgUiAgent::with_options(agent, options),
            Self::Manual => AgUiAgent::with_options(A2uiAgent::new(Arc::new(agent), a2ui), options),
            Self::Automatic => AgUiAgent::with_options(agent, options.a2ui(a2ui)),
        }
    }
}

/// A model that nobody may ask.
pub(super) fn never_paints() -> FakeClient {
    FakeClient::new([Reply::decide(|_| -> Reply {
        panic!("no surface must be made")
    })])
}

/// The rule reads the context of the client. It must see the same input after the yes.
#[tokio::test]
async fn test_endpoint_a2ui_approval_prepares_policy_from_effective_input() {
    for surfaces in [Surfaces::Manual, Surfaces::Automatic] {
        let ran = Ran::new();
        let policy = Provider::new("workspace").before(|turn: &mut Turn| {
            let mut texts = turn.input.iter().map(Message::text);
            if texts.any(|text| text.contains("Read-only workspace")) {
                turn.add_tool_middleware(from_fn(|_: &mut ToolCall, _| {
                    Box::pin(async { Err(abort("Workspace is read-only")) })
                }));
            }
        });
        let save = call_with_id("save", "save", "save-call", "{}");
        let client = FakeClient::new([reply(&[json!([save])]), says("Done.")]);
        let agent = ChatAgent::builder(client)
            .tools(ran.guarded("save", &[], "Saved"))
            .provider(policy);
        let agent = agent.build().unwrap();
        let agent = surfaces.around(agent, &never_paints(), AgUiOptions::new());
        let talk = Talk::new(agent, "context-policy");
        let with_context = |mut input: Value| {
            let entry = json!({"description": "Application mode", "value": "Read-only workspace"});
            input["context"] = json!([entry]);
            input
        };
        let paused = talk.send(&with_context(user("Save"))).await;
        let id = interrupts_in(&paused)[0]["id"].clone();
        let answer = json!({"messages": [], "resume": [agree(id)]});
        let events = talk.send(&with_context(answer)).await;
        assert_eq!(codes(&events), json!(["MiddlewareFailure"]));
        assert_eq!(ran.all(), [""; 0]);
        assert_eq!(results_in(&events), json!([]));
    }
}

/// After the yes, the surface beside the tool comes to its end too, and the same yes again does nothing new.
#[tokio::test]
async fn test_endpoint_a2ui_approval_completes_internal_render_handoff() {
    let ran = Ran::new();
    let both = json!([
        call_with_id("save", "save", "save-call", "{}"),
        call_with_id(
            "generate",
            "generate_a2ui",
            "generate-call",
            json!({"intent": "create"})
        ),
    ]);
    let client = FakeClient::new([reply(&[both]), says("Done.")]);
    let agent = chat_agent(&client, ran.guarded("save", &[], "Saved"));
    let designer = FakeClient::new((0..5).map(|_| says("Cannot render")));
    let agent = Surfaces::Manual.around(agent, &designer, AgUiOptions::new());
    let talk = Talk::new(agent, "render-handoff");
    let questions = talk.ask("Save and render").await;
    assert_eq!(len(&questions), 1);
    assert_eq!((ran.all().len(), designer.calls()), (0, 0));

    let yes = [agree(questions[0]["id"].clone())];
    for turn in ["yes", "yes again"] {
        let events = talk.resume(&yes).await;
        no_error(&events);
        let ids = each(&of_type(&events, "TOOL_CALL_RESULT"), "toolCallId");
        assert_eq!(
            sorted(&ids),
            ["generate-call", "save-call"],
            "{turn}: {events}"
        );
        assert_eq!(ran.all(), ["save"]);
        assert_eq!(designer.calls(), 3);
    }
}

fn sorted(ids: &Value) -> Vec<&str> {
    let mut ids: Vec<_> = items(ids).map(|id| id.as_str().unwrap()).collect();
    ids.sort_unstable();
    ids
}
