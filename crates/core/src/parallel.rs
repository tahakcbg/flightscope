use std::num::NonZeroUsize;
use std::sync::{Mutex, PoisonError};
use std::thread;

/// Runs `work` on every task and returns the results in task order. Each thread builds one
/// `state` and reuses it for all of its tasks.
pub fn map<T: Send, S, R: Send>(
    tasks: Vec<T>,
    state: impl Fn() -> S + Sync,
    work: impl Fn(&mut S, T) -> R + Sync,
) -> Vec<R> {
    let threads = thread::available_parallelism()
        .map_or(1, NonZeroUsize::get)
        .min(tasks.len());
    let mut results: Vec<Option<R>> = Vec::new();
    results.resize_with(tasks.len(), || None);
    let queue = Mutex::new(tasks.into_iter().zip(&mut results));
    let run = || {
        let mut state = state();
        loop {
            let next = queue.lock().unwrap_or_else(PoisonError::into_inner).next();
            let Some((task, result)) = next else {
                break;
            };
            *result = Some(work(&mut state, task));
        }
    };
    thread::scope(|scope| {
        for _ in 1..threads {
            scope.spawn(run);
        }
        run();
    });
    results.into_iter().flatten().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn results_keep_the_order_of_their_tasks() {
        let squares = map((0..1000_u64).collect(), || (), |(), value| value * value);
        assert!(squares.into_iter().eq((0..1000).map(|value| value * value)));
        assert!(map(Vec::<u8>::new(), || (), |(), value| value).is_empty());
    }

    #[test]
    #[should_panic]
    fn a_panic_reaches_the_caller() {
        map(vec![(); 64], || (), |(), ()| panic!("deliberate"));
    }
}
