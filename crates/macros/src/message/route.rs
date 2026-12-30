//! Checks topic names and request methods in message derives.

use syn::{Error, LitStr, Result};

use super::kind::Kind;

// Every route needs text other than whitespace. Topics, unlike request methods, also refuse
// control characters and Unicode noncharacters.
pub fn check_route(route: &LitStr, kind: Kind) -> Result<()> {
    let text = route.value();
    let reject = |message: &str| Err(Error::new(route.span(), message));
    if text.trim().is_empty() {
        return reject("expected a nonempty route");
    }

    if kind == Kind::Request {
        return Ok(());
    }

    if text.chars().any(char::is_control) {
        return reject("topic contains a control character");
    }

    if text.chars().any(is_noncharacter) {
        return reject("topic contains a Unicode noncharacter");
    }

    Ok(())
}

// Unicode reserves U+FDD0 through U+FDEF and the last two code points of
// every plane as noncharacters.
fn is_noncharacter(ch: char) -> bool {
    ('\u{fdd0}'..='\u{fdef}').contains(&ch) || ch as u32 & 0xffff >= 0xfffe
}

#[cfg(test)]
mod tests;
