#![expect(
    clippy::module_inception,
    reason = "the class of the Python tests has the name of its file"
)]

mod test_acquire_token {
    use std::sync::{Arc, Mutex};

    use agent_framework_copilotstudio::{
        Account, DEFAULT_SCOPE, SignIn, SignInApp, SignInError, TokenRequest, acquire_token,
    };
    use agent_framework_core::Secret;
    use agent_framework_core::types::ErrorKind;
    use agent_framework_transport::BoxFuture;

    /// The people, and what the two ways give. An `Err` is an exception of the library.
    #[derive(Default)]
    struct Fake {
        accounts: Vec<Account>,
        silent: Option<Result<Option<&'static str>, &'static str>>,
        interactive: Option<Result<Option<&'static str>, &'static str>>,
        /// The tokens that this sign-in kept.
        cache: Arc<Mutex<Vec<String>>>,
        calls: Mutex<Vec<String>>,
    }

    type Prepared = Option<Result<Option<&'static str>, &'static str>>;

    fn give(prepared: Prepared) -> Result<Option<Secret>, SignInError> {
        let token = prepared.expect("this way must not be used");
        Ok(token.map_err(SignInError::from)?.map(Secret::from))
    }

    impl Fake {
        fn note(&self, app: SignInApp<'_>, way: &str) {
            let (id, authority, scopes) = (app.client_id, app.authority, app.scopes.join(" "));
            let mut calls = self.calls.lock().unwrap();
            calls.push(format!("{way} | {id} | {authority} | {scopes}"));
        }

        fn calls(&self) -> Vec<String> {
            self.calls.lock().unwrap().clone()
        }
    }

