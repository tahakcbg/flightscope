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
                let repaint = repaint;
                let outcome = work(&worker_control);
                if !worker_control.is_cancelled() {
                    let _ = sender.send(outcome);
                }
                drop(sender);
                drop(repaint);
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

struct RepaintOnDrop(egui::Context);

impl Drop for RepaintOnDrop {
    fn drop(&mut self) {
        self.0.request_repaint();
    }
}

#[cfg(test)]
mod tests {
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
    fn a_panicking_worker_is_reported() {
        let job = Job::spawn(&egui::Context::default(), "panics", |_| {
            std::panic::resume_unwind(Box::new("deliberate"));
        })
        .unwrap();
        assert_eq!(wait(&job), None);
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
