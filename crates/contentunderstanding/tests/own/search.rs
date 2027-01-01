//! The store for search.

use agent_framework_contentunderstanding::{
    ContentUnderstandingProvider, DocumentStatus, FileSearch, FileSearchBackend, OpenAiFiles,
};
use agent_framework_core::Session;
use agent_framework_testkit::{FakeTransport, HttpReply, in_time};
use http::StatusCode;
use serde_json::json;

use crate::support::{
    FakeStore, Store, before, document, file_search, has_note, message, milliseconds, notes, pdf,
    pdf_service, provider, restored, search_tool, service, state, status, waiting_session,
};

fn openai_files(service: &FakeTransport) -> OpenAiFiles {
    OpenAiFiles::openai(service.clone())
}

fn ok(json: &serde_json::Value) -> HttpReply {
    HttpReply::json(json)
}

#[tokio::test(start_paused = true)]
async fn openai_gets_the_file_and_the_store_reads_it() {
    let service = FakeTransport::new()
        .reply(ok(&json!({"id": "file-1"})))
        .reply(ok(&json!({"status": "in_progress"})))
        .reply(ok(&json!({"status": "in_progress"})).with_header("openai-poll-after-ms", "500"))
        .reply(ok(&json!({"status": "completed"})));
    let files = openai_files(&service);
    let id = files
        .upload_file("vs/1", "my \"x\".pdf.md", b"# Text")
        .await
        .unwrap();
    files.attach_file("vs/1", &id).await.unwrap();
    files.wait_until_indexed("vs/1", &id).await.unwrap();
    assert_eq!(
        service.paths(),
        [
            "POST files",
            "POST vector_stores/vs%2F1/files",
            "GET vector_stores/vs%2F1/files/file-1",
            "GET vector_stores/vs%2F1/files/file-1",
        ]
    );
    let sent = service.sent();
    let boundary = sent[0].headers["content-type"].to_str().unwrap();
    let boundary = boundary
        .strip_prefix("multipart/form-data; boundary=")
        .unwrap();
    let expected = format!(
        "--{boundary}\r\nContent-Disposition: form-data; name=\"purpose\"\r\n\r\nuser_data\r\n--{boundary}\r\n\
         Content-Disposition: form-data; name=\"file\"; filename=\"my %22x%22.pdf.md\"\r\n\
         Content-Type: application/octet-stream\r\n\r\n# Text\r\n--{boundary}--\r\n"
    );
    assert_eq!(String::from_utf8(sent[0].body.to_vec()).unwrap(), expected);
    assert_eq!(service.bodies()[1], json!({"file_id": "file-1"}));
    assert!(
        sent[1..]
            .iter()
            .all(|request| request.headers["openai-beta"] == "assistants=v2")
    );
}

/// Python says that such a file is in the store.
#[tokio::test]
async fn a_file_that_the_store_cannot_read_is_an_error() {
    let answer = json!({"status": "failed", "last_error": {"code": "unsupported_file"}});
    let service = FakeTransport::new().reply(ok(&answer));
    let error = openai_files(&service)
        .wait_until_indexed("vs", "file")
        .await
        .unwrap_err();
    assert!(error.to_string().contains("unsupported_file"), "{error}");
}

/// A provider with a store of OpenAI at this service.
fn with_openai(service: &FakeTransport) -> ContentUnderstandingProvider {
    let search = FileSearch::openai(service.clone(), "vs", search_tool());
    provider(&pdf_service()).with_file_search(search)
}

#[tokio::test]
async fn a_file_that_does_not_get_into_the_store_is_deleted() {
    let service = FakeTransport::new()
        .reply(ok(&json!({"id": "file-1"})))
        .reply(HttpReply::status(StatusCode::NOT_FOUND, "no store"));
    let provider = with_openai(&service);
    let session = Session::new();
    before(&provider, &session, message("Read", [pdf("a.pdf")])).await;
    assert_eq!(status(&provider, &session, "a.pdf"), DocumentStatus::Failed);
    assert_eq!(service.paths()[2], "DELETE files/file-1");
}

/// The file is there, and the store does not know it yet. Without its id nobody could ever delete it.
#[tokio::test]
async fn a_stop_before_the_store_has_the_file_does_not_lose_it() {
    let service = FakeTransport::new()
        .reply(ok(&json!({"id": "file-1"})))
        .reply(HttpReply::Silent)
        .reply(HttpReply::status(StatusCode::NOT_FOUND, ""))
        .reply(ok(&json!({"status": "in_progress"})))
        .reply(ok(&json!({"status": "completed"})));
    let first = with_openai(&service).with_max_wait(milliseconds(100));
    let session = Session::new();
    before(&first, &session, message("Read", [pdf("a.pdf")])).await;
    assert_eq!(status(&first, &session, "a.pdf"), DocumentStatus::Uploading);

    let second = with_openai(&service);
    let session = restored(&session);
    before(&second, &session, message("Ready?", [])).await;
    assert_eq!(status(&second, &session, "a.pdf"), DocumentStatus::Ready);
    second.close().await;
    let store = "vector_stores/vs/files";
    let expected = [
        "POST files".to_owned(),
        format!("POST {store}"),
        format!("GET {store}/file-1"),
        format!("POST {store}"),
        format!("GET {store}/file-1"),
        "DELETE files/file-1".to_owned(),
    ];
    assert_eq!(service.paths(), expected);
}

