//! Where an application keeps a token between runs.

use std::{future, pin::Pin};

use crate::{BoxError, Token};

/// Where an application keeps the token of one account between runs.
///
/// Implement the methods as `async fn`. The trait cannot be used as `dyn TokenStore`.
///
/// The source reports store errors as [`Error::Token`](crate::Error::Token), even if the
/// store itself needs a sign-in. If saving a renewed token fails, requests keep using it
/// and the source logs the failure without its cause. Log the cause in the store if you
/// need it, taking care to omit secrets.
pub trait TokenStore: Send + Sync + 'static {
    /// Returns the token saved last, or `None` if there is none.
    ///
    /// Wait for any earlier write to finish. A stale read, including one from a replica
    /// that is behind, can cause a source to reuse a refresh token.
    ///
    /// # Errors
    ///
    /// Returns an error if the store cannot read or decode the token.
    fn load(&self) -> impl Future<Output = Result<Option<Token>, BoxError>> + Send;

    /// Replaces the saved token, or removes it if `token` is `None`.
    ///
    /// Update the store atomically so a crash leaves either the old token or the new one.
    /// The source drops the future after 5 seconds. If a write can outlive that future,
    /// make both [`load`](Self::load) and `save` wait for it. Otherwise a late write can
    /// undo a sign-out. A synchronous write with no `await` also preserves this order.
    ///
    /// # Errors
    ///
    /// Returns an error if the store cannot save or remove the token.
    fn save(&self, token: Option<&Token>) -> impl Future<Output = Result<(), BoxError>> + Send;

    /// Keeps other sources from changing the token until the returned guard is dropped.
    ///
    /// Implement this if multiple sources or processes share a token. The default locks
    /// nothing. Wait without blocking the thread, for example by retrying `try_lock` after
    /// a short async sleep. The source waits up to 30 seconds for the lock.
    ///
    /// During renewal, the source holds the guard from before [`load`](Self::load) through
    /// [`save`](Self::save). It also holds the guard while [`replace`](crate::TokenSource::replace)
    /// or [`clear`](crate::TokenSource::clear) saves a change. The guard must own what it needs.
    ///
    /// Without a lock, two sources can send the same refresh token. This can also happen if
    /// saving fails and the other sources cannot see the new token.
    ///
    /// # Errors
    ///
    /// Returns an error if the store cannot acquire the lock.
    fn lock(&self) -> impl Future<Output = Result<impl Send + 'static, BoxError>> + Send {
        future::ready(Ok(()))
    }
}

type Boxed<'a, T> = Pin<Box<dyn Future<Output = Result<T, BoxError>> + Send + 'a>>;

/// Store of any type.
pub trait AnyStore: Send + Sync {
    fn load(&self) -> Boxed<'_, Option<Token>>;
    fn save<'a>(&'a self, token: Option<&'a Token>) -> Boxed<'a, ()>;
    fn lock(&self) -> Boxed<'_, Box<dyn Send>>;
}

impl<S: TokenStore> AnyStore for S {
    fn load(&self) -> Boxed<'_, Option<Token>> {
        Box::pin(TokenStore::load(self))
    }

    fn save<'a>(&'a self, token: Option<&'a Token>) -> Boxed<'a, ()> {
        Box::pin(TokenStore::save(self, token))
    }

    fn lock(&self) -> Boxed<'_, Box<dyn Send>> {
        Box::pin(async move {
            let guard = TokenStore::lock(self).await?;

            Ok(Box::new(guard) as Box<dyn Send>)
        })
    }
}