    impl SignIn for Fake {
        fn accounts<'a>(
            &'a self,
            app: SignInApp<'a>,
            username: Option<&'a str>,
        ) -> BoxFuture<'a, Result<Vec<Account>, SignInError>> {
            self.note(app, &format!("accounts {username:?}"));
            Box::pin(async { Ok(self.accounts.clone()) })
        }

        fn silent<'a>(
            &'a self,
            app: SignInApp<'a>,
            account: &'a Account,
        ) -> BoxFuture<'a, Result<Option<Secret>, SignInError>> {
            self.note(app, &format!("silent {}", account.id));
            let kept = self.cache.lock().unwrap().first().cloned();
            let token = kept.map_or_else(|| give(self.silent), |token| Ok(Some(token.into())));
            Box::pin(async { token })
        }

        fn interactive<'a>(
            &'a self,
            app: SignInApp<'a>,
        ) -> BoxFuture<'a, Result<Option<Secret>, SignInError>> {
            self.note(app, "interactive");
            Box::pin(async { give(self.interactive) })
        }
    }

    const PLACE: &str = "test-client-id | https://login.microsoftonline.com/test-tenant-id";

    fn request() -> TokenRequest {
        TokenRequest {
            client_id: "test-client-id".into(),
            tenant_id: "test-tenant-id".into(),
            ..TokenRequest::default()
        }
    }

    fn known_person() -> Fake {
        Fake {
            accounts: vec![Account::new("person-1")],
            ..Fake::default()
        }
    }

    async fn error_without(change: impl FnOnce(&mut TokenRequest)) -> String {
        let mut request = request();
        change(&mut request);
        let fake = Fake::default();
        let error = acquire_token(&fake, &request).await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidValue);
        assert_eq!(fake.calls().len(), 0);
        error.to_string()
    }

    #[tokio::test]
    async fn test_acquire_token_missing_client_id() {
        let error = error_without(|request| request.client_id = String::new()).await;
        assert!(error.contains("Client ID is required for token acquisition"));
    }

    #[tokio::test]
    async fn test_acquire_token_missing_tenant_id() {
        let error = error_without(|request| request.tenant_id = String::new()).await;
        assert!(error.contains("Tenant ID is required for token acquisition"));
    }

    #[tokio::test]
    async fn test_acquire_token_silent_success() {
        let mut fake = known_person();
        fake.silent = Some(Ok(Some("test-access-token-12345")));
        let token = acquire_token(&fake, &request()).await.unwrap();
        assert_eq!(token, "test-access-token-12345");
        let expected = [
            format!("accounts None | {PLACE} | {DEFAULT_SCOPE}"),
            format!("silent person-1 | {PLACE} | {DEFAULT_SCOPE}"),
        ];
        assert_eq!(fake.calls(), expected);
    }

    #[tokio::test]
    async fn test_acquire_token_silent_success_with_username() {
        let mut fake = known_person();
        // The store tells who it is. In Python nobody looks.
        fake.accounts = vec![Account::new("person-1").with_username("test-user@example.com")];
        fake.silent = Some(Ok(Some("test-access-token-12345")));
        let mut request = request();
        request.username = Some("test-user@example.com".into());
        let token = acquire_token(&fake, &request).await.unwrap();
        assert_eq!(token, "test-access-token-12345");
        let calls = fake.calls();
        assert!(calls[0].starts_with(r#"accounts Some("test-user@example.com") |"#));
        assert!(calls[1].starts_with("silent person-1 |"));
    }

    #[tokio::test]
    async fn test_acquire_token_silent_success_with_custom_scopes() {
        let mut fake = known_person();
        fake.silent = Some(Ok(Some("test-access-token-12345")));
        let mut request = request();
        request.scopes = vec!["https://custom.api.com/.default".into()];
        let token = acquire_token(&fake, &request).await.unwrap();
        assert_eq!(token, "test-access-token-12345");
        let silent = format!("silent person-1 | {PLACE} | https://custom.api.com/.default");
        assert_eq!(fake.calls()[1], silent);
    }

    #[tokio::test]
    async fn test_acquire_token_interactive_success_no_accounts() {
        let fake = Fake {
            interactive: Some(Ok(Some("test-interactive-token-67890"))),
            ..Fake::default()
        };
        let token = acquire_token(&fake, &request()).await.unwrap();
        assert_eq!(token, "test-interactive-token-67890");
        assert_eq!(
            fake.calls()[1..],
            [format!("interactive | {PLACE} | {DEFAULT_SCOPE}")]
        );
    }

    async fn falls_back(silent: Prepared) {
        let mut fake = known_person();
        fake.silent = silent;
        fake.interactive = Some(Ok(Some("test-interactive-token-67890")));
        let token = acquire_token(&fake, &request()).await.unwrap();
        assert_eq!(token, "test-interactive-token-67890");
        let expected = [
            format!("silent person-1 | {PLACE} | {DEFAULT_SCOPE}"),
            format!("interactive | {PLACE} | {DEFAULT_SCOPE}"),
        ];
        assert_eq!(fake.calls()[1..], expected);
    }

    #[tokio::test]
    async fn test_acquire_token_fallback_to_interactive_after_silent_fails() {
        falls_back(Some(Ok(None))).await;
    }

    #[tokio::test]
    async fn test_acquire_token_fallback_to_interactive_after_silent_exception() {
        falls_back(Some(Err("Network error"))).await;
    }

    async fn error_of(interactive: Prepared) -> String {
        let fake = Fake {
            interactive,
            ..Fake::default()
        };
        let error = acquire_token(&fake, &request()).await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::AgentInvalidAuth);
        error.to_string()
    }

    #[tokio::test]
    async fn test_acquire_token_interactive_error_response() {
        let error = error_of(Some(Ok(None))).await;
        assert!(error.contains("Authentication token cannot be acquired"));
    }

    #[tokio::test]
    async fn test_acquire_token_interactive_exception() {
        let error = error_of(Some(Err("Authentication service unavailable"))).await;
        assert!(error.contains("Failed to acquire authentication token"));
        assert!(error.contains("Authentication service unavailable"));
    }

    #[tokio::test]
    async fn test_acquire_token_with_token_cache() {
        // The sign-in has the cache here, not the function. The program keeps a second hand on it.
        let cache = Arc::new(Mutex::new(vec!["test-cached-token".to_owned()]));
        let mut fake = known_person();
        fake.cache = Arc::clone(&cache);
        let token = acquire_token(&fake, &request()).await.unwrap();
        assert_eq!(token, "test-cached-token");
        assert!(fake.calls()[0].contains(PLACE));
    }

    #[test]
    fn test_default_scopes_constant() {
        assert_eq!(DEFAULT_SCOPE, "https://api.powerplatform.com/.default");
    }
}
