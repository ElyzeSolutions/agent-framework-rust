//! A copy of the conversation in the state, beside a history of the program.

use agent_framework_agent::SessionHistory;
use agent_framework_core::{History, SaveContext};
use agent_framework_durable::HistoryMode;
use agent_framework_testkit::{FakeClient, say};

use crate::host::Host;
use crate::service::{Store, builder, durable, request, taken};

/// A store of the program takes all messages of a good run, so the caller cannot send one of them again. This is the same for each
/// kind of copy.
#[tokio::test]
async fn test_canonical_audit_keeps_exact_transcript_but_only_primary_subset_is_consumed_after_cold_start()
 {
    for flags in 0..16 {
        let has = |flag: u32| flags & flag > 0;
        let (is_first, is_per_call, input, answers) = (has(1), has(2), has(4), has(8));
        let primary = Store::new("external");
        let client = FakeClient::new(["answer-1", "answer-2"].map(say));
        let agent = || {
            let mut audit = History::new(SessionHistory::with_id("audit")).write_only();
            audit.save_input = input;
            audit.save_answers = answers;
            audit.save_context = SaveContext::No;
            let primary = History::new(primary.clone());
            let agent = builder(&client).save_each_call(is_per_call);
            let agent = durable(if is_first {
                agent.provider(audit).provider(primary)
            } else {
                agent.provider(primary).provider(audit)
            });
            agent.with_history(HistoryMode::Session("audit".to_owned()))
        };
        let mut host = Host::of(agent(), "thread");
        host.run(request("first", &["A", "B"])).await;
        let texts = |host: &Host| -> Vec<String> {
            host.talk().into_iter().map(|(_, text)| text).collect()
        };
        let mut expected = Vec::new();
        expected.extend(if input { vec!["A", "B"] } else { vec![] });
        expected.extend(answers.then_some("answer-1"));
        assert_eq!(texts(&host), expected, "{flags}");
        assert_eq!(primary.texts(), ["A", "B", "answer-1"]);
        assert_eq!(taken(&host), ["occ-A", "occ-B"]);

        // After a restart only the new message goes to the model.
        host.agent = agent();
        host.run(request("second", &["B", "C"])).await;
        let requests = client.requests();
        let sent = requests[1].messages.visible();
        let sent: Vec<_> = sent
            .map(agent_framework_core::types::Message::text)
            .collect();
        assert_eq!(sent, ["A", "B", "answer-1", "C"]);
        assert_eq!(taken(&host), ["occ-A", "occ-B", "occ-C"]);
        host.run(request("second", &["B", "C"])).await;
        assert_eq!((host.writes, client.calls()), (2, 2));
    }
}
