//! Answers with files and pictures.

use std::sync::Arc;

use agent_framework_core::types::{Content, ContentKind, Message, Role};
use agent_framework_testkit::ActingAgent;
use agent_framework_workflows::{
    AgentExecutor, Context, DataValue, Executor, Workflow, WorkflowBuilder, WorkflowData,
};
use serde_json::{Value, json};

use super::replies::Seen;
use crate::support::flows::{FlowCaller, Flows, result, texts};
use crate::support::{Reply, input_of, says, user};

/// Asks for a list of contents, for a text and for one content. An agent gets the list.
fn content_replies(seen: &Seen, recipient: &ActingAgent) -> Workflow {
    let ask = |_: String, ctx: Context| async move {
        ctx.ask_with_id::<String, Vec<Content>>("attachments", "attachments".to_owned());
        ctx.ask_with_id::<String, String>("text", "text".to_owned());
        ctx.ask_with_id::<String, Content>("single", "single".to_owned());
        Ok(())
    };
    let note = {
        let seen = Arc::clone(seen);
        move |question: &str, reply: DataValue| {
            let pair = vec![DataValue::new(question.to_owned()), reply];
            seen.lock().unwrap().push(DataValue::list(pair));
        }
    };
    let (many, one, text) = (note.clone(), note.clone(), note);
    let build = Executor::builder("content_replies").on(ask);
    let build = build.on_answer(
        move |it: String, reply: Vec<Content>, ctx: Context<Message>| {
            many(&it, reply.clone().into_value());
            async move {
                ctx.send(Message::new(Role::from("user"), reply));
                Ok(())
            }
        },
    );
    let build = build.on_answer(move |it: String, reply: String, ctx: Context<(), String>| {
        text(&it, reply.into_value());
        async move {
            ctx.output(format!("received {it}"));
            Ok(())
        }
    });
    let build = build.on_answer(
        move |it: String, reply: Content, ctx: Context<(), String>| {
            one(&it, reply.into_value());
            async move {
                ctx.output(format!("received {it}"));
                Ok(())
            }
        },
    );
    let start = build.build().unwrap();
    let recipient = AgentExecutor::new(Arc::new(recipient.clone())).id("recipient");
    let recipient = recipient.build().unwrap();
    let build = WorkflowBuilder::new(&start).name("content-replies");
    let build = build.output_from([&start, &recipient]);
    build.edge(&start, &recipient).build().unwrap()
}

/// The three questions, by their text.
fn questions(reply: &Reply) -> impl Fn(&str) -> String {
    let calls = reply.output_of("function_call");
    move |name| {
        let is_it = |call: &&Value| {
            let arguments: Value =
                serde_json::from_str(call["arguments"].as_str().unwrap()).unwrap();
            arguments["request"] == name
        };
        let call = calls.iter().find(is_it).unwrap();
        call["call_id"].as_str().unwrap().to_owned()
    }
}

fn attachments() -> Value {
    json!([
        {"type": "input_text", "text": "Read the attached files."},
        {"type": "input_file", "file_data": "data:application/pdf;base64,JVBERi0xLjQK", "filename": "guide.pdf"},
        {"type": "input_image", "image_url": "data:image/png;base64,aGVsbG8="},
        {"type": "input_file", "file_id": "file-pdf", "filename": "hosted.pdf"},
        {"type": "input_image", "file_id": "file-image"},
    ])
}

/// Each wrong answer is refused, and the questions stay open.
async fn assert_refuses_wrong(caller: &FlowCaller, first: &Reply, good: &[Value; 3]) {
    let id = questions(first);
    let [list, text, single] = good;
    let two =
        json!([{"type": "input_text", "text": "first"}, {"type": "input_text", "text": "second"}]);
    let wrong_image = json!([{"type": "input_image", "image_url": "data:image/png;base64"}]);
    let new = user(json!([{"type": "input_text", "text": "new input"}]));
    let wrong = [
        (
            vec![list.clone(), text.clone(), result(&id("single"), two)],
            "exactly one content part",
        ),
        (
            vec![
                result(&id("attachments"), wrong_image),
                text.clone(),
                single.clone(),
            ],
            "typed content workflow reply",
        ),
        (
            vec![list.clone()],
            "complete pending workflow request batch",
        ),
        (
            vec![list.clone(), text.clone(), single.clone(), new],
            "cannot be mixed with new input",
        ),
    ];
    for (replies, text) in wrong {
        let refused = caller.follow(replies, first).await;
        refused.assert_wrong(text);
        assert_eq!(refused.answer()["output"], json!([]));
    }
}

#[tokio::test]
async fn test_content_request_info_replies_convert_responses_parts() {
    for stream in [false, true] {
        let (seen, recipient) = (Seen::default(), says("safe"));
        let (of_flow, agent) = (Arc::clone(&seen), recipient.clone());
        let caller = Flows::new(move || content_replies(&of_flow, &agent)).caller();
        let first = caller.say("review").await;
        let id = questions(&first);
        let file = json!([
            {"type": "input_file", "file_url": "https://example.com/guide.pdf", "filename": "guide.pdf"},
        ]);
        let good = [
            result(&id("attachments"), attachments()),
            result(&id("text"), "plain text"),
            result(&id("single"), file),
        ];
        assert_refuses_wrong(&caller, &first, &good).await;
        assert!(seen.lock().unwrap().is_empty());

        let done = caller.follow_as(good.to_vec(), &first, stream).await;
        let mut said = texts(&done.complete());
        said.sort();
        assert_eq!(said, ["received single", "received text", "safe"]);
        let seen = seen.lock().unwrap().clone();
        let reply = |name: &str| {
            let pairs = seen.iter().map(|pair| pair.to_json().unwrap());
            pairs.into_iter().find(|pair| pair[0] == name).unwrap()[1].clone()
        };
        assert_eq!(reply("text"), "plain text");
        assert_eq!(reply("single")["type"], "uri");
        assert_eq!(reply("single")["uri"], "https://example.com/guide.pdf");
        assert_eq!(reply("single")["name"], "guide.pdf");
        assert_attachments(&reply("attachments"));
        assert_eq!(recipient.requests().len(), 1);
        let got = input_of(&recipient, 0);
        let got = got
            .iter()
            .find(|message| message["role"] == "user")
            .unwrap();
        assert_attachments(&got["contents"]);
    }
}

fn assert_attachments(value: &Value) {
    let contents: Vec<Content> = serde_json::from_value(value.clone()).unwrap();
    let types: Vec<_> = contents.iter().map(Content::type_name).collect();
    assert_eq!(
        types,
        ["text", "data", "data", "hosted_file", "hosted_file"]
    );
    assert_eq!(contents[0].as_text(), Some("Read the attached files."));
    let media = |index: usize| match &contents[index].kind {
        ContentKind::Data(media) => (media.uri.clone(), media.name.clone()),
        other => panic!("{other:?}"),
    };
    let guide = "data:application/pdf;base64,JVBERi0xLjQK".to_owned();
    assert_eq!(media(1), (guide, Some("guide.pdf".to_owned())));
    assert_eq!(media(2).0, "data:image/png;base64,aGVsbG8=");
    let file = |index: usize| match &contents[index].kind {
        ContentKind::HostedFile(file) => (file.file_id.clone(), file.name.clone()),
        other => panic!("{other:?}"),
    };
    assert_eq!(
        file(3),
        ("file-pdf".to_owned(), Some("hosted.pdf".to_owned()))
    );
    assert_eq!(file(4).0, "file-image");
}
