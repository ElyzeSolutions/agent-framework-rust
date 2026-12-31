use agent_framework_tools::code_act::{
    CodeActError, CodeActOptions, CodeActProvider, code_function,
};

#[test]
fn provider_constructor_requires_python_executable_path() {
    for python in ["", "   "] {
        let error = CodeActProvider::new(python, CodeActOptions::default()).unwrap_err();
        assert!(matches!(error, CodeActError::Options(_)), "{error}");
    }
}

#[test]
fn execute_code_function_constructor_requires_python_executable_path() {
    for python in ["", "   "] {
        let error = code_function(python, CodeActOptions::default()).unwrap_err();
        assert!(matches!(error, CodeActError::Options(_)), "{error}");
    }
}

#[test]
fn validation_disabled_defaults_to_false() {
    assert!(CodeActOptions::default().validation.is_some());
}
