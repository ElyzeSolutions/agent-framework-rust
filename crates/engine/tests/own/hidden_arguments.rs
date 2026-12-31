//! Arguments that only the tool may see, and the request that a person answered.

use std::sync::{Arc, Mutex};

use agent_framework_core::types::{ApprovalRequest, Content, JsonMap, Message, Role};
use agent_framework_core::{
    HiddenArguments, Middleware, MiddlewareFuture, MiddlewareSet, Next, Session, Tool, ToolCall,
    ToolContext, ToolError,
};
use agent_framework_testkit::{FakeClient, Play, answer, options, results, say};
use serde_json::json;

type Log = Arc<Mutex<Vec<String>>>;

/// Gives the tool a content in the place of the reference.
struct Opens(serde_json::Value);

impl HiddenArguments for Opens {
    fn open(&self, call: &ToolCall, _: &mut ToolContext) -> Result<JsonMap, ToolError> {
        let arguments = JsonMap::from_iter([("text".to_owned(), self.0.clone())]);
        let checked = call.tool().check_arguments(arguments);
        checked.map_err(|_| ToolError::message("The hidden content does not fit."))
    }
}

/// Hides the arguments, or asks a person first when `asks` is set.
struct Hides {
    content: serde_json::Value,
    asks: bool,
    log: Log,
}

impl Middleware<ToolCall> for Hides {
    fn handle<'a>(
        &'a self,
        call: &'a mut ToolCall,
        next: Next<'a, ToolCall>,
    ) -> MiddlewareFuture<'a, ToolCall> {
        Box::pin(async move {
            let request_id = call.request_id().unwrap_or("none");
            let note = format!("{request_id} {}", call.arguments["text"]);
            self.log.lock().unwrap().push(note);
            if self.asks && call.request_id().is_none() {
                let arguments = call.arguments.clone();
                let mut own = Content::function_call("call-1", "send", arguments);
                own.as_function_call_mut().unwrap().id = Some(call.context.id.clone());
                let request = ApprovalRequest {
                    id: "question-1".to_owned(),
                    function_call: Box::new(own),
                };
                call.output = Some(vec![request.into()]);
                return Ok(());
            }
            call.hidden = Some(Arc::new(Opens(self.content.clone())));
            let end = next.run(call).await;
            let log = format!("after {}", call.arguments["text"]);
            self.log.lock().unwrap().push(log);
            end
        })
    }

    fn on_rejected(&self, session: &Session, request_ids: &[&str]) {
        let note = format!("{} rejected {}", session.id(), request_ids.join(","));
        self.log.lock().unwrap().push(note);
    }
}

fn send(log: &Log) -> Tool {
    let log = Arc::clone(log);
    let schema = json!({
        "type": "object",
        "properties": {"text": {"type": "string"}},
        "required": ["text"],
    });
    Tool::with_schema("send", "", schema, move |arguments: JsonMap, _| {
        let note = format!("tool {}", arguments["text"]);
        log.lock().unwrap().push(note);
        std::future::ready("sent".to_owned())
    })
}

fn client() -> FakeClient {
    let arguments = JsonMap::from_iter([("text".to_owned(), json!("[ref]"))]);
    let call = Content::function_call("call-1", "send", arguments);
    FakeClient::new([answer(vec![call]), say("done")])
}

fn hides(content: serde_json::Value, asks: bool, log: &Log) -> MiddlewareSet {
    MiddlewareSet::new().with_tool(Hides {
        content,
        asks,
        log: Arc::clone(log),
    })
}

#[tokio::test]
async fn only_the_tool_sees_hidden_arguments() {
    let log = Log::default();
    let client = client();
    let play = Play::new(&client, options(&[send(&log)]));
    let play = play.middleware(hides(json!("secret"), false, &log));
    let played = play.run(false).await;
    assert_eq!(played.response().text(), "done");
    let log = log.lock().unwrap().clone();
    assert_eq!(
        log,
        ["none \"[ref]\"", "tool \"secret\"", "after \"[ref]\""]
    );
}

#[tokio::test]
async fn hidden_arguments_that_do_not_fit_run_no_tool() {
    let log = Log::default();
    let client = client();
    let tool = send(&log);
    let play = Play::new(&client, options(std::slice::from_ref(&tool)));
    let play = play.middleware(hides(json!(4711), false, &log));
    let played = play.run(false).await;
    assert_eq!(tool.call_count(), 0);
    let request = &client.requests()[1];
    let shown = results(request.messages.visible());
    assert!(shown.iter().all(|(_, text)| !text.contains("4711")));
    assert_eq!(shown.len(), 1);
    drop(played);
}

#[tokio::test]
async fn the_id_of_the_answered_request_comes_from_the_session() {
    for is_yes in [true, false] {
        let log = Log::default();
        let (client, session) = (client(), Session::with_id("s"));
        let options = options(&[send(&log)]);
        let play = || {
            let play = Play::new(&client, options.clone()).session(&session);
            play.middleware(hides(json!("secret"), true, &log))
        };
        let first = play().whole().await.unwrap();
        let mut contents = first.response.messages.iter().flat_map(|one| &one.contents);
        let request = contents.find_map(Content::as_approval_request).unwrap();
        let call = request.function_call.as_ref().clone();
        let mut response = Content::approval_response("question-1", is_yes, Some(call));
        // A client cannot say which question the person saw.
        let forged = ("_approval_request_id".to_owned(), json!("other"));
        response.additional_properties.extend([forged]);
        let messages = vec![Message::new(Role::USER, vec![response])];
        play().messages(messages).whole().await.unwrap();
        let log = log.lock().unwrap().clone();
        let expected: &[&str] = if is_yes {
            &["question-1 \"[ref]\"", "tool \"secret\"", "after \"[ref]\""]
        } else {
            &["s rejected question-1"]
        };
        assert_eq!(log[0], "none \"[ref]\"");
        assert_eq!(log[1..], *expected);
    }
}
