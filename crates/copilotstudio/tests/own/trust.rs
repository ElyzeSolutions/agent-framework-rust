//! Whose token a call gets when several people signed in before.

use agent_framework_copilotstudio::{
    Account, SignIn, SignInApp, SignInError, TokenRequest, acquire_token,
};
use agent_framework_core::Secret;
use agent_framework_transport::BoxFuture;

/// A store with the sign-ins of some people. A new sign-in gives the token `asked`, with the name of the person when there is one.
struct People(Vec<Account>);

fn person(name: &str) -> Account {
    Account::new(name).with_username(name)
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
        app: SignInApp<'a>,
    ) -> BoxFuture<'a, Result<Option<Secret>, SignInError>> {
        let who = app.username.map(|name| format!(" for {name}"));
        let token = format!("asked{}", who.unwrap_or_default());
        Box::pin(async { Ok(Some(Secret::from(token))) })
    }
}

/// The token, or nothing when the call was refused.
async fn token(username: Option<&str>, people: &[&str]) -> Option<String> {
    let people = people.iter().map(|name| person(name)).collect();
    token_of(username, people).await
}

async fn token_of(username: Option<&str>, people: Vec<Account>) -> Option<String> {
    let request = TokenRequest {
        client_id: "app".to_owned(),
        tenant_id: "tenant".to_owned(),
        username: username.map(str::to_owned),
        scopes: Vec::new(),
    };
    let token = acquire_token(&People(people), &request).await.ok()?;
    Some(token.expose().to_owned())
}

#[tokio::test]
async fn one_known_person_is_not_asked_again() {
    assert_eq!(token(None, &["ann"]).await.unwrap(), "token of ann");
    assert_eq!(token(Some("ann"), &["ann"]).await.unwrap(), "token of ann");
}

/// To ask the person, or to refuse, is both right.
#[tokio::test]
async fn a_call_never_takes_one_of_several_people_by_chance() {
    let token = token(None, &["ann", "ben"]).await;
    assert_ne!(token.as_deref(), Some("token of ann"));
}

#[tokio::test]
async fn a_call_for_one_person_never_gets_the_token_of_another_one() {
    let token = token(Some("ben"), &["ann"]).await;
    assert_ne!(token.as_deref(), Some("token of ann"));
}

/// The store ignores the name here and gives everybody.
#[tokio::test]
async fn the_name_chooses_between_several_people() {
    let people = ["ann", "ben"];
    assert_eq!(token(Some("ben"), &people).await.unwrap(), "token of ben");
    assert_eq!(token(Some("Ben"), &people).await.unwrap(), "token of ben");
    assert_eq!(token(Some("eve"), &people).await.unwrap(), "asked for eve");
    // The same name in two tenants is a doubt.
    let both = ["ben", "ben"];
    assert_eq!(token(Some("ben"), &both).await.unwrap(), "asked for ben");
    // Nobody knows whose account this is.
    let nameless = vec![Account::new("1")];
    let token = token_of(Some("ben"), nameless).await;
    assert_eq!(token.unwrap(), "asked for ben");
}
