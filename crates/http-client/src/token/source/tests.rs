use std::{
    collections::HashMap,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use super::{Token, TokenSource};

// A retry must never carry the old user's request with the new user's token.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_number_never_goes_with_the_token_of_the_sign_in_before() {
    const SIGN_INS: usize = 20_000;

    let tokens = TokenSource::builder(|_| async { Err("no token".into()) }).build();
    tokens.replace(numbered(0)).await.unwrap();
    let is_over = Arc::new(AtomicBool::new(false));
    let requests = tokio::spawn({
        let (tokens, is_over) = (tokens.clone(), Arc::clone(&is_over));
        async move {
            let mut started = Vec::new();
            while !is_over.load(Ordering::Relaxed) {
                let login = tokens.login();
                if let Ok(token) = tokens.token_of(login).await {
                    started.push((login, token.access_token.expose_secret().to_owned()));
                }
            }
            started
        }
    });

    let mut sign_ins = HashMap::new();
    for number in 1..=SIGN_INS {
        tokens.replace(numbered(number)).await.unwrap();
        sign_ins.insert(tokens.login(), number.to_string());
    }
    is_over.store(true, Ordering::Relaxed);
    for (login, token) in requests.await.unwrap() {
        if let Some(expected) = sign_ins.get(&login) {
            assert_eq!(token, *expected);
        }
    }
}

fn numbered(number: usize) -> Token {
    Token::new(number.to_string().try_into().unwrap())
}
