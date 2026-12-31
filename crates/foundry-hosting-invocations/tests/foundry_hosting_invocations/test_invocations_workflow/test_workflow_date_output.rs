//! Dates in an output.

use agent_framework_workflows::{DataType, DataValue, WorkflowData};
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::{call, giving, text};
use crate::support::Caller;

/// The type of a program writes its dates as text.
#[derive(Clone, Serialize, Deserialize)]
struct Stamped {
    at: String,
    day: String,
}

impl WorkflowData for Stamped {
    fn data_type() -> DataType {
        DataType::named("stamped")
    }
}

#[tokio::test]
async fn test_date_output_completes_the_turn_and_keeps_the_sandbox_usable() {
    for is_stream in [false, true] {
        let stamped = Stamped {
            at: "2026-12-10T09:30:00+00:00".to_owned(),
            day: "2026-12-10".to_owned(),
        };
        let caller = Caller::local(giving(vec![DataValue::new(stamped)]));
        for id in ["one", "two"] {
            let reply = call(&caller, id).send(&text(is_stream)).await;
            let expected = json!({"at": "2026-12-10T09:30:00+00:00", "day": "2026-12-10"});
            assert_eq!(reply.outputs(), [expected]);
        }
    }
}
