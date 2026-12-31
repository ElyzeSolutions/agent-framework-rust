//! Searches.

use agent_framework_redis::Storage;
use agent_framework_types::ErrorKind;
use agent_framework_vectors::{Filter, List, Order, Search, SearchResult};
use serde_json::json;

use crate::records::{STORAGES, keep, last, params, place, query, ready, record};
use crate::support::server::{Trouble, words};
use crate::support::wire::show;

fn bytes(numbers: [f32; 2]) -> Vec<u8> {
    numbers.into_iter().flat_map(f32::to_le_bytes).collect()
}

#[tokio::test]
async fn test_query_shape_threshold_and_paging() {
    for storage in STORAGES {
        let (fake, table) = ready(storage).await;
        let search = Search::vector([1.0, 0.0]).top(4).skip(3);
        table.search(search).await.unwrap().collect().await.unwrap();
        assert_eq!(
            query(&fake),
            "(*)=>[KNN 7 @embedding $vector AS _af_distance]"
        );
        let command = last(&fake, "FT.SEARCH");
        assert!(show(&command[..11]).ends_with("LIMIT 3 4 PARAMS"));
        assert_eq!(params(&command), [("vector".to_owned(), bytes([1.0, 0.0]))]);

        let search = Search::vector([0.0, 1.0])
            .vector_field("other_vector")
            .top(4)
            .skip(3)
            .score_threshold(2.0)
            .filter(Filter::gte("number", 1));
        table.search(search).await.unwrap().collect().await.unwrap();
        assert_eq!(
            query(&fake),
            "(@other_vector:[VECTOR_RANGE $radius $vector]=>{$yield_distance_as: _af_distance} @number:[$p0 +inf])"
        );
        let command = last(&fake, "FT.SEARCH");
        assert!(show(&command[..11]).ends_with("LIMIT 3 4 PARAMS"));
        let params = params(&command);
        assert!(params.contains(&("radius".to_owned(), b"2.0".to_vec())));
        assert!(params.contains(&("p0".to_owned(), b"1.0".to_vec())));
    }
}

#[tokio::test]
async fn test_unsupported_operations_fail_explicitly() {
    for storage in STORAGES {
        let (fake, table) = ready(storage).await;
        let near = || Search::vector([1.0, 0.0]);
        let hybrid = Search::text("keyword").with_vector([1.0, 0.0]).hybrid();
        for (search, kind) in [
            (hybrid, ErrorKind::Unsupported),
            (near().score_threshold(-1.0), ErrorKind::Unsupported),
            (near().score_threshold(f64::NAN), ErrorKind::InvalidValue),
            (Search::text("no generator"), ErrorKind::InvalidValue),
        ] {
            let error = table.search(search).await.unwrap_err();
            assert_eq!(error.kind(), kind, "{error}");
        }
        let two = List::new()
            .order_by("text", Order::Ascending)
            .order_by("number", Order::Descending);
        for list in [two, List::new().provider_option("ignored", true)] {
            let error = table.list(list).await.unwrap_err();
            assert_eq!(error.kind(), ErrorKind::Unsupported, "{error}");
        }
        assert_eq!(fake.texts(""), Vec::<String>::new());
    }
}

#[tokio::test]
async fn test_search_distance_stays_attached_to_record_after_concurrent_delete() {
    for storage in STORAGES {
        let (fake, table) = ready(storage).await;
        let near = json!({ "vector": [1.0, 1.0] });
        let two = record("two", near);
        let records = [record("gone", json!({})), two.clone()];
        table.upsert_with(&records, &keep()).await.unwrap();
        // Somebody deletes the first one after the search and before the read.
        let read = if storage == Storage::Json {
            "JSON.GET"
        } else {
            "MULTI"
        };
        let gone = words(&["DEL", &place("gone")]);
        fake.once(read, Trouble::After(vec![gone]));
        fake.forget_commands();
        let search = Search::vector([1.0, 0.0]).include_vectors();
        let found = table.search(search).await.unwrap().collect().await.unwrap();
        let [SearchResult { record, score, .. }] = found.as_slice() else {
            panic!("{found:?}");
        };
        assert_eq!(*record, two);
        assert!((score.unwrap() - 0.292_893_218).abs() < 1e-6, "{score:?}");
        let expected = [("vector".to_owned(), bytes([1.0, 0.0]))];
        assert_eq!(params(&last(&fake, "FT.SEARCH")), expected);
    }
}
