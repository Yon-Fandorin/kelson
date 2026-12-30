use std::{cell::Cell, io};

use tokio::sync::oneshot;

use super::supervise;

#[tokio::test]
async fn wait_error_releases_the_process_even_if_shutdown_is_ready() {
    struct FakeChild<'a>(&'a Cell<bool>);

    impl Drop for FakeChild<'_> {
        fn drop(&mut self) {
            self.0.set(true);
        }
    }

    // An unbiased select could choose the wait by chance on a single run.
    for _ in 0..64 {
        let released = Cell::new(false);
        let (release, returned) = oneshot::channel();
        drop(release);

        let error = supervise(
            FakeChild(&released),
            async |_| Err(io::Error::other("wait failed")),
            returned,
            async |_, _| panic!("shutdown won over wait"),
        )
        .await
        .unwrap_err();

        assert!(released.get());
        assert_eq!(error.to_string(), "wait failed");
    }
}
