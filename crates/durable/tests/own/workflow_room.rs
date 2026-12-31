//! The status has a limit, and a caller can answer all the same.

use std::sync::Arc;

use agent_framework_durable::names::qualify_request_id;
use agent_framework_durable::workflow::{CutData, StatusLimit};
use agent_framework_durable::{Backend as _, DurableWorkflow, Tasks};
use agent_framework_testkit::in_time;
use agent_framework_workflows::{
    Context, DataType, Executor, RequestInfo, SubWorkflow, Workflow, WorkflowBuilder,
};
use serde_json::Value;

use crate::bench::{Shop, asker, single};

/// The text of the status, as the scheduler saves it.
async fn status(shop: &Shop, run: &str) -> String {
    let state = shop.hub.run(run).await.unwrap().unwrap();
    state.status.unwrap().to_string()
}

async fn answered(shop: Shop, run: &str, open: &RequestInfo, question: &str) {
    let answer = shop.client.answer(run, &open.request_id, "yes");
    in_time(answer).await.unwrap();
    // The run has the whole question. Only the status has no room for it.
    assert_eq!(shop.texts(run).await, [format!("{question}=yes")]);
    shop.close().await;
}

#[tokio::test]
async fn a_question_that_is_larger_than_the_status_has_an_answer() {
    // In JSON each of them has two bytes.
    let question = "\n".repeat(300_000);
    let shop = Shop::new("Large", || single("Large", &asker("gate", "send")));
    let run = shop.client.start(&question).await.unwrap();
    let open = shop.question(&run).await;
    assert_eq!(open.source_executor_id, "gate");
    let cut = open.data.get::<CutData>().unwrap();
    assert_eq!(cut.data_type, DataType::named("string"));
    assert_eq!((cut.size, cut.start), (600_002, "\n".repeat(200)));
    let size = status(&shop, &run).await.len();
    assert!(size <= 512 * 1024, "{size}");
    answered(shop, &run, &open, &question).await;
}

/// A run of this workflow with a small status.
fn small(name: &str, limit: StatusLimit, make: fn() -> Workflow) -> Shop {
    let mut tasks = Tasks::new();
    let form = DurableWorkflow::new(move || Ok(make())).unwrap();
    let form = form.with_status_limit(limit);
    form.register(&mut tasks).unwrap();
    Shop::of(name, Arc::new(tasks))
}

