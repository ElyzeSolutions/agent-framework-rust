use std::time::Duration;

use agent_framework_tools::code_act::CodeActLimits;

#[test]
fn defaults_are_reasonable() {
    let mib = 1024 * 1024;
    let expected = CodeActLimits {
        timeout: Duration::from_secs(30),
        validation_timeout: Duration::from_secs(10),
        stdout: 10 * mib,
        stderr: 10 * mib,
        result: 10 * mib,
        file: 1024 * 1024,
        all_files: 10 * 1024 * 1024,
    };
    assert_eq!(CodeActLimits::default(), expected);
}
