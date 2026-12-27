use std::io;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError, sync_channel};
use std::thread::{self, JoinHandle};

use eframe::egui;
use flightscope_core::JobControl;

pub struct Job<T> {
    control: Arc<JobControl>,
    result: Receiver<T>,
    worker: Option<JoinHandle<()>>,
}

pub enum Progress<T> {
    Running,
    Finished(T),
    Crashed,
}

impl<T: Send + 'static> Job<T> {
    pub fn spawn(
        ctx: &egui::Context,
        name: &str,
        work: impl FnOnce(&JobControl) -> T + Send + 'static,
    ) -> io::Result<Self> {
        let control = Arc::new(JobControl::default());
        let (sender, result) = sync_channel(1);
        let repaint = RepaintOnDrop(ctx.clone());
        let worker_control = Arc::clone(&control);
        let worker = thread::Builder::new()
            .name(name.to_owned())
            .spawn(move || {
                let _repaint = repaint;
                let sender = sender;
                let outcome = work(&worker_control);
                let _ = sender.send(outcome);
            })?;
        Ok(Self {
            control,
            result,
            worker: Some(worker),
        })
    }

    pub fn poll(&self) -> Progress<T> {
        match self.result.try_recv() {
            Ok(outcome) => Progress::Finished(outcome),
            Err(TryRecvError::Empty) => Progress::Running,
            Err(TryRecvError::Disconnected) => Progress::Crashed,
        }
    }
}

impl<T> Job<T> {
    pub fn bytes_processed(&self) -> u64 {
        self.control.bytes_processed()
    }

    /// Returns false when the work has already taken effect and its outcome stands.
    pub fn cancel(&self) -> bool {
        self.control.cancel()
    }

    pub fn is_cancelled(&self) -> bool {
        self.control.is_cancelled()
    }

    pub fn cancel_and_wait(mut self) {
        self.control.cancel();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

impl<T> Drop for Job<T> {
    fn drop(&mut self) {
        self.control.cancel();
    }
}

type Work<T> = Box<dyn FnOnce(&JobControl) -> T + Send>;

const MAX_WORKERS: usize = 2;

/// Runs only the newest request. Older ones are cancelled and their outcomes discarded, and a
/// request waits while two workers are still running, so rapid changes cannot pile up threads.
pub struct Latest<T> {
    name: &'static str,
    workers: Vec<Job<T>>,
    waiting: Option<Work<T>>,
}

impl<T: Send + 'static> Latest<T> {
    pub fn new(name: &'static str) -> Self {
        Self {
            name,
            workers: Vec::new(),
            waiting: None,
        }
    }

    pub fn start(
        &mut self,
        ctx: &egui::Context,
        work: impl FnOnce(&JobControl) -> T + Send + 'static,
    ) -> io::Result<()> {
        self.cancel();
        if self.workers.len() < MAX_WORKERS {
            self.workers.push(Job::spawn(ctx, self.name, work)?);
        } else {
            self.waiting = Some(Box::new(work));
        }
        Ok(())
    }

    /// Returns whether there was a request to cancel.
    pub fn cancel(&mut self) -> bool {
        let was_active = self.is_active();
        self.waiting = None;
        for job in &self.workers {
            job.cancel();
        }
        was_active
    }

    pub fn is_active(&self) -> bool {
        self.waiting.is_some() || self.current().is_some()
    }

    pub fn bytes_processed(&self) -> u64 {
        self.current().map_or(0, Job::bytes_processed)
    }

    fn current(&self) -> Option<&Job<T>> {
        self.workers.iter().find(|job| !job.is_cancelled())
    }

    pub fn poll(&mut self, ctx: &egui::Context) -> io::Result<Progress<T>> {
        let mut newest = Progress::Running;
        self.workers.retain(|job| match job.poll() {
            Progress::Running => true,
            outcome => {
                if !job.is_cancelled() {
                    newest = outcome;
                }
                false
            }
        });
        if self.workers.len() < MAX_WORKERS
            && let Some(work) = self.waiting.take()
        {
            self.workers.push(Job::spawn(ctx, self.name, work)?);
        }
        Ok(newest)
    }
}

struct RepaintOnDrop(egui::Context);

impl Drop for RepaintOnDrop {
    fn drop(&mut self) {
        self.0.request_repaint();
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::mpsc::channel;
    use std::time::Duration;

    use super::*;

    fn wait<T: Send + 'static>(job: &Job<T>) -> Option<T> {
        loop {
            match job.poll() {
                Progress::Running => thread::sleep(Duration::from_millis(1)),
                Progress::Finished(outcome) => return Some(outcome),
                Progress::Crashed => return None,
            }
        }
    }

