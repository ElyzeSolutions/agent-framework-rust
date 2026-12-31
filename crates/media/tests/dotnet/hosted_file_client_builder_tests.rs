use std::sync::{Arc, Mutex};

use agent_framework_media::Layers;
use agent_framework_media::files::{FileClient, FileOptions};

use crate::support::FakeFiles;

#[tokio::test]
async fn builds_pipeline_in_order_added() {
    let order = Arc::new(Mutex::new(Vec::new()));
    let mut layers = Layers::<dyn FileClient>::new(FakeFiles::default());
    for name in ["First", "Second", "Third"] {
        let order = Arc::clone(&order);
        layers = layers.configure(move |_| order.lock().unwrap().push(name));
    }
    let client = layers.build();
    client.delete("id", FileOptions::default()).await.unwrap();
    assert_eq!(*order.lock().unwrap(), ["First", "Second", "Third"]);
}
