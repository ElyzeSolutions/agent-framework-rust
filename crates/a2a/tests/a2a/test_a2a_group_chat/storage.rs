//! Another process goes on after the question.

use agent_framework_a2a::input_request_id;
use agent_framework_workflows::{CheckpointStorage, FileCheckpointStorage};

use super::*;

#[tokio::test]
async fn test_input_required_survives_group_chat_checkpoint_restoration() {
    for stream in [false, true] {
        let folder = tempfile::tempdir().unwrap();
        let storage: Arc<dyn CheckpointStorage> =
            Arc::new(FileCheckpointStorage::new(folder.path()).unwrap());
        let remote = Remote::default();
        let peers = [session_backed(), session_backed()];
        let build = async |peer| {
            let builder = with_peer(&remote, peer).await;
            builder.checkpoints(Arc::clone(&storage)).build().unwrap()
        };

        let workflow = build(&peers[0]).await;
        remote.add(asks("What is your name?"));
        let request = asked(&run(workflow.run("Start".to_owned()), stream).await);
        let id = &request.request_id;
        let of_question = |request: &RequestInfo| {
            let question = request.data.get::<Content>().unwrap();
            input_request_id(&question).unwrap()
        };
        assert_eq!(of_question(&request), *id);
        assert_ne!(id, TASK);
        let saved = storage.list(workflow.name()).await.unwrap();
        let mut saved = saved
            .into_iter()
            .filter(|one| one.pending_request_info_events.contains_key(id));
        let saved = saved.next().unwrap();
        assert_eq!(of_question(&saved.pending_request_info_events[id]), *id);

        let restored = build(&peers[1]).await;
        let resume = || restored.resume().checkpoint(&saved.checkpoint_id);
        let wrong = resume().answer("unrelated-request", "peer message".to_owned());
        let error = try_run(wrong, false).await.unwrap_err();
        assert!(error.message().contains("unknown request ID"), "{error}");
        assert_eq!(remote.calls().len(), 1);
        assert_eq!(peers.iter().map(|peer| peer.runs()).sum::<usize>(), 0);

        remote.add(ends("Thanks, Alice"));
        let answer = resume().answer(id, "Alice".to_owned());
        let result = run(answer, stream).await;
        assert_eq!(result.requests().len(), 0);
        check_answer(&remote, 2, "Alice");
        assert_eq!(peers.iter().map(|peer| peer.runs()).sum::<usize>(), 1);
    }
}
