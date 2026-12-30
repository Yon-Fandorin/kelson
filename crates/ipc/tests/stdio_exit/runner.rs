use std::{env, error::Error, ffi::OsStr, path::PathBuf};

use tokio::time::timeout;

#[cfg(target_os = "linux")]
use super::linux;
use super::{child, exit, group, pipes};

/// Runs a child mode when requested, or the parent scenarios by default.
#[tokio::main(flavor = "current_thread")]
pub async fn main() -> Result<(), Box<dyn Error>> {
    let mut args = env::args_os().skip(1);
    let argument = args.next();
    let path = args.next().map(PathBuf::from).unwrap_or_default();
    match argument.as_deref().and_then(OsStr::to_str) {
        Some("--saving-child") => return child::saving_child(&path).await,
        Some("--chatty-child") => return child::chatty_child(&path).await,
        Some("--worker-child") => return child::worker_child().await,
        Some("--noisy-child") => return child::noisy_child().await,
        Some("--failing-child") => return child::failing_child().await,
        Some("--early-exit") => return child::early_exit(),
        Some("--stubborn-child") => return child::stubborn_child().await,
        Some(mode @ ("--parent" | "--exiting-parent")) => {
            return child::parent(mode, &path);
        },
        Some("--grandchild") => return child::grandchild(&path).await,
        #[cfg(unix)]
        Some("--moving-parent") => return child::moving_parent(&path).await,
        #[cfg(unix)]
        Some("--group-member") => return child::wait_for_cleanup(&path).await,
        #[cfg(unix)]
        Some("--terminating-child") => return child::terminating_child(&path).await,
        _ => {},
    }

    let dir = tempfile::tempdir()?;
    let dir = dir.path();
    group::refuse_missing_group_command(dir);

    timeout(child::CHILD_LIFETIME, async {
        tokio::try_join!(
            pipes::refuse_to_use_an_untaken_stderr(),
            pipes::keep_the_stderr_setting_of_the_command(dir),
            pipes::shutdown_drains_stdout_after_taking_stderr(),
            exit::let_the_child_save_before_it_exits(dir),
            exit::give_a_dropped_child_the_same_time(dir),
            exit::give_a_cancelled_shutdown_the_same_time(dir),
            exit::drain_the_output_of_an_exiting_child(dir),
            exit::wait_without_closing_the_pipes(),
            exit::wait_before_taking_stderr(),
            exit::need_the_time_driver_only_above_zero(),
            group::stop_only_the_child_by_default(),
            group::stop_the_group_on_shutdown(),
            group::kill_the_group_on_drop(),
            group::kill_the_group_on_runtime_drop(),
        )?;

        #[cfg(unix)]
        tokio::try_join!(
            exit::send_no_sigterm_at_zero(),
            exit::terminate_a_child_that_ignores_stdin(dir),
            exit::terminate_a_child_that_never_stops_writing(),
            group::kill_the_child_even_if_it_left_the_group(),
            group::return_the_status_while_a_descendant_holds_stdout(),
        )?;

        #[cfg(windows)]
        group::close_the_job_when_the_direct_child_exits().await?;

        #[cfg(target_os = "linux")]
        tokio::try_join!(
            linux::reap_child_with_open_stdout(),
            linux::kill_the_child_with_its_runtime(),
            linux::skip_the_grace_period_on_unwind(),
        )?;

        Ok::<_, Box<dyn Error>>(())
    })
    .await??;

    // The paused clock would fire the outer timeout early.
    exit::kill_a_child_that_ignores_every_request_to_exit().await
}