#[tokio::test]
async fn a_file_that_is_gone_is_deleted() {
    let service = FakeTransport::new()
        .reply(HttpReply::status(StatusCode::NOT_FOUND, ""))
        .reply(HttpReply::status(StatusCode::FORBIDDEN, ""));
    let files = openai_files(&service);
    files.delete_file("file").await.unwrap();
    files.delete_file("file").await.unwrap_err();
    files.delete_file("..").await.unwrap_err();
    assert_eq!(service.sent().len(), 2);
}

/// The file is in the store already, so only the wait goes on.
#[tokio::test]
async fn a_slow_index_does_not_upload_the_file_again() {
    let store = FakeStore::default().with_answers(&[], &[Store::IsSilent]);
    let provider = provider(&pdf_service())
        .with_file_search(file_search(&store))
        .with_max_wait(milliseconds(100));
    let session = Session::new();
    let turn = before(&provider, &session, message("Read", [pdf("a.pdf")])).await;
    assert!(has_note(&turn, "is being indexed"));
    assert_eq!(
        status(&provider, &session, "a.pdf"),
        DocumentStatus::Uploading
    );

    let session = restored(&session);
    let turn = before(&provider, &session, message("Ready?", [])).await;
    assert!(has_note(&turn, "is indexed in the vector store"));
    assert_eq!(status(&provider, &session, "a.pdf"), DocumentStatus::Ready);
    assert_eq!(store.uploads().len(), 1);
    assert_eq!(state(&session)["_uploaded_file_ids"], json!(["file_1"]));
    provider.close().await;
    provider.close().await;
    let steps = ["index file_1", "index file_1", "delete file_1"];
    assert_eq!(store.steps(), steps);
}

#[tokio::test]
async fn a_failed_upload_is_named_and_leaves_no_file() {
    let store = FakeStore::default().with_answers(&[], &[Store::Fails]);
    let provider = provider(&pdf_service()).with_file_search(file_search(&store));
    let session = Session::new();
    let turn = before(&provider, &session, message("Read", [pdf("a.pdf")])).await;
    assert!(has_note(&turn, "failed to upload to the vector store"));
    let document = document(&provider, &session, "a.pdf");
    assert_eq!(document.status, DocumentStatus::Failed);
    assert_eq!(document.file_id, None);
    assert_eq!(store.steps(), ["index file_1", "delete file_1"]);
    assert_eq!(state(&session)["_uploaded_file_ids"], json!([]));
}

/// Python tells the model to ask again in a moment, for ever.
#[tokio::test]
async fn a_file_without_text_gives_its_fields() {
    let field = json!({"type": "string", "valueString": "Contoso"});
    let content = json!({"kind": "document", "markdown": " \n", "fields": {"Vendor": field}});
    let store = FakeStore::default();
    let provider = provider(&service(vec![
        json!({"contents": [content.clone(), content]}),
    ]))
    .with_file_search(file_search(&store));
    let session = Session::new();
    let turn = before(&provider, &session, message("Read", [pdf("a.pdf")])).await;
    assert_eq!(store.uploads(), []);
    assert!(notes(&turn)[0].contains("Vendor: Contoso"));
    assert!(has_note(&turn, "no text was found"));
    assert_eq!(status(&provider, &session, "a.pdf"), DocumentStatus::Ready);
}

/// The provider that finishes an upload deletes the file, also when another one started it.
#[tokio::test]
async fn after_a_restart_the_new_provider_deletes_the_file() {
    let store = FakeStore::default().with_answers(&[], &[Store::IsSilent]);
    let start = || {
        let provider = provider(&pdf_service()).with_file_search(file_search(&store));
        provider.with_max_wait(milliseconds(50))
    };
    let session = Session::new();
    before(&start(), &session, message("Read", [pdf("a.pdf")])).await;
    let second = start();
    before(&second, &restored(&session), Vec::new()).await;
    second.close().await;
    assert_eq!(store.steps().last().unwrap(), "delete file_1");
}

/// The program was started again without a store.
#[tokio::test]
async fn without_a_store_a_waiting_upload_becomes_a_text() {
    let store = FakeStore::default().with_answers(&[Store::IsSilent], &[]);
    let with_store = provider(&pdf_service())
        .with_file_search(file_search(&store))
        .with_max_wait(milliseconds(50));
    let session = waiting_session("a.pdf");
    before(&with_store, &session, message("Ready?", [])).await;
    assert_eq!(
        status(&with_store, &session, "a.pdf"),
        DocumentStatus::Uploading
    );

    let without = provider(&pdf_service());
    let turn = in_time(before(&without, &session, message("Ready?", []))).await;
    assert!(has_note(&turn, "Contoso"));
    assert_eq!(status(&without, &session, "a.pdf"), DocumentStatus::Ready);
    assert_eq!(state(&session)["_pending_uploads"], json!([]));
}
