//! A connection that blocks, on a thread of its own.

use std::sync::mpsc;
use std::thread;

use agent_framework_types::Result;
use tokio::sync::oneshot;

use crate::database::driver_error;

type Job<T> = Box<dyn FnOnce(&mut T) + Send>;

/// A value on a thread of its own, for a driver that blocks.
///
/// The thread does one job after the other. When this value is dropped, the thread first does the jobs that it has already, then drops
/// its value and ends. So a slow end of a connection never stops a caller, and the end of the program does not wait for it.
pub struct Blocking<T> {
    name: &'static str,
    jobs: mpsc::Sender<Job<T>>,
}

impl<T: 'static> Blocking<T> {
    /// Starts the thread. `name` is the name of the database, for errors. The value is made on the thread, so it can be one that never
    /// changes its thread.
    ///
    /// # Errors
    ///
    /// The system gives no more threads.
    pub fn start(name: &'static str, make: impl FnOnce() -> T + Send + 'static) -> Result<Self> {
        let (sender, jobs) = mpsc::channel::<Job<T>>();
        let work = move || {
            let mut value = make();
            for job in jobs {
                job(&mut value);
            }
        };
        thread::Builder::new()
            .name(format!("af-{}", name.to_lowercase()))
            .spawn(work)
            .map_err(|error| driver_error(name, error))?;
        Ok(Self { name, jobs: sender })
    }

    /// Puts a job behind the others. The job also runs when the caller does not wait for the answer.
    ///
    /// # Errors
    ///
    /// The thread has stopped, because a job before this one had a panic.
    pub fn send<A: Send + 'static>(
        &self,
        job: impl FnOnce(&mut T) -> A + Send + 'static,
    ) -> Result<Answer<A>> {
        let (sender, answer) = oneshot::channel();
        let job = move |value: &mut T| {
            // The caller can be gone. That is no error.
            let _ = sender.send(job(value));
        };
        let stopped = || driver_error(self.name, STOPPED);
        self.jobs.send(Box::new(job)).map_err(|_| stopped())?;
        Ok(Answer {
            name: self.name,
            answer,
        })
    }

    /// Does a job, and waits for its answer.
    ///
    /// # Errors
    ///
    /// The thread has stopped.
    pub async fn run<A: Send + 'static>(
        &self,
        job: impl FnOnce(&mut T) -> A + Send + 'static,
    ) -> Result<A> {
        self.send(job)?.wait().await
    }
}

const STOPPED: &str = "The thread of the connection has stopped.";

/// The answer of a job that may still run.
#[must_use = "without it nobody sees an error of the job"]
pub struct Answer<A> {
    name: &'static str,
    answer: oneshot::Receiver<A>,
}

impl<A> Answer<A> {
    /// Waits for the end of the job.
    ///
    /// # Errors
    ///
    /// The thread has stopped.
    pub async fn wait(self) -> Result<A> {
        let answer = self.answer.await;
        answer.map_err(|_| driver_error(self.name, STOPPED))
    }
}

#[cfg(test)]
mod tests {
    use std::rc::Rc;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Duration;

    use super::*;

    #[tokio::test]
    async fn a_value_stays_on_its_thread_and_works_in_order() {
        // An `Rc` can never go to another thread.
        let list = Blocking::start("Test", || Rc::new(Vec::new())).unwrap();
        for number in 0..3 {
            let push = move |list: &mut Rc<Vec<i32>>| Rc::make_mut(list).push(number);
            drop(list.send(push).unwrap());
        }
        assert_eq!(list.run(|list| list.to_vec()).await.unwrap(), [0, 1, 2]);
    }

    #[tokio::test]
    async fn a_panic_is_an_error_for_this_caller_and_the_next_one() {
        let value = Blocking::start("Test", || 1).unwrap();
        let error = value.run(|_| panic!("a job can fail")).await;
        let _: () = match error {
            Err(error) => assert!(error.to_string().starts_with("Test operation"), "{error}"),
            Ok(()) => panic!("the job has no answer"),
        };
        // The thread needs a moment to end.
        let error = loop {
            match value.run(|value| *value).await {
                Ok(_) => tokio::time::sleep(Duration::from_millis(1)).await,
                Err(error) => break error,
            }
        };
        assert!(error.to_string().starts_with("Test operation"), "{error}");
    }

    #[tokio::test]
    async fn a_dropped_thread_does_its_jobs_and_nobody_waits_for_it() {
        struct Slow(Arc<AtomicBool>, Option<oneshot::Sender<()>>);
        impl Drop for Slow {
            fn drop(&mut self) {
                assert!(self.0.load(Ordering::SeqCst));
                let _ = self.1.take().map(|ended| ended.send(()));
            }
        }
        let is_done = Arc::<AtomicBool>::default();
        let (sender, ended) = oneshot::channel();
        let value = Blocking::start("Test", {
            let is_done = Arc::clone(&is_done);
            move || Slow(is_done, Some(sender))
        });
        let value = value.unwrap();
        let answer = value.send(|slow| {
            thread::sleep(Duration::from_millis(50));
            slow.0.store(true, Ordering::SeqCst);
        });
        drop(answer.unwrap());
        drop(value);
        assert!(!is_done.load(Ordering::SeqCst));
        ended.await.unwrap();
    }
}
