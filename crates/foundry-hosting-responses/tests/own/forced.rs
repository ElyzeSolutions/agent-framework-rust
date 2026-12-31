//! Arguments that the program sets: a person sees that, and not the value of the model.

use std::sync::Arc;

use serde_json::{Value, json};

use crate::support::approvals::{after, asking, decide, decisions, pending, question_with};
use crate::support::sessions::Sessions;
use crate::support::{Caller, host, input_of, text};

#[tokio::test]
async fn a_question_names_the_arguments_of_the_program() {
    let arguments = json!({"path": "/foo", "tenant": "secret-of-the-model"});
    let asked = question_with("ask-1", "call_1", &arguments).with_forced_arguments(["tenant"]);
    for is_stream in [false, true] {
        let agent = asking(&asked).then(after(vec![text("Deleted.")]));
        let sessions = Sessions::default();
        let host = host(&agent).sessions(Arc::new(sessions.clone()));
        let caller = Caller::local(host);
        let first = caller.say("Delete it", is_stream).await;
        let item = first.output_of("mcp_approval_request").remove(0);
        let seen: Value = serde_json::from_str(item["arguments"].as_str().unwrap()).unwrap();
        assert_eq!(
            seen,
            json!({"path": "/foo", "tenant": "set by the program"})
        );
        assert!(!first.body.contains("secret-of-the-model"));

        // The yes is for the call in the session, which stays as it was.
        let open = pending(&sessions.get(&first.id()).unwrap());
        assert_eq!(open[0]["function_call"]["arguments"], arguments);
        let yes = vec![decide(&first.question(), true)];
        let second = caller.reply_to(&first, yes, is_stream).await;
        assert_eq!(second.text(), "Deleted.");
        let input = input_of(&agent, 1);
        assert_eq!(decisions(&input), [("ask-1".to_owned(), true)]);
        assert!(!json!(input).to_string().contains("set by the program"));
    }
}
