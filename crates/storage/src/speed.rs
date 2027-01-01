//! A limit for the connection, so that the others in the house can use it as well.

use std::{
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

/// How much may go to the servers and come from them in a second. Cheap to clone, and everybody shares one limit.
#[derive(Clone, Debug, Default)]
pub struct Speed {
    pub(crate) up: Arc<Brake>,
    pub(crate) down: Arc<Brake>,
}

impl Speed {
    /// In bytes per second, and zero for no limit. Transfers that are running follow within a second.
    pub fn set(&self, up: u64, down: u64) {
        self.up.limit.store(up, Ordering::Relaxed);
        self.down.limit.store(down, Ordering::Relaxed);
    }
}

#[derive(Debug, Default)]
pub(crate) struct Brake {
    limit: AtomicU64,
    /// When somebody last took something, and how many bytes were left then. Below zero, all others wait.
    left: Mutex<Option<(Instant, f64)>>,
}

impl Brake {
    /// Waits until it is the turn of these bytes, and calls `waiting` at least once in a second until then.
    pub async fn turn(&self, bytes: usize, waiting: impl Fn()) {
        while let Some(rest) = self.take(bytes) {
            waiting();
            tokio::time::sleep(rest.clamp(Duration::from_millis(1), Duration::from_secs(1))).await;
        }
    }

    /// Nothing if it is their turn now, and otherwise how long that will take.
    fn take(&self, bytes: usize) -> Option<Duration> {
        let limit = self.limit.load(Ordering::Relaxed) as f64;
        if limit == 0.0 {
            return None;
        }
        let mut state = self.left.lock().unwrap_or_else(PoisonError::into_inner);
        let now = Instant::now();
        let (last, left) = state.unwrap_or((now, 0.0));
        // What nobody has used is gone. Otherwise a pause would be followed by a flood.
        let left = (left + now.duration_since(last).as_secs_f64() * limit).min(limit / 4.0);
        let wait = left < 0.0;
        *state = Some((now, if wait { left } else { left - bytes as f64 }));
        wait.then(|| Duration::from_secs_f64(-left / limit))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn everybody_together_stays_below_the_limit() {
        let speed = Speed::default();
        let start = Instant::now();
        speed.up.turn(1 << 30, || {}).await;
        assert!(start.elapsed() < Duration::from_millis(50), "without a limit nobody waits");

        speed.set(1_000_000, 0);
        let pieces = (0..10).map(|_| speed.up.turn(50_000, || {}));
        futures_util::future::join_all(pieces).await;
        // The first one goes at once, and the last one after the nine before it.
        let took = start.elapsed();
        assert!((400..900).contains(&took.as_millis()), "{took:?}");

        speed.down.turn(1 << 30, || {}).await;
        assert!(start.elapsed() < took + Duration::from_millis(50), "the other direction is free");
    }
}
