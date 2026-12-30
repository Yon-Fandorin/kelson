//! The state behind an `Error` and the defaults for each way of constructing it.

use std::{borrow::Cow, error::Error as StdError, time::Duration};

use super::{message::Message, source::WithContext};
use crate::{Args, CodedError, Kind, Retry, Violations, builtin, status::valid_status};

pub struct Inner {
    pub kind: Kind,
    pub code: &'static str,
    pub args: Args,
    pub public_message: Option<String>,
    pub help: Option<String>,
    pub violations: Option<Violations>,
    pub retry_after: Option<Duration>,
    // The error type, classifier or `Error::with_handler_retry` can override the kind's default.
    pub retry: Option<Retry>,
    // The error type or `Error::with_status` can override the kind's default.
    pub status: Option<u16>,
    pub cause: WithContext,
}

impl Inner {
    pub fn new(
        kind: Kind,
        code: &'static str,
        source: Box<dyn StdError + Send + Sync + 'static>,
    ) -> Self {
        Self {
            kind,
            code,
            args: Args::new(),
            public_message: None,
            help: None,
            violations: None,
            retry_after: None,
            retry: None,
            status: None,
            cause: WithContext {
                contexts: Vec::new(),
                source,
            },
        }
    }

    pub fn from_code(kind: Kind, code: &'static str) -> Self {
        let mut inner = Self::new(kind, code, Box::new(Message::Default(code.to_owned())));
        if code.starts_with("kelson.")
            && let Some(info) = builtin::CODES
                .iter()
                .find(|info| info.kind == kind && info.code == code)
        {
            inner.status = Some(info.status);
            if let Some(message) = info.public_message {
                inner.set_public_message(message.to_owned());
            }
        }

        inner
    }

    pub fn from_coded(error: Box<dyn CodedError>) -> Self {
        let kind = error.kind();
        let public = (kind != Kind::Internal).then_some(error.as_ref());

        Self {
            kind,
            code: error.code().as_str(),
            args: public.map_or_else(Args::new, CodedError::args),
            public_message: public
                .and_then(CodedError::public_message)
                .map(Cow::into_owned),
            help: public.and_then(CodedError::help).map(Cow::into_owned),
            violations: public.and_then(CodedError::violations).cloned(),
            retry_after: error.retry_after(),
            retry: Some(error.handler_retry()),
            status: Some(error.status()).filter(|status| valid_status(*status)),
            cause: WithContext {
                contexts: Vec::new(),
                source: error,
            },
        }
    }

    pub fn from_violations(violations: Violations) -> Self {
        let mut inner = Self::from_code(Kind::InvalidArgument, builtin::VALIDATION_FAILED.as_str());
        inner.set_violations(violations);

        inner
    }

    // Keeps the `count` argument of a validation error equal to the number of its violations.
    pub fn set_violations(&mut self, violations: Violations) {
        if self.code == builtin::VALIDATION_FAILED.as_str() {
            self.args.insert("count", &violations.len());
        }

        self.violations = Some(violations);
    }

    pub fn set_public_message(&mut self, message: String) {
        if let Some(Message::Default(text)) = self.cause.source.downcast_mut::<Message>() {
            text.clone_from(&message);
        }

        self.public_message = Some(message);
    }
}
