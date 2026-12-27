//! Sandbox payment adapters. No configurable API origins or production mode.
pub mod binding;
pub mod ops;
pub mod rails;
pub mod truelayer;
use std::{
    sync::atomic::{AtomicBool, AtomicUsize, Ordering},
    time::Instant,
};
pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
pub fn check(ok: bool, msg: &'static str) -> Result<()> {
    if ok { Ok(()) } else { Err(msg.into()) }
}

/// Workers stop taking new jobs on the first error. In-flight calls finish normally.
pub fn batch(ids: &[i64], workers: usize, task: impl Fn(i64) -> Result<()> + Sync) -> Result<()> {
    check(
        (1..=4).contains(&workers)
            && !ids.is_empty()
            && ids.len() <= 1000
            && ids.iter().all(|i| *i > 0)
            && ids.iter().collect::<std::collections::HashSet<_>>().len() == ids.len(),
        "invalid batch",
    )?;
    let index = AtomicUsize::new(0);
    let stopped = AtomicBool::new(false);
    let start = Instant::now();
    std::thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| {
                while !stopped.load(Ordering::Acquire) {
                    let Some(&seq) = ids.get(index.fetch_add(1, Ordering::Relaxed)) else {
                        break;
                    };
                    if let Err(err) = task(seq) {
                        stopped.store(true, Ordering::Release);
                        eprintln!("journal {seq}: {err}");
                        break;
                    }
                }
            });
        }
    });
    check(
        !stopped.load(Ordering::Acquire),
        "batch interrupted; inspect existing journal before resuming",
    )?;
    let secs = start.elapsed().as_secs_f64();
    println!(
        "{} transfers in {:.3}s ({:.2}/s, {} workers)",
        ids.len(),
        secs,
        ids.len() as f64 / secs,
        workers
    );
    Ok(())
}
use rusqlite::Connection;
use std::time::Duration;
pub fn open(file: &str) -> Result<Connection> {
    let db = Connection::open_with_flags(file, rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    db.busy_timeout(Duration::from_secs(10))?;
    Ok(db)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bounded() {
        let barrier = std::sync::Barrier::new(4);
        let total = AtomicUsize::new(0);
        batch(&(1..=4).collect::<Vec<_>>(), 4, |_| {
            barrier.wait();
            total.fetch_add(1, Ordering::Relaxed);
            Ok(())
        })
        .unwrap();
        assert_eq!(total.load(Ordering::Relaxed), 4);
        assert!(batch(&[1, 1], 2, |_| panic!()).is_err());
        assert!(
            batch(&[1, 2], 1, |n| {
                assert_eq!(n, 1);
                Err("stop".into())
            })
            .is_err()
        );
    }
}

pub mod dashboard;
