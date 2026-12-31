//! The address of a question. Each open question has its own one, whatever id the program gave.

use agent_framework_core::types::Content;
use agent_framework_durable::names::answer_event_name;
use agent_framework_durable::workflow::WorkflowPlace;
use agent_framework_testkit::{FakeClient, answer, in_time, say};
use agent_framework_workflows::{
    AgentExecutorResponse, Context, Executor, RequestInfo, SubWorkflow, Workflow, WorkflowBuilder,
    WorkflowEvent,
};
use futures_util::TryStreamExt as _;
use serde_json::{Value, json};

use crate::bench::{Notes, Shop, asker, node, permission, single, sink};

/// Asks one question for each id. Its answer is an output with the id that the program gave.
fn asks(id: &str, requests: &[&str]) -> Executor {
    let requests: Vec<String> = requests.iter().map(|&one| one.to_owned()).collect();
    let ask = move |text: String, ctx: Context<String, String>| {
        for request in &requests {
            ctx.ask_with_id::<String, String>(request, format!("own {request}"));
        }
        ctx.send(text);
        async { Ok(()) }
    };
    let answered = |_: String, answer: String, ctx: Context<String, String>| async move {
        let request = ctx.request_id().unwrap_or_default().to_owned();
        ctx.output(format!("{request}={answer}"));
        Ok(())
    };
    let executor = Executor::builder(id).on(ask).on_answer(answered);
    executor.build().unwrap()
}

