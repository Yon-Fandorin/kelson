//! A signup with two mismatched confirmations.

use validator::Validate;

#[derive(Validate)]
pub struct Signup {
    password: String,
    #[validate(must_match(other = "password"))]
    confirmation: String,
    #[validate(must_match(other = "password", code = "mismatch"))]
    repeated: String,
}

pub fn invalid_signup() -> Signup {
    Signup {
        password: "original".into(),
        confirmation: "first".into(),
        repeated: "second".into(),
    }
}
