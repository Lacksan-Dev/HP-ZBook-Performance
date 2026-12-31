// One lazy worker per rename editor. The editor admits a single operation
// at a time. A one-slot mailbox allows handoff while the worker is waking
// the frame for the previous result, without blocking that frame.
use std::{
    io,
    sync::mpsc::{self, SyncSender, TrySendError},
    thread::{self, JoinHandle},
};

type Job = Box<dyn FnOnce() + Send>;

#[derive(Default)]
pub(super) struct Dispatcher {
    resident: Option<(SyncSender<Job>, JoinHandle<()>)>,
}

impl Dispatcher {
    fn launch() -> io::Result<(SyncSender<Job>, JoinHandle<()>)> {
        let (send, receive) = mpsc::sync_channel::<Job>(1);
        let worker = thread::Builder::new()
            .name("rename-editor".into())
            .spawn(move || {
                while let Ok(job) = receive.recv() {
                    job();
                }
            })?;
        Ok((send, worker))
    }

    // A returned handle belongs to the pending operation. The persistent
    // thread belongs to the editor and joins only at shutdown or after exit.
    pub(super) fn submit(
        &mut self,
        reuse: bool,
        job: impl FnOnce() + Send + 'static,
    ) -> io::Result<Option<JoinHandle<()>>> {
        let mut job: Job = Box::new(job);
        if reuse {
            if self.resident.is_none() {
                self.resident = Self::launch().ok();
            }
            if let Some((sender, _)) = &self.resident {
                match sender.try_send(job) {
                    Ok(()) => return Ok(None),
                    Err(TrySendError::Full(_)) => return Err(io::ErrorKind::WouldBlock.into()),
                    Err(TrySendError::Disconnected(unsent)) => {
                        self.stop();
                        job = unsent;
                    }
                }
            }
        }
        // Only an unaccepted request can fall back. A lost response could
        // follow a completed move and must never trigger a second attempt.
        thread::Builder::new()
            .name("file-rename".into())
            .spawn(job)
            .map(Some)
    }

    fn stop(&mut self) {
        if let Some((sender, worker)) = self.resident.take() {
            drop(sender);
            let _ = worker.join();
        }
    }
}

impl Drop for Dispatcher {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn reuse_survives_a_separate_one_shot() {
        let mut dispatch = Dispatcher::default();
        assert!(dispatch.resident.is_none());
        let mut ids = Vec::new();
        for reuse in [true, false, true] {
            let (tx, rx) = mpsc::channel();
            let handle = dispatch
                .submit(reuse, move || tx.send(thread::current().id()).unwrap())
                .unwrap();
            assert_eq!(handle.is_none(), reuse);
            ids.push(rx.recv_timeout(Duration::from_secs(5)).unwrap());
            if let Some(handle) = handle {
                handle.join().unwrap();
            }
        }
        assert_eq!(ids[0], ids[2]);
        assert_ne!(ids[0], ids[1]);
    }

    #[test]
    fn disconnected_mailbox_runs_unsent_job_once_and_recovers() {
        let (sender, receiver) = mpsc::sync_channel::<Job>(1);
        drop(receiver);
        let mut dispatch = Dispatcher {
            resident: Some((sender, thread::spawn(|| {}))),
        };
        let (tx, rx) = mpsc::channel();
        let first = tx.clone();
        dispatch
            .submit(true, move || first.send(1).unwrap())
            .unwrap()
            .unwrap()
            .join()
            .unwrap();
        assert!(dispatch
            .submit(true, move || tx.send(2).unwrap())
            .unwrap()
            .is_none());
        drop(dispatch);
        assert_eq!(rx.into_iter().collect::<Vec<_>>(), vec![1, 2]);
    }

    #[test]
    fn shutdown_drains_admitted_work_and_rejects_overflow() {
        let mut dispatch = Dispatcher::default();
        let (release, wait) = mpsc::channel();
        let (tx, rx) = mpsc::channel();
        let started = tx.clone();
        dispatch
            .submit(true, move || {
                started.send(1).unwrap();
                wait.recv_timeout(Duration::from_secs(5)).unwrap();
            })
            .unwrap();
        assert_eq!(rx.recv_timeout(Duration::from_secs(5)).unwrap(), 1);
        dispatch.submit(true, move || tx.send(2).unwrap()).unwrap();
        let result = dispatch.submit(true, || panic!("overflow ran"));
        release.send(()).unwrap();
        drop(dispatch);
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::WouldBlock);
        assert_eq!(rx.recv().unwrap(), 2);
    }
}