/// Waits until this number of questions is open.
async fn open(shop: &Shop, run: &str, count: usize) -> Vec<RequestInfo> {
    in_time(async {
        loop {
            let open = shop.client.requests(run).await.unwrap();
            if open.len() == count {
                return open;
            }
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
    })
    .await
}

fn of(open: &[RequestInfo], text: &str) -> String {
    let mut found = open
        .iter()
        .filter(|one| one.data.get::<String>().as_deref() == Some(text));
    found.next().unwrap().request_id.clone()
}

/// The executor `first` asks for itself, and the workflow at `review` asks with the id `approve`.
fn parent_and_child(own: &'static str) -> impl Fn() -> Workflow + Send + Sync + 'static {
    move || {
        let (first, end) = (asks("first", &[own]), sink("end"));
        let inner = single("Decision", &asker("gate", "approve"));
        let review = SubWorkflow::new("review", &inner).build().unwrap();
        let build = WorkflowBuilder::new(&first)
            .name("Outer")
            .output_from([&first, &end]);
        let build = build.edge(&first, &review).edge(&review, &end);
        build.build().unwrap()
    }
}

#[tokio::test]
async fn an_own_question_that_looks_like_a_path_takes_no_answer_of_a_child() {
    let own = "review~0~approve";
    let shop = Shop::new("Outer", parent_and_child(own));
    let run = shop.client.start("letter").await.unwrap();
    let found = open(&shop, &run, 2).await;
    let (mine, below) = (of(&found, &format!("own {own}")), of(&found, "letter"));
    assert_ne!(mine, below);
    assert_eq!(below, "review~0~approve");

    let shop = shop.restart().await;
    let answer = shop.client.answer(&run, &below, "for the child");
    in_time(answer).await.unwrap();
    let left = open(&shop, &run, 1).await;
    assert_eq!(left[0].request_id, mine);
    let answer = shop.client.answer(&run, &mine, "for the parent");
    in_time(answer).await.unwrap();
    let texts = shop.texts(&run).await;
    let own = format!("{own}=for the parent");
    assert_eq!(texts, ["letter=for the child", &own]);
    shop.close().await;
}

/// An id that has other letters than an event gets a name of an event that is made. Nobody can take that name with an id.
#[tokio::test]
async fn an_id_that_is_the_event_name_of_another_question_takes_no_answer_of_it() {
    let first = "review/approve";
    let second = answer_event_name(first);
    let ids = [first.to_owned(), second.clone(), second.to_uppercase()];
    let shop = Shop::new("Names", move || {
        single("Names", &asks("ask", &ids.each_ref().map(String::as_str)))
    });
    let run = shop.client.start("go").await.unwrap();
    let found = open(&shop, &run, 3).await;
    let ids = [first.to_owned(), second.clone(), second.to_uppercase()];
    let mut expected = Vec::new();
    for (number, id) in ids.iter().enumerate().rev() {
        let request = of(&found, &format!("own {id}"));
        let answer = shop.client.answer(&run, &request, number.to_string());
        in_time(answer).await.unwrap();
        expected.push(format!("{id}={number}"));
        open(&shop, &run, number).await;
    }
    assert_eq!(shop.texts(&run).await, expected);
    shop.close().await;
}

/// Answers each question with the id that the stream of events gave, and with nothing else.
async fn answer_from_the_stream(shop: &Shop, run: &str, answers: &[Value]) -> usize {
    in_time(async {
        let mut events = Box::pin(shop.client.stream(run));
        let mut count = 0;
        while let Some(event) = events.try_next().await.unwrap() {
            if let WorkflowEvent::Request(request) = event.event {
                let answer = shop
                    .client
                    .answer(run, &request.request_id, &answers[count]);
                answer.await.unwrap();
                count += 1;
            }
        }
        count
    })
    .await
}

#[tokio::test]
async fn the_stream_gives_the_id_for_the_answer_when_an_executor_asks_twice() {
    let make = || {
        let ask = |text: String, ctx: Context<(), String>| async move {
            ctx.ask_with_id::<String, String>("approve", text);
            Ok(())
        };
        let answered = |question: String, answer: String, ctx: Context<(), String>| async move {
            if question == "one" {
                ctx.ask_with_id::<String, String>("approve", "two".to_owned());
            }
            ctx.output(format!("{question}={answer}"));
            Ok(())
        };
        let gate = Executor::builder("gate").on(ask).on_answer(answered);
        single("Twice", &gate.build().unwrap())
    };
    let shop = Shop::new("Twice", make);
    let run = shop.client.start("one").await.unwrap();
    let answers = [json!("first"), json!("second")];
    assert_eq!(answer_from_the_stream(&shop, &run, &answers).await, 2);
    assert_eq!(shop.texts(&run).await, ["one=first", "two=second"]);
    shop.close().await;
}

#[tokio::test]
async fn the_stream_gives_the_id_for_the_answer_when_an_agent_asks_twice() {
    let ask = |call: &str| answer(vec![permission("approve", call)]);
    let model = FakeClient::new([ask("call-1"), ask("call-2"), say("The files are gone.")]);
    let shop = Shop::new("Agent", move || {
        let end = |answer: AgentExecutorResponse, ctx: Context<(), String>| async move {
            ctx.output(answer.agent_response.text());
            Ok(())
        };
        let end = Executor::function("end", end).unwrap();
        let writer = node("writer", &model);
        let build = WorkflowBuilder::new(&writer)
            .name("Agent")
            .output_from([&end]);
        build.edge(&writer, &end).build().unwrap()
    });
    let run = shop.client.start("go").await.unwrap();
    let yes = |call: &str| {
        let call = Content::function_call(call, "delete_file", "{}");
        serde_json::to_value(Content::approval_response("approve", true, Some(call))).unwrap()
    };
    let answers = [yes("call-1"), yes("call-2")];
    assert_eq!(answer_from_the_stream(&shop, &run, &answers).await, 2);
    assert_eq!(shop.texts(&run).await, ["The files are gone."]);
    shop.close().await;
}

/// A step can send the address of its question in a mail.
#[tokio::test]
async fn a_step_knows_the_address_that_the_client_sees() {
    let ids = ["plain", "a~0~b", "dafxrq_v1_x", "with a/slash"];
    let notes = Notes::default();
    let kept = notes.clone();
    let shop = Shop::new("Outer", move || {
        let notes = kept.clone();
        let ask = move |_: String, ctx: Context<(), String>| {
            let notes = notes.clone();
            async move {
                let values = ctx.values()?;
                let place = values.get::<WorkflowPlace>().unwrap();
                for id in ids {
                    notes.add(place.request_id(id));
                    ctx.ask_with_id::<String, String>(id, id.to_owned());
                }
                Ok(())
            }
        };
        let answered = |question: String, answer: String, ctx: Context<(), String>| async move {
            ctx.output(format!("{question}={answer}"));
            Ok(())
        };
        let ask = Executor::builder("ask").on(ask).on_answer(answered);
        let inner = single("Inner", &ask.build().unwrap());
        let inner = SubWorkflow::new("sub", &inner).direct_output();
        single("Outer", &inner.build().unwrap())
    });
    let run = shop.client.start("go").await.unwrap();
    let found = open(&shop, &run, ids.len()).await;
    let shown: Vec<String> = found.into_iter().map(|one| one.request_id).collect();
    assert_eq!(shown, notes.all());
    for (id, address) in ids.iter().zip(&shown).rev() {
        let answer = shop.client.answer(&run, address, format!("for {id}"));
        in_time(answer).await.unwrap();
    }
    let mut texts = shop.texts(&run).await;
    texts.sort();
    let mut expected = ids.map(|id| format!("{id}=for {id}"));
    expected.sort();
    assert_eq!(texts, expected);
    shop.close().await;
}

/// A person can say that there is no value.
#[tokio::test]
async fn an_answer_can_be_null() {
    let shop = Shop::new("Date", || {
        let ask = |text: String, ctx: Context<(), String>| async move {
            ctx.ask_with_id::<String, Option<String>>("date", text);
            Ok(())
        };
        let answered = |_: String, date: Option<String>, ctx: Context<(), String>| async move {
            ctx.output(format!("date: {date:?}"));
            Ok(())
        };
        let ask = Executor::builder("ask").on(ask).on_answer(answered);
        single("Date", &ask.build().unwrap())
    });
    let run = shop.client.start("go").await.unwrap();
    let question = shop.question(&run).await;
    let answer = shop.client.answer(&run, &question.request_id, Value::Null);
    in_time(answer).await.unwrap();
    assert_eq!(shop.texts(&run).await, ["date: None"]);
    shop.close().await;
}
