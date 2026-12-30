#[cfg(target_os = "linux")]
use std::time::Duration;
use std::{env, error::Error, ffi::OsStr, path::PathBuf};

use tokio::time::timeout;

use super::{child, exit, group};

/// Runs the parent checks or the child mode selected by the parent.
#[tokio::main(flavor = "current_thread")]
pub async fn main() -> Result<(), Box<dyn Error>> {
    let mut args = env::args_os().skip(1);
    let mode = args.next();
    let marker = args.next().map(PathBuf::from).unwrap_or_default();
    match mode.as_deref().and_then(OsStr::to_str) {
        #[cfg(target_os = "linux")]
        Some("--child") => return child::pid_child(false).await,
        #[cfg(target_os = "linux")]
        Some("--exiting-child") => return child::pid_child(true).await,
        Some("--saving-child") => return child::saving_child(&marker).await,
        Some("--hangup-child") => return child::hangup_child(&marker).await,
        Some("--chatty-child") => return child::chatty_child(&marker).await,
        Some(parent @ ("--parent" | "--exiting-parent")) => {
            return child::parent(parent, &marker);
        },
        Some("--grandchild") => return child::grandchild(&marker).await,
        #[cfg(unix)]
        Some("--moving-parent") => return child::moving_parent(&marker).await,
        #[cfg(unix)]
        Some("--group-member") => return child::wait_for_cleanup(&marker).await,
        #[cfg(unix)]
        Some("--terminating-child") => return child::terminating_child(&marker).await,
        Some("--stubborn-child") => return child::stubborn_child().await,
        Some("--failing-child") => return child::failing_child().await,
        #[cfg(unix)]
        Some("--signaled-child") => return child::signaled_child().await,
        _ => {},
    }

    let dir = tempfile::tempdir()?;
    let dir = dir.path();

    timeout(child::CHILD_LIFETIME, async {
        tokio::try_join!(
            exit::let_the_child_save_before_it_exits(dir),
            exit::give_a_dropped_client_the_same_time(dir),
            exit::give_a_cancelled_shutdown_the_same_time(dir),
            exit::give_a_broken_connection_the_same_time(dir),
            exit::drain_the_output_of_an_exiting_child(dir),
            group::stop_only_the_child_by_default(),
            group::stop_the_group_on_shutdown(),
            group::kill_the_group_on_drop(),
            group::kill_the_group_on_runtime_drop(),
            exit::report_how_the_child_failed(),
            exit::stop_without_a_time_driver_at_zero(),
        )?;
        #[cfg(unix)]
        tokio::try_join!(
            exit::send_no_sigterm_at_zero(),
            exit::give_a_child_that_closed_stdout_the_same_time(dir),
            exit::terminate_a_child_that_ignores_stdin(dir),
            exit::terminate_a_child_that_never_stops_writing(),
            group::kill_the_child_even_if_it_left_the_group(),
            group::return_the_status_while_a_descendant_holds_stdout(),
        )?;

        Ok::<_, Box<dyn Error>>(())
    })
    .await??;

    #[cfg(target_os = "linux")]
    timeout(Duration::from_secs(10), async {
        exit::reap_child_with_open_stdout().await?;

        exit::kill_the_child_with_its_runtime().await
    })
    .await??;

    // Runs last and without a Tokio timer of its own, which the paused clock would fire early.
    exit::kill_a_child_that_ignores_every_request_to_exit().await
}
