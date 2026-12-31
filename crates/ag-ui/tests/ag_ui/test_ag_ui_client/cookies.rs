//! A cookie of one run must never go to another one. These tests use the ready transport and a real connection.

use agent_framework_ag_ui::AgUiChatClient;

use super::*;

fn ok() -> String {
    wire(&in_events(&said_as("msg_1", "ok")))
}

mod test_agui_chat_client {
    use super::*;

    #[tokio::test]
    async fn test_default_client_does_not_replay_response_cookies_between_runs() {
        for (cookie, first_status, second_thread) in [
            (
                "set-cookie: session=thread-a-only; Path=/; HttpOnly\r\n",
                200,
                "thread_b",
            ),
            (
                "set-cookie: session=thread-a-only; Path=/; HttpOnly\r\n",
                200,
                "thread_a",
            ),
            (
                "set-cookie: session=thread-a-only; Path=/; HttpOnly\r\n",
                503,
                "thread_b",
            ),
            ("", 200, "thread_b"),
        ] {
            for whole in [false, true] {
                let site = Site::open(move |index| {
                    if index == 0 {
                        (first_status, cookie, ok())
                    } else {
                        (200, "", ok())
                    }
                })
                .await;
                let client = AgUiChatClient::builder(site.address("/agents/run"))
                    .build()
                    .unwrap();
                for (index, thread) in ["thread_a", second_thread].into_iter().enumerate() {
                    let mut question = asks(&client).options(in_thread(thread));
                    if whole {
                        question = question.whole();
                    }
                    let answer = question.ask(Caller::Client).await;
                    if index == 0 && first_status == 503 {
                        raises(answer, "503");
                    } else {
                        assert_eq!(texts_by_id(&answer.unwrap().1), json!([["msg_1", "ok"]]));
                    }
                }
                let seen = site.seen();
                assert_eq!(seen.len(), 2);
                for (request, thread) in seen.iter().zip(["thread_a", second_thread]) {
                    assert!(request.head.starts_with("post /agents/run http/1.1"));
                    assert!(request.head.contains("accept: text/event-stream"));
                    assert!(!request.head.contains("cookie"));
                    assert_eq!(request.body["threadId"], thread);
                }
            }
        }
    }

    #[tokio::test]
    async fn test_default_client_does_not_replay_cookies_while_another_response_is_open() {
        let cookie = "set-cookie: session=thread-a-only; Path=/; HttpOnly\r\n";
        let site = Site::open(move |_| (200, cookie, ok())).await;
        let client = AgUiChatClient::builder(site.address("/")).build().unwrap();
        let mut first = asks(&client).options(in_thread("thread_a")).stream();
        // The headers of the first answer are read, and its body is still open.
        in_time(first.ready()).await.unwrap();
        let second = asks(&client).options(in_thread("thread_b"));
        let (_, answer) = second.ask(Caller::Client).await.unwrap();
        assert_eq!(texts_by_id(&answer), json!([["msg_1", "ok"]]));
        assert_eq!(in_time(first.finish()).await.unwrap().text(), "ok");
        let seen = site.seen();
        assert_eq!(seen.len(), 2);
        assert!(seen.iter().all(|request| !request.head.contains("cookie")));
    }
}
