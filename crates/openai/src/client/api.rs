//! What differs between the APIs before a request is written.

/// The settings of one API.
pub(crate) struct Api {
    /// The variables with the model at OpenAI. The first one that is set counts. An API without models has none.
    pub(crate) openai_models: &'static [&'static str],
    /// The same for Azure.
    pub(crate) azure_models: &'static [&'static str],
    /// The version at Azure, when nobody chose one.
    pub(crate) azure_version: &'static str,
    /// Azure has an address for each deployment. Else it has one address for all, `/openai/v1/`.
    pub(crate) by_deployment: bool,
}
