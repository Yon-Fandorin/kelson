//! Classification of concrete and boxed errors, with registered types taking precedence.

use std::{any::TypeId, error::Error as StdError};

#[cfg(feature = "validator")]
use super::message::Message;
use super::{inner::Inner, source::WithContext};
#[cfg(any(feature = "sqlx", feature = "validator"))]
use crate::integrations;
use crate::{Kind, builtin, registry::into_coded_error};

pub fn classify(
    type_id: Option<TypeId>,
    source: Box<dyn StdError + Send + Sync + 'static>,
) -> Inner {
    // A boxed error keeps its added contexts in this wrapper.
    let source = match source.downcast::<WithContext>() {
        Ok(cause) => {
            let mut inner = classify(None, cause.source);
            inner.cause.contexts = cause.contexts;

            return inner;
        },
        Err(source) => source,
    };

    let source = match into_coded_error(type_id, source) {
        Ok(error) => return Inner::from_coded(error),
        Err(source) => source,
    };

    #[cfg(feature = "sqlx")]
    if let Some((kind, retry)) = integrations::sqlx::classify(&*source) {
        let mut inner = Inner::new(kind, kind.default_code().as_str(), source);
        inner.retry = retry;

        return inner;
    }

    #[cfg(feature = "validator")]
    if let Some((violations, log_message)) = integrations::validator::classify(&*source) {
        let mut inner = Inner::from_violations(violations);
        inner.cause.source = Box::new(Message::Diagnostic(log_message));

        return inner;
    }

    Inner::new(Kind::Internal, builtin::INTERNAL.as_str(), source)
}
