use std::sync::atomic::{AtomicU8, AtomicU64, Ordering};

use thiserror::Error;

const RUNNING: u8 = 0;
const CANCELLED: u8 = 1;
const COMMITTED: u8 = 2;

/// Shared between a worker and its owner. A job ends up either cancelled or committed, never both.
#[derive(Debug, Default)]
pub struct JobControl {
    state: AtomicU8,
    bytes: AtomicU64,
}

#[derive(Clone, Copy, Debug, Error, PartialEq, Eq)]
#[error("The work was cancelled.")]
pub struct Cancelled;

impl JobControl {
    /// Returns false when the job has already committed and can no longer be cancelled.
    pub fn cancel(&self) -> bool {
        self.settle(CANCELLED)
    }

    /// Claims the right to publish a result. Returns false when the job was cancelled first.
    pub fn commit(&self) -> bool {
        self.settle(COMMITTED)
    }

    fn settle(&self, outcome: u8) -> bool {
        match self
            .state
            .compare_exchange(RUNNING, outcome, Ordering::AcqRel, Ordering::Acquire)
        {
            Ok(_) => true,
            Err(settled) => settled == outcome,
        }
    }

    pub fn is_cancelled(&self) -> bool {
        self.state.load(Ordering::Acquire) == CANCELLED
    }

    pub fn checkpoint(&self) -> Result<(), Cancelled> {
        if self.is_cancelled() {
            Err(Cancelled)
        } else {
            Ok(())
        }
    }

    pub fn bytes_processed(&self) -> u64 {
        self.bytes.load(Ordering::Relaxed)
    }

    pub(crate) fn advance(&self, bytes: usize) {
        self.bytes.fetch_add(bytes as u64, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_of_cancel_and_commit_wins() {
        let control = JobControl::default();
        assert!(control.cancel() && control.cancel());
        assert!(!control.commit());
        assert_eq!(control.checkpoint(), Err(Cancelled));

        let control = JobControl::default();
        assert!(control.commit());
        assert!(!control.cancel());
        assert!(!control.is_cancelled());
    }
}
