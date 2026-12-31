//! `CosmosChatHistoryProviderMaxBatchSizeTests.cs`

use agent_framework_core::types::ErrorKind;

use super::{builder, simple};
use crate::support::Fake;

#[test]
fn max_batch_size_defaults_to_the_cosmos_db_limit() {
    assert_eq!(simple(&Fake::new()).max_batch_size(), 100);
}

#[test]
fn max_batch_size_within_range_is_accepted() {
    for size in [1, 50, 100] {
        let store = builder(&Fake::new(), "messages").max_batch_size(size);
        assert_eq!(store.build().unwrap().max_batch_size(), size);
    }
}

#[test]
fn max_batch_size_out_of_range_throws_argument_out_of_range_exception() {
    for size in [0, 101] {
        let store = builder(&Fake::new(), "messages").max_batch_size(size);
        let error = store.build().unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidValue);
        assert!(error.message().contains("between 1 and 100"), "{error}");
    }
}
