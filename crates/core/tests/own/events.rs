//! The events of a run, as a program outside of the crate makes and reads them.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use agent_framework_core::types::{ChatResponse, ChatResponseUpdate};
use agent_framework_core::{
    BoxFuture, CallPurpose, ChatClient, ChatOptions, ChatRequest, ChatStream, ClientInfo,
    PrefixPart, ResponseStream, RunEvent, RunObserver, ToolStatus, Verdict,
};

/// Writes down the events and the requests in one list.
#[derive(Default)]
struct Diary(Mutex<Vec<String>>);

impl Diary {
    fn write(&self, line: impl Into<String>) {
        self.0.lock().unwrap().push(line.into());
    }
}

impl RunObserver for Diary {
    fn event<'a>(&'a self, event: &'a RunEvent) -> BoxFuture<'a, Verdict> {
        // The two dots are for fields that a later version adds.
        self.write(match event {
            RunEvent::Waiting { until, .. } => {
                assert!(*until > Instant::now());
                "waiting".to_owned()
            }
            other => format!("{other:?}"),
        });
        Box::pin(std::future::ready(Verdict::Continue))
    }
}

/// A service that says 429 one time.
struct Busy(ClientInfo, Arc<Diary>);

impl ChatClient for Busy {
    fn info(&self) -> &ClientInfo {
        &self.0
    }

    fn respond(&self, request: ChatRequest) -> ChatStream {
        let service = Arc::clone(&self.1);
        ResponseStream::generate(move |out| async move {
            for status in [429, 200] {
                service.write(format!("request: {status}"));
                if status == 429 {
                    let until = Instant::now() + Duration::from_secs(60);
                    // The transport gets the values of a call, so an observer in them is within its reach.
                    if let Some(observer) = request.call.values.get::<Arc<dyn RunObserver>>() {
                        observer.event(&RunEvent::waiting(until)).await;
                    }
                }
            }
            out.send(ChatResponseUpdate::text_part("Hello")).await;
            Ok(ChatResponse::default())
        })
    }
}

#[tokio::test]
async fn a_busy_service_gives_a_wait_before_the_second_try() {
    let diary = Arc::new(Diary::default());
    let observer: Arc<dyn RunObserver> = Arc::<Diary>::clone(&diary);
    let mut request = ChatRequest::new(Vec::new(), ChatOptions::default());
    request.call.values = request.call.values.with(observer);
    let client = Busy(ClientInfo::default(), Arc::clone(&diary));
    client.respond(request).finish().await.unwrap();
    let lines = diary.0.lock().unwrap();
    assert_eq!(*lines, ["request: 429", "waiting", "request: 200"]);
}

#[test]
fn a_program_fills_the_facts_of_a_model_call() {
    let second = Duration::from_secs(1);
    let mut event = RunEvent::model_call_ended(2, second * 9);
    if let RunEvent::ModelCallEnded {
        first_output,
        first_text,
        longest_silence,
        attempts,
        ..
    } = &mut event
    {
        assert_eq!(
            (*first_output, *first_text, *longest_silence),
            (None, None, None)
        );
        assert_eq!(*attempts, 1);
        (*first_text, *attempts) = (Some(second), 2);
    }
    let text = format!("{event:?}");
    assert!(
        text.contains("index: 2") && text.contains("first_text: Some(1s)"),
        "{text}"
    );
    assert!(text.contains("attempts: 2"), "{text}");
}

#[test]
fn a_program_can_make_each_event() {
    let events = [
        RunEvent::model_call_started(1, CallPurpose::Turn),
        RunEvent::prefix_changed(PrefixPart::Instructions),
        RunEvent::tool_started("id", "call", "name"),
        RunEvent::tool_ended("id", ToolStatus::Completed, Duration::ZERO),
        RunEvent::messages_taken(vec!["m".to_owned()]),
        RunEvent::compaction_started("truncation"),
        RunEvent::compaction_ended(900, 300),
        RunEvent::SessionChanged,
    ];
    let names = events.map(|event| format!("{event:?}").split(' ').next().unwrap().to_owned());
    assert_eq!(
        names,
        [
            "ModelCallStarted",
            "PrefixChanged",
            "ToolStarted",
            "ToolEnded",
            "MessagesTaken",
            "CompactionStarted",
            "CompactionEnded",
            "SessionChanged",
        ]
    );
}
