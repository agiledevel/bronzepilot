//! Bounded cleanup for test fixtures that own a short-lived watcher executable.

use std::{
    io,
    path::Path,
    time::{Duration, Instant},
};

fn remove_until(mut remove: impl FnMut() -> io::Result<()>, deadline: Instant) -> io::Result<()> {
    loop {
        match remove() {
            Ok(()) => return Ok(()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(error) if Instant::now() >= deadline => return Err(error),
            Err(_) => std::thread::yield_now(),
        }
    }
}

/// Removes all fixture files, retrying transient executable locks within five seconds.
pub(crate) fn remove_fixture(path: &Path) -> io::Result<()> {
    remove_until(
        || std::fs::remove_dir_all(path),
        Instant::now() + Duration::from_secs(5),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retries_watcher_lock_and_reports_exhaustion() {
        let mut attempts = 0;
        let result = remove_until(
            || {
                attempts += 1;
                if attempts < 3 {
                    Err(io::Error::from_raw_os_error(5))
                } else {
                    Ok(())
                }
            },
            Instant::now() + Duration::from_secs(1),
        );
        assert!(result.is_ok());
        assert_eq!(attempts, 3);
        let error = remove_until(|| Err(io::Error::from_raw_os_error(5)), Instant::now())
            .err()
            .unwrap_or_else(|| panic!("exhausted cleanup must return its OS cause"));
        assert_eq!(error.raw_os_error(), Some(5));
    }
}
