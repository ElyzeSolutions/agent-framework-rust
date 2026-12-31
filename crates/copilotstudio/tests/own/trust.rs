//! Whose token a call gets when several people signed in before.

use agent_framework_copilotstudio::{
    Account, SignIn, SignInApp, SignInError, TokenRequest, acquire_token,
};
use agent_framework_core::Secret;
use agent_framework_transport::BoxFuture;

/// A store with the sign-ins of some people. A new sign-in gives the token `asked`.
struct People(Vec<Account>);

fn person(name: &str) -> Account {
    let mut account = Account::new(name);
    account.username = Some(name.to_owned());
    account
}

impl SignIn for People {
    fn accounts<'a>(
        &'a self,
        _: SignInApp<'a>,
        _: Option<&'a str>,
    ) -> BoxFuture<'a, Result<Vec<Account>, SignInError>> {
        Box::pin(async { Ok(self.0.clone()) })
    }

    fn silent<'a>(
        &'a self,
        _: SignInApp<'a>,
        account: &'a Account,
    ) -> BoxFuture<'a, Result<Option<Secret>, SignInError>> {
        Box::pin(async { Ok(Some(Secret::from(format!("token of {}", account.id)))) })
    }

    fn interactive<'a>(
        &'a self,
        _: SignInApp<'a>,
    ) -> BoxFuture<'a, Result<Option<Secret>, SignInError>> {
        Box::pin(async { Ok(Some(Secret::from("asked"))) })
    }
}

/// The token, or nothing when the call was refused.
async fn token(username: Option<&str>, people: &[&str]) -> Option<String> {
    let request = TokenRequest {
        client_id: "app".to_owned(),
        tenant_id: "tenant".to_owned(),
        username: username.map(str::to_owned),
        scopes: Vec::new(),
    };
    let people = People(people.iter().map(|name| person(name)).collect());
    let token = acquire_token(&people, &request).await.ok()?;
    Some(token.expose().to_owned())
}

#[tokio::test]
async fn one_known_person_is_not_asked_again() {
    assert_eq!(token(None, &["ann"]).await.unwrap(), "token of ann");
    assert_eq!(token(Some("ann"), &["ann"]).await.unwrap(), "token of ann");
}

/// To ask the person, or to refuse, is both right.
#[tokio::test]
#[ignore = "T9: with several people the first one is taken, so a call can go out with the token of another person"]
async fn a_call_never_takes_one_of_several_people_by_chance() {
    let token = token(None, &["ann", "ben"]).await;
    assert_ne!(token.as_deref(), Some("token of ann"));
}

#[tokio::test]
#[ignore = "T10: the account that the sign-in gives is not compared with the person that the program asked for"]
async fn a_call_for_one_person_never_gets_the_token_of_another_one() {
    let token = token(Some("ben"), &["ann"]).await;
    assert_ne!(token.as_deref(), Some("token of ann"));
}