async fn open(shop: &Shop, run: &str) -> Vec<RequestInfo> {
    in_time(async {
        loop {
            let open = shop.client.requests(run).await.unwrap();
            if !open.is_empty() {
                return open;
            }
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
    })
    .await
}

/// The largest question goes first. The small ones stay as they are.
#[tokio::test]
async fn only_the_largest_question_loses_its_data() {
    let shop = small("Sizes", StatusLimit::Utf16(4 * 1024), || {
        let ask = |_: String, ctx: Context<(), String>| async move {
            ctx.ask_with_id::<String, String>("small", "s".repeat(50));
            ctx.ask_with_id::<String, String>("large", "😀".repeat(1_000));
            Ok(())
        };
        let answered = |_: String, _: String, _: Context<(), String>| async move { Ok(()) };
        let ask = Executor::builder("ask").on(ask).on_answer(answered);
        single("Sizes", &ask.build().unwrap())
    });
    let run = shop.client.start("go").await.unwrap();
    let [small, large] = &*open(&shop, &run).await else {
        panic!("two questions");
    };
    assert_eq!(small.data.get::<String>(), Some("s".repeat(50)));
    assert_eq!(large.data.get::<String>(), None);
    // Four bytes for each character, and two for each quote.
    let cut = large.data.get::<CutData>().unwrap();
    assert_eq!((cut.size, cut.start), (4_004, "😀".repeat(200)));
    let text = status(&shop, &run).await;
    assert!(text.encode_utf16().count() * 2 <= 4 * 1024);
    shop.close().await;
}

/// Also the ids can need more than the limit. Then the next question comes when another one has its answer.
#[tokio::test]
async fn a_question_without_any_room_comes_when_others_have_their_answers() {
    const COUNT: usize = 40;
    let shop = small("Many", StatusLimit::Utf8(3 * 1024), || {
        let ask = |_: String, ctx: Context<(), String>| async move {
            for number in 0..COUNT {
                ctx.ask_with_id::<String, String>(&format!("ask-{number}"), "?".repeat(300));
            }
            Ok(())
        };
        let answered = |_: String, answer: String, ctx: Context<(), String>| async move {
            ctx.output(answer);
            Ok(())
        };
        let ask = Executor::builder("ask").on(ask).on_answer(answered);
        single("Many", &ask.build().unwrap())
    });
    let run = shop.client.start("go").await.unwrap();
    let mut left = COUNT;
    while left > 0 {
        let question = open(&shop, &run).await.swap_remove(0);
        let text = status(&shop, &run).await;
        assert!(text.len() <= 3 * 1024, "{}", text.len());
        let shown: Value = serde_json::from_str(&text).unwrap();
        let listed = shown["pending_requests"].as_array().unwrap().len();
        let hidden = shown["requests_hidden"].as_u64().unwrap_or_default();
        assert_eq!(listed + usize::try_from(hidden).unwrap(), left);
        let answer = shop.client.answer(&run, &question.request_id, "yes");
        in_time(answer).await.unwrap();
        left -= 1;
        in_time(async {
            while (shop.client.requests(&run).await.unwrap().iter())
                .any(|one| one.request_id == question.request_id)
            {
                tokio::time::sleep(std::time::Duration::from_millis(2)).await;
            }
        })
        .await;
    }
    assert_eq!(shop.texts(&run).await.len(), COUNT);
    shop.close().await;
}

/// The id of a question comes from the program, and it can be very long. It must not hide the question or the other ones.
#[tokio::test]
async fn a_long_id_hides_no_question() {
    let shop = small("Long", StatusLimit::Utf8(1_024), || {
        let ask = |_: String, ctx: Context<(), String>| async move {
            ctx.ask_with_id::<String, String>(&"x".repeat(512), "first".to_owned());
            ctx.ask_with_id::<String, String>("short", "second".to_owned());
            Ok(())
        };
        let answered = |question: String, answer: String, ctx: Context<(), String>| async move {
            ctx.output(format!("{question}={answer}"));
            Ok(())
        };
        let ask = Executor::builder("ask").on(ask).on_answer(answered);
        single("Long", &ask.build().unwrap())
    });
    let run = shop.client.start("go").await.unwrap();
    let mut seen = Vec::new();
    while seen.len() < 2 {
        let question = open(&shop, &run).await.swap_remove(0);
        let text = status(&shop, &run).await;
        assert!(text.len() <= 1_024, "{}", text.len());
        if !seen.contains(&question.request_id) {
            let answer = shop.client.answer(&run, &question.request_id, "yes");
            in_time(answer).await.unwrap();
            seen.push(question.request_id);
        }
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    }
    let mut texts = shop.texts(&run).await;
    texts.sort_unstable();
    assert_eq!(texts, ["first=yes", "second=yes"]);
    shop.close().await;
}

/// The address of a question leads to an inner run that has no room in the status, too.
#[tokio::test]
async fn an_inner_run_without_room_takes_its_answer() {
    const COUNT: u64 = 60;
    let shop = small("Runs", StatusLimit::Utf8(1_200), || {
        let split = |_: String, ctx: Context<String>| async move {
            for number in 0..COUNT {
                ctx.send(number.to_string());
            }
            Ok(())
        };
        let split = Executor::function("split", split).unwrap();
        let inner = single("Inner", &asker("gate", "approve"));
        let inner = SubWorkflow::new("sub", &inner).direct_output();
        let inner = inner.build().unwrap();
        let build = WorkflowBuilder::new(&split).name("Runs");
        let build = build.output_from([&inner]).edge(&split, &inner);
        build.build().unwrap()
    });
    let run = shop.client.start("go").await.unwrap();
    let listed = open(&shop, &run).await.len();
    assert!(listed < 60, "{listed}");
    let text = status(&shop, &run).await;
    assert!(
        text.len() <= 1_200 && text.contains("subworkflows_hidden"),
        "{text}"
    );
    for number in 0..COUNT {
        let address = qualify_request_id("sub", number, "approve");
        let answer = shop.client.answer(&run, &address, "yes");
        in_time(answer).await.unwrap();
    }
    assert_eq!(shop.texts(&run).await.len(), 60);
    shop.close().await;
}
