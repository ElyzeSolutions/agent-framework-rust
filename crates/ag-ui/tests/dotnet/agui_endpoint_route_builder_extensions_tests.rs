//! `AGUIEndpointRouteBuilderExtensionsTests`

use agent_framework_ag_ui::AgUiAgent;
use agent_framework_core::Settings;
use agent_framework_core::telemetry::{feature_token, features};
use serde_json::json;

use crate::support::{Stub, play, user};

/// The bit of AG-UI is set with the first run. In .NET it is set when the program opens the endpoint.
#[tokio::test]
async fn map_agui_server_marks_feature_used() {
    play(&AgUiAgent::new(Stub::new(&json!([]))), &user("hi")).await;
    let token = feature_token(&Settings::default()).unwrap();
    let mask = token.rsplit('.').next().unwrap();
    let mask = u128::from_str_radix(mask.trim_end_matches(')'), 16).unwrap();
    assert_eq!(mask >> features::AG_UI & 1, 1, "{token}");
}
