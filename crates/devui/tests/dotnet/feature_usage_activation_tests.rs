use agent_framework_core::telemetry::{FreshProcess, features};
use agent_framework_devui::DevUi;

use crate::site::Site;

/// The number is the one of Python, not the one of .NET.
#[test]
fn map_dev_ui_marks_feature_usage() {
    let process = FreshProcess::start();
    assert_eq!(process.token(), None);
    let _site = Site::new(DevUi::new());
    let mask = 1_u128 << features::DEVUI;
    assert_eq!(process.token(), Some(format!("v1.{mask:x}")));
}
