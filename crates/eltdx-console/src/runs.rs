//! In-process bookkeeping for active runs.
//!
//! The store is the source of truth for run rows; this registry only prevents
//! two schedulers/operators from starting the same task twice and carries the
//! cooperative cancellation flag into the engine.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

#[derive(Default)]
pub struct RunRegistry {
    tasks: Mutex<HashSet<i64>>,
    cancels: Mutex<HashMap<i64, Arc<AtomicBool>>>,
    pauses: Mutex<HashMap<i64, Arc<AtomicBool>>>,
}

impl RunRegistry {
    /// Claims a task for execution; `false` means it is already running.
    pub fn claim_task(&self, task_id: i64) -> bool {
        self.tasks
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .insert(task_id)
    }

    pub fn release_task(&self, task_id: i64) {
        self.tasks
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .remove(&task_id);
    }

    pub fn is_task_running(&self, task_id: i64) -> bool {
        self.tasks
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .contains(&task_id)
    }

    /// Number of tasks currently claimed by a runner.
    ///
    /// Restore refuses to run while this is non-zero: swapping the database out
    /// from under a writer would leave the collection engine pushing rows into
    /// a file nobody will read again.
    pub fn active_tasks(&self) -> usize {
        self.tasks
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .len()
    }

    /// Creates (or reuses) the cancellation flag for a run.
    pub fn register_run(&self, run_id: i64) -> Arc<AtomicBool> {
        let mut cancels = self
            .cancels
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        self.pauses
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .entry(run_id)
            .or_insert_with(|| Arc::new(AtomicBool::new(false)));
        Arc::clone(
            cancels
                .entry(run_id)
                .or_insert_with(|| Arc::new(AtomicBool::new(false))),
        )
    }

    /// The cooperative pause flag for a run, created on first use.
    pub fn pause_flag(&self, run_id: i64) -> Arc<AtomicBool> {
        let mut pauses = self
            .pauses
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        Arc::clone(
            pauses
                .entry(run_id)
                .or_insert_with(|| Arc::new(AtomicBool::new(false))),
        )
    }

    /// Requests a pause; `false` when the run is not active here.
    pub fn pause_run(&self, run_id: i64) -> bool {
        let pauses = self
            .pauses
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        match pauses.get(&run_id) {
            Some(flag) => {
                flag.store(true, Ordering::SeqCst);
                true
            }
            None => false,
        }
    }

    /// Requests cancellation; `false` when the run is not active here.
    pub fn cancel_run(&self, run_id: i64) -> bool {
        let cancels = self
            .cancels
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        match cancels.get(&run_id) {
            Some(flag) => {
                flag.store(true, Ordering::SeqCst);
                true
            }
            None => false,
        }
    }

    pub fn finish_run(&self, run_id: i64) {
        self.cancels
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .remove(&run_id);
        self.pauses
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .remove(&run_id);
    }

    pub fn active_runs(&self) -> Vec<i64> {
        let mut runs: Vec<i64> = self
            .cancels
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .keys()
            .copied()
            .collect();
        runs.sort_unstable();
        runs
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tasks_are_claimed_once_at_a_time() {
        let registry = RunRegistry::default();
        assert!(registry.claim_task(7));
        assert!(!registry.claim_task(7));
        assert!(registry.is_task_running(7));
        registry.release_task(7);
        assert!(!registry.is_task_running(7));
        assert!(registry.claim_task(7));
    }

    #[test]
    fn cancellation_is_per_run_and_idempotent() {
        let registry = RunRegistry::default();
        let flag = registry.register_run(11);
        assert_eq!(registry.active_runs(), vec![11]);
        assert!(!flag.load(Ordering::SeqCst));
        assert!(registry.cancel_run(11));
        assert!(flag.load(Ordering::SeqCst));
        assert!(registry.cancel_run(11));
        assert!(!registry.cancel_run(12));
        registry.finish_run(11);
        assert!(registry.active_runs().is_empty());
        assert!(!registry.cancel_run(11));
    }

    #[test]
    fn pause_is_separate_from_cancel() {
        let registry = RunRegistry::default();
        let flag = registry.pause_flag(21);
        registry.register_run(21);
        assert!(!flag.load(Ordering::SeqCst));
        assert!(registry.pause_run(21));
        assert!(flag.load(Ordering::SeqCst));
        assert!(!registry.pause_run(22));
        // Pausing must not cancel: a paused run keeps its data and can resume.
        assert!(registry.cancel_run(21));
        assert!(flag.load(Ordering::SeqCst));
        registry.finish_run(21);
        assert!(!registry.pause_run(21));
    }
}