    #[test]
    fn a_finished_job_delivers_its_result_once() {
        let job = Job::spawn(&egui::Context::default(), "answer", |_| 42).unwrap();
        assert_eq!(wait(&job), Some(42));
        assert!(matches!(job.poll(), Progress::Crashed));
    }

    #[test]
    fn dropping_a_job_cancels_its_worker() {
        let (stopped, worker_stopped) = channel();
        let job = Job::spawn(&egui::Context::default(), "endless", move |control| {
            while !control.is_cancelled() {
                thread::yield_now();
            }
            stopped.send(()).unwrap();
        })
        .unwrap();
        drop(job);
        worker_stopped
            .recv_timeout(Duration::from_secs(10))
            .unwrap();
    }

    #[test]
    fn a_cancelled_job_still_reports_how_it_ended() {
        let job = Job::spawn(&egui::Context::default(), "commits", |control| {
            while !control.is_cancelled() {
                thread::yield_now();
            }
            control.commit()
        })
        .unwrap();
        assert!(job.cancel());
        assert_eq!(wait(&job), Some(false));
    }

    #[test]
    fn only_the_newest_request_is_delivered_by_two_workers() {
        let ctx = egui::Context::default();
        let running = Arc::new(AtomicUsize::new(0));
        let most = Arc::new(AtomicUsize::new(0));
        let (release, gate) = channel::<()>();
        let gate = Arc::new(Mutex::new(gate));
        let mut latest = Latest::new("latest");
        for request in 0..100 {
            let (running, most) = (Arc::clone(&running), Arc::clone(&most));
            let gate = Arc::clone(&gate);
            latest
                .start(&ctx, move |_| {
                    most.fetch_max(running.fetch_add(1, Ordering::SeqCst) + 1, Ordering::SeqCst);
                    let _ = gate.lock().unwrap().recv();
                    running.fetch_sub(1, Ordering::SeqCst);
                    request
                })
                .unwrap();
            assert!(latest.is_active());
            assert!(matches!(latest.poll(&ctx).unwrap(), Progress::Running));
        }
        assert_eq!(latest.workers.len(), MAX_WORKERS);
        drop(release);
        let delivered = loop {
            match latest.poll(&ctx).unwrap() {
                Progress::Running => thread::yield_now(),
                Progress::Finished(request) => break request,
                Progress::Crashed => panic!("no worker panics"),
            }
        };
        assert_eq!(delivered, 99);
        assert!(!latest.is_active());
        assert!(most.load(Ordering::SeqCst) <= MAX_WORKERS);
    }

    #[test]
    fn a_cancelled_request_never_starts_or_arrives() {
        let ctx = egui::Context::default();
        let mut latest = Latest::new("cancelled");
        assert!(!latest.cancel());
        latest.start(&ctx, |_| 1).unwrap();
        assert!(latest.cancel());
        while !latest.workers.is_empty() {
            assert!(matches!(latest.poll(&ctx).unwrap(), Progress::Running));
            thread::yield_now();
        }
    }

    #[test]
    fn a_panicking_worker_is_reported() {
        let job = Job::spawn(&egui::Context::default(), "panics", |_| {
            std::panic::resume_unwind(Box::new("deliberate"));
        })
        .unwrap();
        assert_eq!(wait(&job), None);
    }

    #[test]
    fn the_window_is_woken_after_a_crash_can_be_seen() {
        let ctx = egui::Context::default();
        let shared = Arc::new(Mutex::new(None::<Job<()>>));
        let (seen, woken) = channel();
        let watched = Arc::clone(&shared);
        ctx.set_request_repaint_callback(move |_| {
            let job = watched.lock().unwrap();
            let is_crashed = matches!(job.as_ref().unwrap().poll(), Progress::Crashed);
            let _ = seen.send(is_crashed);
        });
        let (start, started) = channel::<()>();
        let job = Job::spawn(&ctx, "panics", move |_| {
            let _ = started.recv();
            std::panic::resume_unwind(Box::new("deliberate"));
        })
        .unwrap();
        *shared.lock().unwrap() = Some(job);
        start.send(()).unwrap();
        assert!(woken.recv_timeout(Duration::from_secs(10)).unwrap());
    }

    #[test]
    fn waiting_for_cancellation_joins_the_worker() {
        let resource = Arc::new(());
        let held = Arc::clone(&resource);
        let job = Job::spawn(&egui::Context::default(), "holds", move |control| {
            while !control.is_cancelled() {
                thread::yield_now();
            }
            drop(held);
        })
        .unwrap();
        job.cancel_and_wait();
        assert_eq!(Arc::strong_count(&resource), 1);
    }
}
