//! Gives this process an input.

use std::io::Read;

/// Runs something while the input of this process has data in it and stays open. Nobody may read it.
pub async fn with_stdin<T>(work: impl Future<Output = T>) -> T {
    // All threads share the input.
    static ONE_AT_A_TIME: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let _turn = ONE_AT_A_TIME.lock().await;
    let (reader, writer) = rustix::pipe::pipe().unwrap();
    let data = b"host stdin data that must not be read by the tool\n";
    rustix::io::write(&writer, data).unwrap();
    let original = rustix::io::dup(rustix::stdio::stdin()).unwrap();
    rustix::stdio::dup2_stdin(&reader).unwrap();
    let result = work.await;
    rustix::stdio::dup2_stdin(&original).unwrap();
    drop(writer);
    let mut rest = Vec::new();
    std::fs::File::from(reader).read_to_end(&mut rest).unwrap();
    assert_eq!(rest, data);
    result
}
