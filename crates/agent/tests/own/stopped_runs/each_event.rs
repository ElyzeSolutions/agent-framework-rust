//! A person stops the run, or the reader leaves, at each step that an observer hears of. Each later request must be one that a service
//! accepts.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use agent_framework_core::{BoxFuture, RunEvent, RunObserver, Verdict};
use agent_framework_engine::pending_approvals;

use super::*;

/// Ends the run at the event with this number.
struct AtEvent {
    number: usize,
    end: End,
    stop: StopToken,
    seen: AtomicUsize,
}

impl AtEvent {
    fn is_reached(&self) -> bool {
        self.seen.load(Ordering::SeqCst) >= self.number
    }
}

impl RunObserver for AtEvent {
    fn event<'a>(&'a self, _: &'a RunEvent) -> BoxFuture<'a, Verdict> {
        Box::pin(async move {
            let number = self.seen.fetch_add(1, Ordering::SeqCst) + 1;
            if number == self.number {
                match self.end {
                    End::Stop => self.stop.stop("the button"),
                    // The reader leaves while the run waits here.
                    End::Drop => pending().await,
                }
            }
            Verdict::Continue
        })
    }
}

/// One conversation that goes on over several runs.
struct Chat {
    saves_each_call: bool,
    keeps_stopped_runs: bool,
    log: Log,
    session: Session,
}

impl Chat {
    fn new(saves_each_call: bool, keeps_stopped_runs: bool) -> Self {
        Self {
            saves_each_call,
            keeps_stopped_runs,
            log: Log::default(),
            session: Session::new(),
        }
    }

    fn agent(&self, client: &FakeClient) -> ChatAgent {
        let [_, quick] = tools(&self.log);
        let log = self.log.clone();
        let asks = tool("asks", &[], move |_| {
            log.add("asks".to_owned());
            "yes".to_owned()
        });
        let agent = builder(client).save_stopped_runs(self.keeps_stopped_runs);
        let agent = agent.save_each_call(self.saves_each_call);
        agent.tools([quick, asks.needs_approval()]).build().unwrap()
    }

    /// One more run, after the program saved the session and started again. Its requests must be good ones.
    async fn run(&mut self, input: Message, answers: Vec<Reply>, place: &str) {
        self.session = reloaded(&self.session);
        let client = FakeClient::new(answers);
        let agent = self.agent(&client);
        let end = in_time(agent.run(input).session(&self.session)).await;
        end.unwrap_or_else(|error| panic!("{place}: {error}"));
        check(&client, place);
    }

    /// The person says yes to all that waits.
    fn yes(&self) -> Option<Message> {
        let requests = pending_approvals(&self.session).unwrap();
        let yes = requests.values().map(|one| one.to_approval_response(true));
        let yes: Vec<Content> = yes.map(Result::unwrap).collect();
        (!yes.is_empty()).then(|| Message::new(Role::USER, yes))
    }
}

/// Each call has one result directly behind it, and each result has its call.
fn check(client: &FakeClient, place: &str) {
    for request in client.requests() {
        let messages: Vec<&Message> = request.messages.visible().collect();
        let lines = describe(messages.iter().copied());
        assert_eq!(broken_pair(messages), None, "{place}: {lines:?}");
    }
}

fn count(lines: &[String], line: &str) -> usize {
    lines.iter().filter(|one| *one == line).count()
}

fn asks(number: usize) -> Reply {
    let quick = call(&format!("quick{number}"), "quick");
    answer(vec![quick, call(&format!("asks{number}"), "asks")]).into()
}

fn uses_tool(id: &str) -> Reply {
    answer(vec![call(id, "quick")]).into()
}

/// Works until the event, or to the end. `false`: the run has no event with this number.
async fn run_to(chat: &Chat, first: Reply, end: End, number: usize, place: &str) -> bool {
    let client = FakeClient::new([first, say("done").into()]);
    let stop = StopToken::new();
    let observer = Arc::new(AtEvent {
        number,
        end,
        stop: stop.clone(),
        seen: AtomicUsize::new(0),
    });
    let agent = chat.agent(&client);
    let run = agent.run("work").session(&chat.session);
    let run = run.stop(&stop).observer(Arc::<AtEvent>::clone(&observer));
    let mut stream = run.stream();
    let mut is_over = false;
    in_time(async {
        while !is_over && !(end == End::Drop && observer.is_reached()) {
            tokio::select! {
                biased;
                next = stream.next() => is_over = !matches!(next, Some(Ok(_))),
                () = tokio::task::yield_now() => {}
            }
        }
    })
    .await;
    drop(stream);
    check(&client, place);
    observer.is_reached()
}

#[tokio::test]
async fn each_request_after_an_end_at_any_event_is_valid() {
    for (end, saves_each_call) in WAYS {
        for (keeps, has_approval) in [(true, false), (true, true), (false, false), (false, true)] {
            for number in 1..60_usize {
                let place = format!("{end:?} {saves_each_call} {keeps} {has_approval} {number}");
                let mut chat = Chat::new(saves_each_call, keeps);
                let first = if has_approval {
                    asks(1)
                } else {
                    uses_tool("quick1")
                };
                if !run_to(&chat, first, end, number, &place).await {
                    assert!(number > 3, "{place}");
                    break;
                }
                let has_started = !chat.log.is_empty();
                // A new question, and not an answer to the request.
                let answers = vec![uses_tool("next"), say("good").into()];
                chat.run(Message::user("next"), answers, &place).await;
                if let Some(yes) = chat.yes() {
                    let answers = vec![uses_tool("later"), say("fine").into()];
                    chat.run(yes, answers, &place).await;
                }
                chat.run(Message::user("more"), vec![say("ok").into()], &place)
                    .await;
                let history = describe(&saved_history(&chat.session));
                if keeps {
                    assert_eq!(count(&history, "user:text:work"), 1, "{place}: {history:?}");
                }
                for id in ["quick1", "asks1"] {
                    let calls = count(&history, &format!("assistant:function_call:{id}"));
                    let results = count(&history, &format!("tool:function_result:{id}"));
                    assert!(calls <= 1, "{place}: {history:?}");
                    // Without the stopped run, the history can miss the calls that the person approved later.
                    let is_whole = results == calls || !keeps && calls == 0 && results == 1;
                    assert!(is_whole, "{place}: {history:?}");
                }
                // Without an approval, the other runs use the tool one time.
                let ran = chat.log.take().len();
                if !has_approval {
                    assert_eq!(ran, 1 + usize::from(has_started), "{place}");
                }
            }
        }
    }
}

/// The person never answers a request. A new one takes its place, but the history keeps the calls of the old one.
#[tokio::test]
async fn calls_that_nobody_answered_are_in_no_request() {
    for saves_each_call in [false, true] {
        let place = format!("{saves_each_call}");
        let mut chat = Chat::new(saves_each_call, false);
        for number in 1..4 {
            let answers = vec![uses_tool(&format!("free{number}")), asks(number)];
            chat.run(Message::user("work"), answers, &place).await;
        }
        assert_eq!(chat.log.take(), ["quick"; 3]);
        let yes = chat.yes().unwrap();
        let answers = vec![uses_tool("later"), say("fine").into()];
        chat.run(yes, answers, &place).await;
        assert_eq!(chat.log.take(), ["quick", "asks", "quick"], "{place}");
        chat.run(Message::user("more"), vec![say("ok").into()], &place)
            .await;
    }
}
