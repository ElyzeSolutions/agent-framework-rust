//! The order of the parts of a request, before a turn takes the conversation.

use std::sync::Arc;

use agent_framework_core::ChatOptions;
use agent_framework_core::types::{Error, ErrorKind, JsonMap};
use agent_framework_foundry_hosting::{WorkflowSource, WorkflowTurn};
use agent_framework_foundry_hosting_invocations::{InvocationRequest, InvocationsWorkflowHost};
use serde_json::json;

use super::ticket;
use crate::support::Caller;
use crate::support::flows::{Notes, Ticket, ticket_turn, tickets};
use crate::support::states::States;

/// The parser of a program that breaks. In Python it can also give another type, and here the compiler refuses that.
#[tokio::test]
async fn test_parser_must_return_workflow_turn_before_the_turn_is_claimed_or_run() {
    for is_stream in [false, true] {
        let (made, calls) = (Notes::default(), Notes::default());
        let states = States::default();
        let (own_made, own_calls) = (made.clone(), calls.clone());
        let source = WorkflowSource::new(move |_: Arc<InvocationRequest>| {
            own_made.add("made");
            let workflow = tickets(&own_calls);
            async move { Ok(workflow) }
        });
        let parse = |_| async { Err(Error::new(ErrorKind::InvalidValue, "a secret")) };
        let host = InvocationsWorkflowHost::new(source, parse).state(Arc::new(states.clone()));
        let caller = Caller::local(host);
        for number in 1..=2 {
            let reply = caller.send(&ticket("T-1", is_stream)).await;
            assert!(!reply.is_stream());
            reply.assert_unprepared();
            // The function that builds the workflow runs before the parser.
            assert_eq!(made.all().len(), number);
        }
        assert_eq!(calls.all().len(), 0);
        assert_eq!(states.find("").await.len(), 0);
    }
}

#[tokio::test]
async fn test_factory_and_stored_state_are_read_before_the_parser_runs() {
    for is_stream in [false, true] {
        let states = States::default();
        let (order, own) = (Notes::default(), states.clone());
        let note = {
            let order = order.clone();
            move |what: &str| order.add(format!("{what} {}", own.seen().len()))
        };
        let note = Arc::new(note);
        let on_make = Arc::clone(&note);
        let source = WorkflowSource::new(move |_: Arc<InvocationRequest>| {
            on_make("factory");
            async { Ok(tickets(&Notes::default())) }
        });
        let parse = move |request: Arc<InvocationRequest>| {
            note("parser");
            async move { ticket_turn(&request.json()?) }
        };
        let host = InvocationsWorkflowHost::new(source, parse).state(Arc::new(states.clone()));
        let reply = Caller::local(host).send(&ticket("T-1", is_stream)).await;
        assert_eq!(reply.outputs().len(), 1);
        // The parser runs after the two reads of the state: the record of the call and the head of the conversation.
        assert_eq!(order.all(), ["factory 0", "parser 2"]);
        let seen = states.seen();
        assert!(seen[..2].iter().all(|line| line.starts_with("get ")));
        assert!(seen[1].starts_with("get lineage-"), "{seen:?}");
    }
}

#[tokio::test]
async fn test_client_kwargs_cannot_override_execution_controls() {
    for field in ["additional_function_arguments", "session"] {
        for executor in [None, Some("ticket-start")] {
            let (made, calls) = (Notes::default(), Notes::default());
            let (own_made, own_calls) = (made.clone(), calls.clone());
            let source = WorkflowSource::new(move |_: Arc<InvocationRequest>| {
                own_made.add("made");
                let workflow = tickets(&own_calls);
                async move { Ok(workflow) }
            });
            let parse = move |_| async move {
                let forged = (field.to_owned(), json!({"caller": "forged"}));
                let options = ChatOptions {
                    extra: JsonMap::from_iter([forged]),
                    ..ChatOptions::default()
                };
                let turn = WorkflowTurn::input(Ticket::new("T-1"));
                Ok(match executor {
                    Some(id) => turn.with_options_for(id, options),
                    None => turn.with_options(options),
                })
            };
            let host = InvocationsWorkflowHost::new(source, parse);
            let host = host.state(Arc::new(States::default()));
            let reply = Caller::local(host).send(&json!({})).await;
            reply.assert_only(400, "invalid_workflow_turn");
            assert_eq!(made.all().len(), 1);
            assert_eq!(calls.all().len(), 0);
        }
    }
}
