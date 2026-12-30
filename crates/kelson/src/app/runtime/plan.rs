use std::pin::Pin;

use scopeguard::ScopeGuard;

use super::{
    super::{context::Context, error::TaskError},
    discard::discard,
};

pub type TaskResult<T> = Result<T, TaskError>;

pub type Task<T> =
    Box<dyn FnOnce(Context) -> Pin<Box<dyn Future<Output = TaskResult<T>> + Send>> + Send>;

pub type Worker = Task<()>;

pub enum Service {
    Run(Worker),
    Prepare(Task<Worker>),
}

impl Service {
    pub fn run<F, Fut>(task: F) -> Self
    where
        F: FnOnce(Context) -> Fut + Send + 'static,
        Fut: Future<Output = TaskResult<()>> + Send + 'static,
    {
        let worker: Worker = Box::new(|cx| Box::pin(task(cx)));

        Self::Run(worker)
    }

    pub fn prepare<T, P, PF, R, RF>(prepare: P, run: R) -> Self
    where
        T: Send + 'static,
        P: FnOnce(Context) -> PF + Send + 'static,
        PF: Future<Output = TaskResult<T>> + Send + 'static,
        R: FnOnce(Context, T) -> RF + Send + 'static,
        RF: Future<Output = TaskResult<()>> + Send + 'static,
    {
        // An unused callback can drop alongside another callback or the prepared resource.
        // Catch each destructor's panic separately so a second panic cannot abort the process.
        let prepare = scopeguard::guard(prepare, discard);
        let run = scopeguard::guard(run, discard);
        let preparation: Task<Worker> = Box::new(move |cx| {
            Box::pin(async move {
                let prepare = ScopeGuard::into_inner(prepare);
                let resource = prepare(cx).await?;
                let worker: Worker = Box::new(move |cx| {
                    Box::pin(async move {
                        let run = ScopeGuard::into_inner(run);

                        run(cx, resource).await
                    })
                });

                Ok(worker)
            })
        });

        Self::Prepare(preparation)
    }
}
