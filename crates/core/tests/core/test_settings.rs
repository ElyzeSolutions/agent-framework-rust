//! `test_settings.py`: settings of a program, a file and the environment, and secrets.
//!
//! A test gives its own variables. Changing the variables of the process would disturb the tests beside it.

mod support;
mod test_dotenv_file;
mod test_load_settings_basic;
mod test_mutually_exclusive;
mod test_override_type_validation;
mod test_required_fields;
mod test_secret_string;
mod test_type_coercion;
