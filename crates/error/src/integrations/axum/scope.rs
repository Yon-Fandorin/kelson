use crate::RenderContext;

tokio::task_local! {
    static REQUEST: RenderContext;
}

impl RenderContext {
    /// Supplies the context for axum error conversions while polling `work`.
    /// Nested scopes restore the previous context. Spawned tasks must set
    /// their own context. No Tokio runtime is needed to use the scope.
    pub async fn scope_http<F: Future>(&self, work: F) -> F::Output {
        REQUEST.scope(self.clone(), work).await
    }
}

pub fn current() -> RenderContext {
    REQUEST.try_with(Clone::clone).unwrap_or_default()
}
